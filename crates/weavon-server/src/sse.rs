//! Server-sent events (`text/event-stream`) and the HTTP helpers of the
//! Streamable HTTP and preview servers: responses, the loopback `Host` and
//! `Origin` checks, and the bearer token check.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The content type of an event stream.
pub const EVENT_STREAM: &str = "text/event-stream";

/// Returns one event. Each line of `data` becomes one `data:` field.
/// Both `\r\n`, `\n`, and standalone `\r` are treated as line breaks so
/// untrusted data can never forge SSE frame boundaries or headers.
pub fn event(name: Option<&str>, id: Option<&str>, data: &str) -> String {
    let mut out = String::with_capacity(data.len() + 32);
    for (field, value) in [("event", name), ("id", id)] {
        if let Some(value) = value.filter(|v| !v.contains(['\r', '\n'])) {
            out.push_str(&weavon_data::concat4(field, ": ", value, "\n"));
        }
    }
    let normalized = data.replace("\r\n", "\n");
    for line in normalized.split(['\n', '\r']) {
        out.push_str("data: ");
        out.push_str(line);
        out.push('\n');
    }
    out.push('\n');
    out
}

/// Returns the reason phrase of a status code.
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

/// Writes a complete response that closes the connection. A header value
/// with a line break is dropped.
///
/// # Errors
///
/// A write error of the stream.
pub fn write_response(
    out: &mut dyn Write,
    status: u16,
    headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<()> {
    let mut head = say!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n",
        &status.to_string(),
        reason(status),
        &body.len().to_string()
    );
    for (name, value) in headers {
        if !value.contains(['\r', '\n']) {
            head.push_str(&weavon_data::concat4(name, ": ", value, "\r\n"));
        }
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(body)?;
    out.flush()
}

/// Writes the head of an open event stream.
///
/// # Errors
///
/// A write error of the stream.
pub fn write_stream_head(out: &mut dyn Write, headers: &[(&str, &str)]) -> io::Result<()> {
    let mut head = weavon_ast::join_text!(
        "HTTP/1.1 200 OK\r\nContent-Type: ",
        EVENT_STREAM,
        "\r\nCache-Control: no-store\r\nConnection: close\r\n"
    );
    for (name, value) in headers {
        if !value.contains(['\r', '\n']) {
            head.push_str(&weavon_data::concat4(name, ": ", value, "\r\n"));
        }
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.flush()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackHost {
    Localhost,
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}

fn parse_loopback_authority(authority: &str, allow_zero_port: bool) -> Option<(LoopbackHost, u16)> {
    let (host, port) = match authority.strip_prefix('[') {
        Some(inner) => {
            let (host, port) = inner.split_once(']')?;
            let ip = host
                .parse::<Ipv6Addr>()
                .ok()
                .filter(|ip| ip.is_loopback())?;
            (LoopbackHost::V6(ip), port)
        }
        None => {
            let (host, port) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            let host = if host.eq_ignore_ascii_case("localhost") {
                LoopbackHost::Localhost
            } else {
                let ip = host
                    .parse::<Ipv4Addr>()
                    .ok()
                    .filter(|ip| ip.is_loopback())?;
                LoopbackHost::V4(ip)
            };
            (host, port)
        }
    };
    let port = if port.is_empty() {
        80
    } else {
        let digits = port.strip_prefix(':')?;
        if !(1..=5).contains(&digits.len())
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (digits.starts_with('0') && !(allow_zero_port && digits == "0"))
        {
            return None;
        }
        let port = digits.parse::<u16>().ok()?;
        if port == 0 && !allow_zero_port {
            return None;
        }
        port
    };
    Some((host, port))
}

/// Returns `true` for an authority (`host[:port]`) of a loopback server:
/// `localhost`, a loopback IPv4 address or a bracketed loopback IPv6
/// address, then an optional numeric port. Other bytes give `false`.
pub fn is_loopback_authority(authority: &str) -> bool {
    parse_loopback_authority(authority, true).is_some()
}

pub(crate) fn is_loopback_host_header(authority: &str) -> bool {
    parse_loopback_authority(authority, false).is_some()
}

/// Returns `true` for a browser `Origin` of a loopback server: `http://`
/// or `https://`, then an authority that passes [`is_loopback_authority`]
/// with a non-zero port. User information, a path, a query and a fragment
/// give `false`.
pub fn is_loopback_origin(origin: &str) -> bool {
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .is_some_and(|authority| parse_loopback_authority(authority, false).is_some())
}

/// Checks the `Host` and `Origin` headers of a request to a loopback
/// server, against DNS rebinding and cross-site requests.
///
/// The `Host` must name a loopback host. A missing `Origin` (a client that
/// is not a browser) passes. More than one `Origin` fails. An `Origin` must
/// use `http://` and match the `Host` loopback host and port.
pub fn local_request<'a>(host: Option<&str>, mut origins: impl Iterator<Item = &'a str>) -> bool {
    local_request_dyn(host, &mut origins)
}

#[inline(never)]
fn local_request_dyn(host: Option<&str>, origins: &mut dyn Iterator<Item = &str>) -> bool {
    let Some(host) = host.and_then(|value| parse_loopback_authority(value, false)) else {
        return false;
    };
    let origin = origins.next();
    if origins.next().is_some() {
        return false;
    }
    origin.is_none_or(|value| {
        value
            .strip_prefix("http://")
            .and_then(|authority| parse_loopback_authority(authority, false))
            == Some(host)
    })
}

/// Compares two byte strings in a time that does not depend on the
/// position of the first difference.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (i, byte) in a.iter().enumerate() {
        diff |= usize::from(byte ^ b.get(i % b.len().max(1)).copied().unwrap_or(0));
    }
    diff == 0
}

