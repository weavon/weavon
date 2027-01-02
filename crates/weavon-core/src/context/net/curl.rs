use std::io::{self, BufRead as _, BufReader, Read};
use std::net::IpAddr;
use std::process::{Child, ChildStdout};
use std::time::Duration;

use weavon_ast::Text;

use crate::context::native::{PipeLimit, exit_code, read_process_pipe, start_process};
use crate::context::{
    FetchRequest, FetchResponse, Host, NativeHost, NetworkPolicy, ProcessRequest,
};
use crate::error::{Error, Result};

use super::{
    AddressPolicy, MARK, MAX_STDERR_BYTES, NetworkGuard, Pin, USER_AGENT, check_native_url_guard,
    effective_address_policy, follow_redirects, header_lines, http_error, http_scheme, now,
    pin_address, resolve_redirect, system_resolve,
};

/// The arguments of `curl` for one request without redirects. With `pin`,
/// `curl` connects to the checked address only and uses no proxy.
pub(super) fn curl_arguments(
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
    has_headers: bool,
    pin: Option<&Pin>,
) -> Vec<Text> {
    use crate::shared::{text_from, text_owned, text_words};
    // `-q` must be first: it stops `curl` from reading `.curlrc`.
    let mut arguments = text_words(cold!(
        "-q --silent --show-error --globoff --compressed --proto =http,https --proto-redir =http,https --max-redirs 0 --max-filesize"
    ));
    arguments.push(text_owned(request.max_bytes.to_string()));
    if idle_timeout.is_some() {
        arguments.push(text_from("--no-buffer"));
    }
    if !request
        .headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("user-agent"))
    {
        arguments.push(text_from("--user-agent"));
        arguments.push(text_from(USER_AGENT));
    }
    let mut push_pair = |flag: &str, val: Text| {
        arguments.push(text_from(flag));
        arguments.push(val);
    };
    if let Some(timeout) = request.timeout {
        let seconds = timeout.as_secs_f64().max(0.001);
        push_pair("--max-time", text_owned(format!("{seconds:.3}")));
    }
    let connect_limit = match (request.timeout, idle_timeout) {
        (Some(t), Some(i)) => Some(t.min(i)),
        (Some(t), None) => Some(t),
        (None, Some(i)) => Some(i),
        (None, None) => None,
    };
    if let Some(limit) = connect_limit {
        let seconds = limit.as_secs_f64().clamp(0.001, 30.0);
        push_pair("--connect-timeout", text_owned(format!("{seconds:.3}")));
    }
    if has_headers {
        push_pair("--header", text_from("@-"));
    }
    if request.addresses != AddressPolicy::Any {
        push_pair("--noproxy", text_from("*"));
    }
    if let Some(pin) = pin.filter(|p| !p.is_literal) {
        push_pair("--resolve", text_owned(pin.resolve_argument()));
    }
    push_pair(
        "--write-out",
        text_owned(say!(
            "%{stderr}\n{}%{http_code}\t%{content_type}\t%{redirect_url}\t%{remote_ip}\n",
            MARK
        )),
    );
    push_pair("--url", text_from(request.url));
    arguments
}

/// [`curl_arguments`] for the tests of the module `context`.
#[cfg(test)]
pub(crate) fn curl_arguments_for_test(
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
    pin: Option<&Pin>,
) -> Vec<Text> {
    curl_arguments(request, idle_timeout, false, pin)
}

/// The metadata that `curl -w` gives.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Metadata {
    pub(super) status: u16,
    pub(super) content_type: Option<Text>,
    pub(super) redirect: Option<Text>,
    pub(super) remote_ip: Option<Text>,
}

/// Splits standard error of `curl` into its messages and the metadata.
pub(super) fn split_stderr(stderr: &[u8]) -> (String, Option<Metadata>) {
    let text = String::from_utf8_lossy(stderr);
    let Some(start) = text.rfind(MARK) else {
        return (text.trim().to_owned(), None);
    };
    let (messages, line) = text.split_at(start);
    let mut fields = line
        .get(MARK.len()..)
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n'])
        .split('\t');
    let status = fields
        .next()
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let non_empty = |field: Option<&str>| field.filter(|f| !f.is_empty()).map(Text::from);
    let content_type = non_empty(fields.next());
    let redirect = non_empty(fields.next());
    let remote_ip = non_empty(fields.next());
    (
        messages.trim().to_owned(),
        Some(Metadata {
            status,
            content_type,
            redirect,
            remote_ip,
        }),
    )
}

/// Resolves a host name with the system resolver, enforcing `timeout` when
/// given so a stalled DNS lookup cannot bypass [`FetchRequest::timeout`].
pub(crate) fn system_resolve_with_timeout(
    host: &str,
    port: u16,
    timeout: Option<Duration>,
) -> io::Result<Vec<IpAddr>> {
    let Some(limit) = timeout else {
        return system_resolve(host, port);
    };
    if limit.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the request timed out during host resolution",
        ));
    }
    let Some(deadline) = std::time::Instant::now().checked_add(limit) else {
        return system_resolve(host, port);
    };
    let host_owned = host.to_owned();
    let slot = std::sync::Arc::new((
        std::sync::Mutex::new(None::<io::Result<Vec<IpAddr>>>),
        std::sync::Condvar::new(),
    ));
    let worker = std::sync::Arc::clone(&slot);
    std::thread::Builder::new()
        .name("weavon-dns".to_owned())
        .spawn(move || {
            let res = system_resolve(&host_owned, port);
            let (lock, cvar) = &*worker;
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = Some(res);
            cvar.notify_one();
        })?;
    let (lock, cvar) = &*slot;
    let mut guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        if let Some(result) = guard.take() {
            return result;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the request timed out during host resolution",
            ));
        }
        let (next, waited) = cvar
            .wait_timeout(guard, left)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard = next;
        if let Some(result) = guard.take() {
            return result;
        }
        if waited.timed_out() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the request timed out during host resolution",
            ));
        }
    }
}

/// Sends one request through `curl`, without a redirect. A redirect
/// response gives its absolute target in [`FetchResponse::location`].
///
/// `host` starts the process, so its environment changes (for example a
/// proxy variable) apply. The [`FetchRequest::addresses`] check resolves
/// the host name with the system resolver under [`FetchRequest::timeout`],
/// or under `idle_timeout` without one. `curl` stops when no data arrives
/// for `idle_timeout`.
pub(crate) fn curl_fetch_once(
    host: &mut dyn Host,
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
) -> Result<FetchResponse> {
    let timeout = request.timeout.or(idle_timeout);
    curl_fetch_once_with(host, request, idle_timeout, move |h, p| {
        system_resolve_with_timeout(h, p, timeout)
    })
}

struct CurlCall {
    program: String,
    arguments: Vec<Text>,
    headers: Vec<u8>,
    pin: Option<Pin>,
}

impl CurlCall {
    fn process<'a>(&'a self, request: &FetchRequest<'_>) -> ProcessRequest<'a> {
        ProcessRequest {
            program: &self.program,
            arguments: &self.arguments,
            input: &self.headers,
            working_directory: None,
            environment: &[],
            max_stdout_bytes: Some(request.max_bytes),
            max_stderr_bytes: Some(MAX_STDERR_BYTES),
        }
    }
}

#[inline(never)]
fn curl_call(
    host: &mut dyn Host,
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
    resolve: &mut dyn FnMut(&str, u16) -> io::Result<Vec<IpAddr>>,
) -> Result<CurlCall> {
    let url = request.url;
    if http_scheme(url).is_none() {
        return Err(http_error(
            url,
            cold!("only http and https URLs can be fetched"),
        ));
    }
    let started = now();
    let pin = pin_address(url, request.addresses, resolve)?;
    let mut effective_request = *request;
    if let (Some(limit), Some(start)) = (request.timeout, started) {
        let elapsed = now().map_or(Duration::ZERO, |t| t.saturating_duration_since(start));
        let left = limit.saturating_sub(elapsed);
        if left.is_zero() {
            return Err(http_error(url, cold!("the request timed out")));
        }
        effective_request.timeout = Some(left);
    }
    let mut headers = header_lines(url, effective_request.headers)?;
    if !effective_request
        .headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("accept-encoding"))
    {
        headers.extend_from_slice(b"Accept-Encoding: gzip\n");
    }
    let arguments = curl_arguments(
        &effective_request,
        idle_timeout,
        !headers.is_empty(),
        pin.as_ref(),
    );
    let path_variable = host.environment_variable("PATH").unwrap_or_default();
    let program = crate::context::start::find_on_absolute_path("curl", &path_variable, host)
        .ok_or_else(|| http_error(url, cold!("the curl program is not available")))?;
    Ok(CurlCall {
        program,
        arguments,
        headers,
        pin,
    })
}

fn too_large(url: &str, max_bytes: u64) -> Error {
    http_error(
        url,
        say!("the response exceeds {} bytes", display: max_bytes),
    )
}

fn start_error(url: &str, error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => http_error(url, cold!("the curl program is not available")),
        _ => http_error(url, say!("curl: {}", display: error)),
    }
}