/// Returns `true` when an `Authorization` header holds `Bearer <token>`.
pub fn bearer_matches(header: Option<&str>, token: &str) -> bool {
    header
        .filter(|value| {
            value
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("bearer "))
        })
        .and_then(|value| value.get(7..))
        .is_some_and(|given| constant_time_eq(given.trim().as_bytes(), token.as_bytes()))
}

/// The largest number of connections that a server handles at one time.
const MAX_CONNECTIONS: usize = 64;
/// The connections above [`MAX_CONNECTIONS`] that only a `/healthz` request can
/// use, so that a monitor gets an answer while slow clients hold the others.
const HEALTH_CONNECTIONS: usize = 4;
const DIRECT_DISPATCH_LIMIT: usize = MAX_CONNECTIONS / 2;
const MAX_PENDING_HEADERS: usize = 256;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(2);
const HEADER_PEEK_BYTES: usize = crate::http::MAX_HEADER_BYTES;
/// The longest time that one write to a client can wait, so that a client
/// that stops reading cannot hold a worker.
pub(crate) const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) enum HeaderPeek {
    Complete(usize),
    Malformed,
    Oversized,
    Waiting,
    Closed,
}

pub(crate) fn peek_headers(stream: &TcpStream, buf: &mut [u8]) -> HeaderPeek {
    match stream.peek(buf) {
        Ok(0) => HeaderPeek::Closed,
        Ok(n) => classify_header_prefix(&buf[..n], buf.len()),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => HeaderPeek::Waiting,
        Err(_) => HeaderPeek::Closed,
    }
}

fn classify_header_prefix(bytes: &[u8], cap: usize) -> HeaderPeek {
    if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
        return HeaderPeek::Complete(bytes.len());
    }
    let mut first_lf = None;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            if index == 0 || bytes[index - 1] != b'\r' {
                return HeaderPeek::Malformed;
            }
            if first_lf.is_none() {
                first_lf = Some(index);
            }
        }
    }
    if let Some(lf) = first_lf {
        let line = &bytes[..lf - 1];
        if !(line.ends_with(b" HTTP/1.1") || line.ends_with(b" HTTP/1.0")) {
            return HeaderPeek::Malformed;
        }
    }
    if bytes.len() >= cap {
        return HeaderPeek::Oversized;
    }
    HeaderPeek::Waiting
}

fn reject_nonblocking(stream: &mut TcpStream, status: u16) {
    if stream.set_nonblocking(true).is_ok() {
        let mut discard = [0_u8; 2048];
        for _ in 0..128 {
            if !matches!(stream.read(&mut discard), Ok(n) if n > 0) {
                break;
            }
        }
        let _ = write_response(stream, status, &[], b"");
    }
    let _ = stream.shutdown(Shutdown::Write);
}