#[inline(never)]
fn check_transfer(
    url: &str,
    max_bytes: u64,
    pin: Option<&Pin>,
    exit_code: i32,
    stderr: &[u8],
) -> Result<Metadata> {
    let (messages, metadata) = split_stderr(stderr);
    if exit_code != 0 {
        return Err(match exit_code {
            63 => too_large(url, max_bytes),
            _ if messages.is_empty() => http_error(
                url,
                say!("curl failed with exit code {}", display: exit_code),
            ),
            _ => http_error(url, messages),
        });
    }
    let metadata = metadata
        .ok_or_else(|| http_error(url, cold!("curl did not report the response status")))?;
    if let Some(pin) = pin {
        let peer = metadata
            .remote_ip
            .as_deref()
            .and_then(|ip| ip.parse::<IpAddr>().ok());
        if peer != Some(pin.ip) {
            return Err(http_error(
                url,
                cold!("curl connected to an address that was not checked"),
            ));
        }
    }
    Ok(metadata)
}

/// [`curl_fetch_once`] with the resolver `resolve`.
pub(crate) fn curl_fetch_once_with(
    host: &mut dyn Host,
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
    resolve: impl FnOnce(&str, u16) -> io::Result<Vec<IpAddr>>,
) -> Result<FetchResponse> {
    let mut resolve = Some(resolve);
    curl_fetch_once_dyn(
        host,
        request,
        idle_timeout,
        &mut |h, p| match resolve.take() {
            Some(f) => f(h, p),
            None => Ok(Vec::new()),
        },
    )
}

#[inline(never)]
fn curl_fetch_once_dyn(
    host: &mut dyn Host,
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
    resolve: &mut dyn FnMut(&str, u16) -> io::Result<Vec<IpAddr>>,
) -> Result<FetchResponse> {
    let url = request.url;
    let call = curl_call(host, request, idle_timeout, resolve)?;
    let output = host
        .run_process_with_idle(&call.process(request), idle_timeout)
        .map_err(|error| match error.kind() {
            io::ErrorKind::FileTooLarge => too_large(url, request.max_bytes),
            io::ErrorKind::TimedOut => http_error(url, error.to_string()),
            _ => start_error(url, &error),
        })?;
    let metadata = check_transfer(
        url,
        request.max_bytes,
        call.pin.as_ref(),
        output.exit_code,
        &output.stderr,
    )?;
    let location = if (300..400).contains(&metadata.status) {
        metadata.redirect
    } else {
        None
    };
    Ok(FetchResponse {
        status: metadata.status,
        body: output.stdout,
        content_type: metadata.content_type,
        final_url: crate::shared::text_from(url),
        location,
    })
}

/// Fetches `request` through `curl` when `network` permits it, enforcing
/// `guard` on every hop and following each redirect in Rust.
pub(crate) fn native_fetch(
    network: NetworkPolicy,
    guard: &NetworkGuard,
    request: &FetchRequest<'_>,
    idle_timeout: Option<Duration>,
) -> Result<FetchResponse> {
    check_network(network, request.url)?;
    follow_redirects(
        request,
        |hop| {
            let addresses = effective_address_policy(guard, hop.addresses, hop.url);
            let guarded = hop.with_addresses(addresses);
            curl_fetch_once(&mut NativeHost, &guarded, idle_timeout)
        },
        |url| check_hop(guard, url),
    )
}

pub(crate) fn native_fetch_stream(
    network: NetworkPolicy,
    guard: &NetworkGuard,
    request: &FetchRequest<'_>,
) -> Result<(FetchResponse, Box<dyn Read>)> {
    check_network(network, request.url)?;
    check_hop(guard, request.url)?;
    let addresses = effective_address_policy(guard, request.addresses, request.url);
    curl_stream_once(
        &request.with_addresses(addresses),
        FetchRequest::DEFAULT_IDLE_TIMEOUT,
    )
}

fn check_network(network: NetworkPolicy, url: &str) -> Result<()> {
    match network {
        NetworkPolicy::Disabled => Err(http_error(url, cold!("network access is not available"))),
        NetworkPolicy::Enabled => Ok(()),
    }
}

fn check_hop(guard: &NetworkGuard, url: &str) -> Result<()> {
    match http_scheme(url) {
        Some(_) => check_native_url_guard(guard, url),
        None => Err(http_error(
            url,
            cold!("only http and https URLs can be fetched"),
        )),
    }
}

const MAX_HEAD_BYTES: u64 = 256 << 10;

/// `curl` writes the response headers before the body, so the status is
/// known before the first byte of the body.
pub(crate) fn curl_stream_once(
    request: &FetchRequest<'_>,
    idle_timeout: Duration,
) -> Result<(FetchResponse, Box<dyn Read>)> {
    let url = request.url;
    let timeout = request.timeout.unwrap_or(idle_timeout);
    let mut call = curl_call(
        &mut NativeHost,
        request,
        Some(idle_timeout),
        &mut |host, port| system_resolve_with_timeout(host, port, Some(timeout)),
    )?;
    call.arguments.extend(crate::shared::text_words(
        "--include --suppress-connect-headers --speed-limit 1 --speed-time",
    ));
    call.arguments.push(crate::shared::text_owned(
        idle_timeout.as_secs().max(1).to_string(),
    ));
    let mut child =
        start_process(&call.process(request)).map_err(|error| start_error(url, &error))?;
    let mut stderr = child.stderr.take();
    let mut body = CurlBody {
        stdout: child.stdout.take().map(BufReader::new),
        stderr: Some(std::thread::spawn(move || {
            read_process_pipe(
                stderr.as_mut().map(|p| p as &mut dyn Read),
                PipeLimit::FailAt(MAX_STDERR_BYTES),
                "Standard error",
                None,
            )
        })),
        child,
        url: url.to_owned(),
        max_bytes: request.max_bytes,
        left: request.max_bytes,
        pin: call.pin,
    };
    let head = match body.read_head() {
        Ok(Some(head)) => head,
        Ok(None) => {
            body.finish()?;
            return Err(http_error(url, "curl did not report the response status"));
        }
        Err(error) => return Err(start_error(url, &error)),
    };
    let location = head
        .redirect
        .filter(|_| (300..400).contains(&head.status))
        .and_then(|target| resolve_redirect(url, &target))
        .map(crate::shared::text_owned);
    let response = FetchResponse {
        status: head.status,
        body: Vec::new(),
        content_type: head.content_type,
        final_url: crate::shared::text_from(url),
        location,
    };
    Ok((response, Box::new(body)))
}

struct CurlBody {
    child: Child,
    stdout: Option<BufReader<ChildStdout>>,
    stderr: Option<std::thread::JoinHandle<io::Result<Vec<u8>>>>,
    url: String,
    max_bytes: u64,
    left: u64,
    pin: Option<Pin>,
}

impl CurlBody {
    /// Reads the headers of the final response, after each `1xx` response.
    fn read_head(&mut self) -> io::Result<Option<Metadata>> {
        let Some(stdout) = &mut self.stdout else {
            return Ok(None);
        };
        let mut lines = stdout.take(MAX_HEAD_BYTES);
        let mut head = Metadata::default();
        loop {
            let mut line = Vec::new();
            if lines.read_until(b'\n', &mut line)? == 0 {
                return Ok(None);
            }
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            if line.is_empty() {
                if !(100..200).contains(&head.status) {
                    return Ok(Some(head));
                }
                head = Metadata::default();
            } else if head.status == 0 {
                let status = line.split(' ').nth(1).and_then(|code| code.parse().ok());
                head.status = status.ok_or(io::ErrorKind::InvalidData)?;
            } else if let Some((name, value)) = line.split_once(':') {
                let value = Some(crate::shared::text_from(value.trim()));
                if name.eq_ignore_ascii_case("content-type") {
                    head.content_type = value;
                } else if name.eq_ignore_ascii_case("location") {
                    head.redirect = value;
                }
            }
        }
    }

    fn finish(&mut self) -> Result<()> {
        self.stdout = None;
        let Some(stderr) = self.stderr.take() else {
            return Ok(());
        };
        let ended = self.child.wait().and_then(|status| {
            let stderr = stderr.join().map_err(|_| io::ErrorKind::Other)??;
            Ok((exit_code(status), stderr))
        });
        let (code, stderr) = ended.map_err(|error| start_error(&self.url, &error))?;
        check_transfer(&self.url, self.max_bytes, self.pin.as_ref(), code, &stderr).map(drop)
    }
}

impl Read for CurlBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(stdout) = self.stdout.as_mut().filter(|_| !buf.is_empty()) else {
            return Ok(0);
        };
        let count = stdout.read(buf)?;
        if count == 0 {
            self.finish().map_err(io::Error::other)?;
        }
        self.left = self
            .left
            .checked_sub(count as u64)
            .ok_or_else(|| io::Error::other(too_large(&self.url, self.max_bytes)))?;
        Ok(count)
    }
}