fn dispatch_sse(stream: TcpStream, head: &[u8], active: &Arc<AtomicUsize>, handle: &Handler) {
    let mut stream = stream;
    let reserve = if crate::server::is_healthz_probe(head) {
        HEALTH_CONNECTIONS
    } else {
        0
    };
    if !crate::try_increment_below(active, MAX_CONNECTIONS + reserve) {
        reject_nonblocking(&mut stream, 503);
        return;
    }
    let slot = ActiveSlot(Arc::clone(active));
    if stream.set_nonblocking(false).is_err()
        || stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err()
    {
        reject_nonblocking(&mut stream, 503);
        drop(slot);
        return;
    }
    let handle = Arc::clone(handle);
    let _ = crate::spawn_boxed(
        Some("weavon-sse-conn".into()),
        Some(8 << 20),
        Box::new(move || {
            let _slot = slot;
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                handle(stream);
            }));
        }),
    );
}

fn queue_pending(pending: &mut VecDeque<(TcpStream, Instant)>, stream: TcpStream) {
    if pending.len() >= MAX_PENDING_HEADERS
        && let Some((evicted, _)) = pending.pop_front()
    {
        let _ = evicted.shutdown(Shutdown::Both);
    }
    pending.push_back((stream, Instant::now() + HEADER_READ_TIMEOUT));
}

/// A running loopback server. Drop or [`ServeHandle::shutdown`] stops it.
#[derive(Debug)]
pub struct ServeHandle {
    addr: SocketAddr,
    #[cfg(test)]
    active: Arc<AtomicUsize>,
    #[cfg(test)]
    idle: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    #[cfg(unix)]
    wake: Option<io::PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl ServeHandle {
    /// Returns the address on which the server listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops the server and waits for its accept thread.
    pub fn shutdown(self) {}

    /// Waits until another thread stops the server.
    pub fn wait(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ServeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        #[cfg(unix)]
        drop(self.wake.take());
        if let Some(thread) = self.thread.take() {
            #[cfg(any(not(unix), test))]
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

enum IdleWait {
    #[cfg(unix)]
    Poll(io::PipeReader),
    #[cfg(any(not(unix), test))]
    TimedPark,
}

impl IdleWait {
    fn wait(&self, listener: &TcpListener, pending_empty: bool) {
        match self {
            #[cfg(unix)]
            Self::Poll(wake_read) => {
                let wait = if pending_empty {
                    Duration::from_millis(200)
                } else {
                    Duration::from_millis(2)
                };
                let timeout = rustix::event::Timespec::try_from(wait).ok();
                let mut fds = [
                    rustix::event::PollFd::new(listener, rustix::event::PollFlags::IN),
                    rustix::event::PollFd::new(wake_read, rustix::event::PollFlags::IN),
                ];
                let _ = rustix::event::poll(&mut fds, timeout.as_ref());
            }
            #[cfg(any(not(unix), test))]
            Self::TimedPark => {
                let _ = listener;
                let wait = if pending_empty {
                    Duration::from_millis(5)
                } else {
                    Duration::from_millis(2)
                };
                std::thread::park_timeout(wait);
            }
        }
    }
}

/// A connection handler of [`serve`].
pub(crate) type Handler = Arc<dyn Fn(TcpStream) + Send + Sync>;

struct ActiveSlot(Arc<AtomicUsize>);

impl Drop for ActiveSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Accepts connections until `stop` is set, and runs `handle` for each
/// one on a thread of its own, with at most 64 at one time.
pub(crate) fn serve(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    handle: Handler,
) -> io::Result<ServeHandle> {
    #[cfg(unix)]
    let (waiter, wake) = {
        let (wake_read, wake_write) = io::pipe()?;
        (IdleWait::Poll(wake_read), Some(wake_write))
    };
    #[cfg(not(unix))]
    let waiter = IdleWait::TimedPark;
    serve_with_waiter(
        listener,
        stop,
        handle,
        waiter,
        #[cfg(unix)]
        wake,
    )
}

fn serve_with_waiter(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    handle: Handler,
    waiter: IdleWait,
    #[cfg(unix)] wake: Option<io::PipeWriter>,
) -> io::Result<ServeHandle> {
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let flag = Arc::clone(&stop);
    let active = Arc::new(AtomicUsize::new(0));
    #[cfg(test)]
    let observed = Arc::clone(&active);
    #[cfg(test)]
    let idle = Arc::new(AtomicBool::new(false));
    #[cfg(test)]
    let waiting = Arc::clone(&idle);
    let thread = crate::spawn_boxed(
        None,
        None,
        Box::new(move || {
            let mut pending: VecDeque<(TcpStream, Instant)> = VecDeque::new();
            let mut peek_buf = vec![0_u8; HEADER_PEEK_BYTES];
            while !flag.load(Ordering::Acquire) {
                let mut made_progress = false;
                for _ in 0..64 {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if flag.load(Ordering::Acquire) {
                                return;
                            }
                            made_progress = true;
                            if active.load(Ordering::Acquire) < DIRECT_DISPATCH_LIMIT {
                                dispatch_sse(stream, &[], &active, &handle);
                                continue;
                            }
                            if stream.set_nonblocking(true).is_err() {
                                continue;
                            }
                            match peek_headers(&stream, &mut peek_buf) {
                                HeaderPeek::Complete(length) => {
                                    dispatch_sse(stream, &peek_buf[..length], &active, &handle)
                                }
                                HeaderPeek::Malformed => reject_nonblocking(&mut stream, 400),
                                HeaderPeek::Oversized => reject_nonblocking(&mut stream, 431),
                                HeaderPeek::Waiting => queue_pending(&mut pending, stream),
                                HeaderPeek::Closed => {}
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                if !pending.is_empty() {
                    let now = Instant::now();
                    let count = pending.len();
                    for _ in 0..count {
                        let Some((mut stream, deadline)) = pending.pop_front() else {
                            break;
                        };
                        match peek_headers(&stream, &mut peek_buf) {
                            HeaderPeek::Complete(length) => {
                                made_progress = true;
                                dispatch_sse(stream, &peek_buf[..length], &active, &handle);
                            }
                            HeaderPeek::Malformed => {
                                made_progress = true;
                                reject_nonblocking(&mut stream, 400);
                            }
                            HeaderPeek::Oversized => {
                                made_progress = true;
                                reject_nonblocking(&mut stream, 431);
                            }
                            HeaderPeek::Waiting if now >= deadline => {
                                made_progress = true;
                                reject_nonblocking(&mut stream, 408);
                            }
                            HeaderPeek::Waiting => pending.push_back((stream, deadline)),
                            HeaderPeek::Closed => {
                                made_progress = true;
                            }
                        }
                    }
                }
                if !made_progress {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    #[cfg(test)]
                    waiting.store(true, Ordering::Release);
                    waiter.wait(&listener, pending.is_empty());
                    #[cfg(test)]
                    waiting.store(false, Ordering::Release);
                }
            }
        }),
    )?;
    Ok(ServeHandle {
        addr,
        #[cfg(test)]
        active: observed,
        #[cfg(test)]
        idle,
        stop,
        #[cfg(unix)]
        wake,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {

    use super::*;
    use std::thread;

    const WAIT_LIMIT: Duration = Duration::from_secs(10);

    fn wait_for(handle: &ServeHandle, expected: usize) {
        for _ in 0..WAIT_LIMIT.as_millis() {
            if handle.idle.load(Ordering::Acquire)
                && handle.active.load(Ordering::Acquire) == expected
            {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let active = handle.active.load(Ordering::Acquire);
        panic!("expected an idle listener with {expected} active connections, got {active}");
    }

    #[test]
    fn formats_events() {
        assert_eq!(
            event(Some("message"), Some("1"), "a\nb"),
            "event: message\nid: 1\ndata: a\ndata: b\n\n"
        );
        assert_eq!(event(Some("x\ny"), None, ""), "data: \n\n");
        let forged = event(Some("scroll"), None, "ok\r\revent: evil\rdata: x\r\ny");
        assert!(!forged.contains('\r'), "{forged:?}");
        assert_eq!(
            forged,
            "event: scroll\ndata: ok\ndata: \ndata: event: evil\ndata: data: x\ndata: y\n\n"
        );
    }

    #[test]
    fn checks_hosts_and_origins() {
        let check =
            |host: Option<&str>, origins: &[&str]| local_request(host, origins.iter().copied());
        assert!(check(Some("127.0.0.1:8080"), &[]));
        assert!(check(Some("127.0.0.1:8080"), &["http://127.0.0.1:8080"]));
        assert!(check(Some("LocalHost:3000"), &["http://localhost:3000"]));
        assert!(check(Some("localhost"), &["http://localhost"]));
        assert!(check(Some("localhost"), &["http://localhost:80"]));
        assert!(check(Some("localhost:80"), &["http://localhost"]));
        assert!(check(Some("[::1]:9"), &["http://[::1]:9"]));
        assert!(check(Some("[::1]"), &["http://[::1]:80"]));
        assert!(!check(Some("127.0.0.1:8080"), &["http://127.0.0.1:9999"]));
        assert!(!check(Some("127.0.0.1:8080"), &["http://localhost:8080"]));
        assert!(!check(Some("127.0.0.1:8080"), &["https://127.0.0.1:8080"]));
        assert!(!check(Some("127.0.0.1:8080"), &["http://127.0.0.1"]));
        assert!(!check(Some("localhost"), &["http://localhost:3000"]));
        assert!(!check(Some("[::1]:9"), &["https://127.0.0.1"]));
        assert!(!check(Some("localhost"), &["http://[::1]:80"]));
        assert!(!check(Some("evil.example:80"), &[]));
        assert!(!check(None, &[]));
        assert!(!check(Some("localhost"), &["https://evil.example"]));
        assert!(!check(Some("localhost"), &["null"]));
        assert!(!check(
            Some("localhost"),
            &["http://localhost.evil.example"]
        ));
        assert!(!check(
            Some("localhost"),
            &["http://localhost", "http://localhost"]
        ));
        for bad in [
            "http://localhost/",
            "http://localhost:80/x",
            "http://user@localhost",
            "http://localhost?x",
            "http://localhost#x",
            "http://localhost:",
            "http://localhost:99999",
            "http://localhost:+80",
            "http://127.0.0.1:80 ",
            "http://[::1",
            "http://[::2]",
            "ftp://localhost",
            "http://localhost:80@evil.example",
        ] {
            assert!(!is_loopback_origin(bad), "{bad}");
        }
    }

    #[test]
    fn slow_incomplete_headers_do_not_exhaust_sse_serve() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = serve(
            listener,
            stop,
            Arc::new(|mut stream| {
                let mut reader = crate::http::RequestReader::new(
                    &stream,
                    crate::http::Deadline::new(Duration::from_secs(2)),
                );
                if reader.head(false).is_ok() {
                    let _ = write_response(&mut stream, 200, &[], b"ok");
                }
            }),
        )
        .unwrap();
        let addr = handle.local_addr();
        let mut slow = Vec::new();
        for _ in 0..MAX_CONNECTIONS + 4 {
            let mut client = TcpStream::connect(addr).unwrap();
            client.write_all(b"GET /content HTTP/1.1\r\n").unwrap();
            slow.push(client);
        }
        wait_for(&handle, DIRECT_DISPATCH_LIMIT);
        let mut client = TcpStream::connect(addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .write_all(b"GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(
            reply.starts_with("HTTP/1.1 200 OK\r\n") && reply.ends_with("ok"),
            "unexpected reply under slowloris load: {reply:?}"
        );
        drop(slow);
        handle.shutdown();
    }

    #[test]
    fn incomplete_4100_byte_headers_do_not_exhaust_sse_serve() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = serve(
            listener,
            stop,
            Arc::new(|mut stream| {
                let mut reader = crate::http::RequestReader::new(
                    &stream,
                    crate::http::Deadline::new(Duration::from_secs(5)),
                );
                if reader.head(false).is_ok() {
                    let _ = write_response(&mut stream, 200, &[], b"ok");
                }
            }),
        )
        .unwrap();
        let addr = handle.local_addr();
        let bomb = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\n",
            "A".repeat(4100)
        );
        let mut slow = Vec::new();
        for _ in 0..MAX_CONNECTIONS + 2 {
            let mut client = TcpStream::connect(addr).unwrap();
            client.write_all(bomb.as_bytes()).unwrap();
            slow.push(client);
        }
        wait_for(&handle, DIRECT_DISPATCH_LIMIT);
        let mut client = TcpStream::connect(addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .write_all(b"GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(
            reply.starts_with("HTTP/1.1 200 OK\r\n") && reply.ends_with("ok"),
            "unexpected reply under 4100B slowloris load: {reply:?}"
        );
        drop(slow);
        handle.shutdown();
    }

    #[test]
    fn oversized_incomplete_headers_return_431_without_exhausting_workers() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = serve(
            listener,
            stop,
            Arc::new(|mut stream| {
                let mut reader = crate::http::RequestReader::new(
                    &stream,
                    crate::http::Deadline::new(Duration::from_secs(5)),
                );
                match reader.head(false) {
                    Ok(_) => {
                        let _ = write_response(&mut stream, 200, &[], b"ok");
                    }
                    Err(error) => {
                        if let Some(status) = error.status(true) {
                            let _ = write_response(&mut stream, status, &[], b"");
                        }
                    }
                }
            }),
        )
        .unwrap();
        let addr = handle.local_addr();
        let mut hold = Vec::new();
        for _ in 0..DIRECT_DISPATCH_LIMIT + 2 {
            let mut client = TcpStream::connect(addr).unwrap();
            client
                .write_all(b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n")
                .unwrap();
            hold.push(client);
        }
        wait_for(&handle, DIRECT_DISPATCH_LIMIT);

        let big = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\n",
            "B".repeat(HEADER_PEEK_BYTES + 4096)
        );
        let mut big_client = TcpStream::connect(addr).unwrap();
        big_client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        big_client.write_all(big.as_bytes()).unwrap();
        let mut big_reply = String::new();
        big_client.read_to_string(&mut big_reply).unwrap();
        assert!(
            big_reply.starts_with("HTTP/1.1 431 "),
            "expected 431 for oversized incomplete header: {big_reply:?}"
        );

        let mut ok_client = TcpStream::connect(addr).unwrap();
        ok_client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        ok_client
            .write_all(b"GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut ok_reply = String::new();
        ok_client.read_to_string(&mut ok_reply).unwrap();
        assert!(
            ok_reply.starts_with("HTTP/1.1 200 OK\r\n") && ok_reply.ends_with("ok"),
            "unexpected reply after oversized header: {ok_reply:?}"
        );
        drop(hold);
        handle.shutdown();
    }

    #[test]
    fn a_loopback_host_has_no_port_or_a_numeric_port() {
        for good in [
            "localhost",
            "LocalHost:8080",
            "127.0.0.1",
            "127.1.2.3:80",
            "[::1]",
            "[::1]:65535",
        ] {
            assert!(is_loopback_authority(good), "{good}");
            assert!(is_loopback_origin(&format!("http://{good}")), "{good}");
        }
        assert!(is_loopback_authority("127.0.0.1:0"));
        for bad_http in [
            "localhost:0",
            "127.0.0.1:0",
            "127.1.2.3:0",
            "[::1]:0",
            "localhost:080",
            "127.0.0.1:00080",
            "[::1]:080",
        ] {
            assert!(
                !is_loopback_origin(&format!("http://{bad_http}")),
                "{bad_http}"
            );
            assert!(
                !local_request(
                    Some(bad_http),
                    [format!("http://{bad_http}").as_str()].into_iter()
                ),
                "{bad_http}"
            );
        }
        for bad in [
            "",
            "localhost:",
            "localhost:00",
            "localhost:080",
            "localhost:evil.example",
            "localhost:80:80",
            "localhost:65536",
            "localhost:+80",
            "localhost:80@evil.example",
            "127.0.0.1:00080",
            "127.0.0.1:80 ",
            "127.0.0.1:x",
            "[::1]evil.example",
            "[::1]:",
            "[::1]:080",
            "[::1]:x",
            "[::1",
            "[localhost]",
            "[127.0.0.1]",
            "::1",
            "localhost.evil.example",
        ] {
            assert!(!is_loopback_authority(bad), "{bad}");
            assert!(!is_loopback_origin(&format!("http://{bad}")), "{bad}");
        }
    }

    #[test]
    fn compares_tokens() {
        assert!(bearer_matches(Some("Bearer secret"), "secret"));
        assert!(bearer_matches(Some("bearer secret "), "secret"));
        assert!(!bearer_matches(Some("Bearer secreT"), "secret"));
        assert!(!bearer_matches(Some("Bearer secrets"), "secret"));
        assert!(!bearer_matches(Some("Basic secret"), "secret"));
        assert!(!bearer_matches(None, "secret"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"a", b""));
    }

    #[test]
    fn rapid_start_request_and_shutdown_cycles_complete_cleanly() {
        let started = Instant::now();
        for _ in 0..40 {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let handle = serve(
                listener,
                stop,
                Arc::new(|mut stream| {
                    let _ = write_response(&mut stream, 200, &[], b"ok");
                }),
            )
            .unwrap();
            let mut client = TcpStream::connect(handle.local_addr()).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reply = String::new();
            client.read_to_string(&mut reply).unwrap();
            assert!(reply.ends_with("\r\n\r\nok"), "{reply:?}");
            handle.shutdown();
        }
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "{:?}",
                started.elapsed()
            );
        }
    }

    #[test]
    fn timed_park_fallback_serves_and_shuts_down_without_client_or_wake_pipe() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = serve_with_waiter(
            listener,
            stop,
            Arc::new(|mut stream| {
                let _ = write_response(&mut stream, 200, &[], b"ok");
            }),
            IdleWait::TimedPark,
            #[cfg(unix)]
            None,
        )
        .unwrap();
        let mut client = TcpStream::connect(handle.local_addr()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.ends_with("\r\n\r\nok"), "{reply:?}");
        drop(client);

        wait_for(&handle, 0);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let stopper = thread::spawn(move || {
            handle.shutdown();
            let _ = done_tx.send(());
        });
        assert!(
            done_rx.recv_timeout(WAIT_LIMIT).is_ok(),
            "timed park fallback hung during ServeHandle::drop"
        );
        stopper.join().unwrap();
    }

    #[test]
    fn timed_park_fallback_observes_stop_without_unpark_or_client() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = serve_with_waiter(
            listener,
            Arc::clone(&stop),
            Arc::new(|mut stream| {
                let _ = write_response(&mut stream, 200, &[], b"ok");
            }),
            IdleWait::TimedPark,
            #[cfg(unix)]
            None,
        )
        .unwrap();

        wait_for(&handle, 0);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiter = thread::spawn(move || {
            handle.wait();
            let _ = done_tx.send(());
        });
        stop.store(true, Ordering::Release);
        assert!(
            done_rx.recv_timeout(WAIT_LIMIT).is_ok(),
            "timed park fallback hung waiting for stop without wake"
        );
        waiter.join().unwrap();
    }

    #[test]
    fn writes_a_response() {
        let mut out = Vec::new();
        write_response(
            &mut out,
            401,
            &[("WWW-Authenticate", "Bearer"), ("X", "a\nb")],
            b"no",
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n"));
        assert!(text.contains("WWW-Authenticate: Bearer\r\n"));
        assert!(!text.contains("X: "));
        assert!(text.ends_with("\r\n\r\nno"));
    }

    #[test]
    fn panicking_handler_releases_active_slot() {
        use std::io::Read;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let handle = serve(
            listener,
            stop,
            Arc::new(move |mut stream| {
                let n = counter.fetch_add(1, Ordering::AcqRel);
                if n < MAX_CONNECTIONS + 2 {
                    panic!("simulated handler panic");
                }
                let _ = write_response(&mut stream, 200, &[], b"ok");
            }),
        )
        .unwrap();
        let addr = handle.local_addr();
        for _ in 0..MAX_CONNECTIONS + 2 {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
        }
        wait_for(&handle, 0);
        assert_eq!(count.load(Ordering::Acquire), MAX_CONNECTIONS + 2);
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 200 ") && resp.ends_with("ok"),
            "{resp}"
        );
        handle.shutdown();
    }
}