impl Drop for CurlBody {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};

    use super::*;
    use crate::context::ConfiguredNativeHost;

    fn curl_is_available() -> bool {
        std::process::Command::new("curl")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn serve_one(send: impl FnOnce(&TcpStream) -> std::io::Result<()> + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let head = BufReader::new(&stream)
                .lines()
                .map_while(std::io::Result::ok);
            head.take_while(|line| !line.is_empty()).for_each(drop);
            let _ = send(&stream);
        });
        url
    }

    #[test]
    fn a_streamed_fetch_gives_the_body_before_the_transfer_ends() {
        if !curl_is_available() {
            return;
        }
        let (go_on, wait) = std::sync::mpsc::channel::<()>();
        let url = serve_one(move |mut stream| {
            stream.write_all(b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\n")?;
            stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: a/b\r\nContent-Length: 10\r\n\r\nfirst",
            )?;
            let _ = wait.recv_timeout(std::time::Duration::from_secs(20));
            stream.write_all(b" last")
        });
        let mut host = ConfiguredNativeHost::new(NetworkPolicy::Enabled);
        let (response, mut body) = host.fetch_stream(&FetchRequest::new(&url, &[])).unwrap();
        assert_eq!((response.status, response.body.len()), (200, 0));
        assert_eq!(response.content_type.as_deref(), Some("a/b"));
        let mut first = [0; 5];
        body.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"first");
        go_on.send(()).unwrap();
        let mut rest = String::new();
        body.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, " last");
    }

    #[test]
    fn a_streamed_fetch_gives_the_status_and_fails_on_a_short_or_a_large_body() {
        if !curl_is_available() {
            return;
        }
        let mut host = ConfiguredNativeHost::new(NetworkPolicy::Enabled);
        for (head, status, location) in [
            (
                "301 Moved\r\nLocation: ../ok",
                301,
                Some("http://127.0.0.1/ok"),
            ),
            ("404 Not Found\r\nLocation: /ok", 404, None),
        ] {
            let url = serve_one(move |mut stream| {
                write!(stream, "HTTP/1.1 {head}\r\nContent-Length: 0\r\n\r\n")
            });
            let (response, _) = host.fetch_stream(&FetchRequest::new(&url, &[])).unwrap();
            assert_eq!(response.status, status);
            let port = url.split(['/', ':']).nth(4).unwrap();
            let location = location.map(|to| to.replace("127.0.0.1", &format!("127.0.0.1:{port}")));
            assert_eq!(response.location.as_deref(), location.as_deref());
        }

        let answers: [(&[u8], &str); 2] = [
        (b"Content-Length: 900\r\n\r\nshort", "895"),
        (
            b"Transfer-Encoding: chunked\r\n\r\n20\r\n0123456789abcdef0123456789abcdef\r\n0\r\n\r\n",
            "the response exceeds 20 bytes",
        ),
    ];
        for ((answer, message), max_bytes) in answers.into_iter().zip([1000, 20]) {
            let url = serve_one(move |mut stream| {
                stream.write_all(b"HTTP/1.1 200 OK\r\n")?;
                stream.write_all(answer)
            });
            let request = FetchRequest {
                max_bytes,
                ..FetchRequest::new(&url, &[])
            };
            let (_, mut body) = host.fetch_stream(&request).unwrap();
            let error = body.read_to_end(&mut Vec::new()).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }

        let refused = "http://127.0.0.1:1/";
        assert!(host.fetch_stream(&FetchRequest::new(refused, &[])).is_err());
        let mut offline = ConfiguredNativeHost::new(NetworkPolicy::Disabled);
        assert!(
            offline
                .fetch_stream(&FetchRequest::new(refused, &[]))
                .is_err()
        );
    }

    #[test]
    fn max_duration_timeout_does_not_panic_in_dns_resolution_or_fetch() {
        let resolved = system_resolve_with_timeout("127.0.0.1", 80, Some(Duration::MAX))
            .expect("literal loopback resolves with Duration::MAX timeout");
        assert!(resolved.iter().any(IpAddr::is_loopback));

        let mut host =
            crate::context::GuardedNativeHost::for_mode(crate::CompatMode::Native, false, &[]);
        let mut req = FetchRequest::new("http://localhost:1/", &[]);
        req.timeout = Some(Duration::MAX);
        assert!(host.fetch(&req).is_err());

        req.timeout = Some(Duration::from_secs(u64::MAX));
        assert!(host.fetch(&req).is_err());

        let idle_req = FetchRequest::new("http://localhost:1/", &[]);
        assert!(
            host.fetch_with_idle(&idle_req, Some(Duration::MAX))
                .is_err()
        );
    }
}
