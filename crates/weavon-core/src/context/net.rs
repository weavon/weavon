//! HTTP and HTTPS fetches through a `curl` child process.
//!
//! The transport starts `curl` without a shell, for one request at a time.
//! It never lets `curl` follow a redirect: [`follow_redirects`] follows each
//! redirect in Rust, so that a host that checks URLs, such as
//! [`super::PolicyHost`], checks each hop.
//!
//! The headers go to `curl` on standard input (`-H @-`), so that a token in
//! a header does not show in the process list. The status, the content type,
//! the redirect target and the peer address come back on standard error
//! (`-w %{stderr}`).
//!
//! A request with an [`AddressPolicy`] other than [`AddressPolicy::Any`]
//! gets SSRF (server-side request forgery) protection: the host resolves
//! the host name itself, refuses a private, loopback, link-local or
//! metadata address, and makes `curl` connect to the checked address only
//! (`--resolve`, no proxy).

use std::borrow::Cow;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

use weavon_ast::Text;

use crate::error::{Error, Result};

use super::{FetchRequest, FetchResponse, Host, ProcessRequest};

/// The network addresses that a fetch can reach.
///
/// ```
/// use std::net::IpAddr;
/// use weavon_core::{AddressPolicy, check_address};
///
/// let ip = |text: &str| text.parse::<IpAddr>().unwrap();
/// assert!(check_address(ip("93.184.216.34"), AddressPolicy::Public));
/// assert!(!check_address(ip("169.254.169.254"), AddressPolicy::Public));
/// assert!(!check_address(ip("::ffff:127.0.0.1"), AddressPolicy::Public));
/// assert!(check_address(ip("127.0.0.1"), AddressPolicy::PublicOrLoopback));
/// assert!(!check_address(ip("10.0.0.1"), AddressPolicy::PublicOrLoopback));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressPolicy {
    /// Each address, through the proxy of the environment. This is the
    /// default, as in Pandoc.
    #[default]
    Any,
    /// Public addresses only. The host resolves the host name, refuses the
    /// request when one address is not public, and connects to the checked
    /// address without a proxy, so that a second DNS answer cannot change
    /// the target.
    Public,
    /// Public addresses and loopback addresses (`127.0.0.0/8`, `::1`), with
    /// the checks of [`AddressPolicy::Public`]. Use it only for a page on
    /// the local computer, for example a test server on `127.0.0.1`.
    PublicOrLoopback,
}

/// Returns `true` when `policy` permits a connection to `ip`.
///
/// [`AddressPolicy::Public`] refuses the unspecified, private, shared
/// (`100.64.0.0/10`), loopback, link-local (also the cloud metadata
/// address `169.254.169.254`), documentation, benchmark, multicast and
/// reserved ranges. An IPv6 address that holds an IPv4 address (mapped,
/// compatible, NAT64 or 6to4) gets the check of that IPv4 address.
pub fn check_address(ip: IpAddr, policy: AddressPolicy) -> bool {
    let loopback = policy == AddressPolicy::PublicOrLoopback;
    match policy {
        AddressPolicy::Any => true,
        AddressPolicy::Public | AddressPolicy::PublicOrLoopback => match ip {
            IpAddr::V4(v4) => public_ipv4(v4, loopback),
            IpAddr::V6(v6) => public_ipv6(v6, loopback),
        },
    }
}

fn public_ipv4(ip: Ipv4Addr, loopback: bool) -> bool {
    if ip.is_loopback() {
        return loopback;
    }
    let [a, b, c, _] = ip.octets();
    let blocked = a == 0
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240;
    !blocked
}

fn public_ipv6(ip: Ipv6Addr, loopback: bool) -> bool {
    if ip.is_loopback() {
        return loopback;
    }
    if ip.is_unspecified() {
        return false;
    }
    let segments = ip.segments();
    let [s0, s1, ..] = segments;
    let embedded = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    // `::ffff:a.b.c.d` (mapped) and `::a.b.c.d` (compatible).
    if segments[..5] == [0; 5] && (segments[5] == 0xffff || segments[5] == 0) {
        return public_ipv4(embedded(segments[6], segments[7]), loopback);
    }
    // NAT64 `64:ff9b::/96`.
    if s0 == 0x64 && s1 == 0xff9b && segments[2..6] == [0; 4] {
        return public_ipv4(embedded(segments[6], segments[7]), loopback);
    }
    // 6to4 `2002::/16` holds the IPv4 address in the next 32 bits.
    if s0 == 0x2002 {
        return public_ipv4(embedded(s1, segments[2]), loopback);
    }
    let blocked = (s0 & 0xfe00) == 0xfc00 // unique local
        || (s0 & 0xffc0) == 0xfe80 // link-local
        || (s0 & 0xffc0) == 0xfec0 // site-local
        || (s0 & 0xff00) == 0xff00 // multicast
        || (s0 == 0x64 && s1 == 0xff9b) // local NAT64
        || (s0 == 0x100 && segments[1..4] == [0; 3]) // discard
        || (s0 == 0x2001 && s1 == 0) // Teredo
        || (s0 == 0x2001 && s1 == 0x0db8); // documentation
    !blocked
}

/// The host and the port of an `http` or `https` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    /// The host as `curl` sees it: lowercase, an IPv6 address without
    /// brackets.
    host: String,
    port: u16,
    /// The address, when the host is an IP address.
    literal: Option<IpAddr>,
}

/// Returns the host and the port of `url`, or the reason why the URL is
/// not safe for a request with SSRF protection: a `%` in the host (for
/// example the IPv6 zone `[fe80::1%25en0]`), a host that is not ASCII, or
/// a number that `curl` reads as an IPv4 address in a form other than
/// `a.b.c.d` (for example `0x7f000001`, `2130706433` or `127.1`).
fn target(url: &str) -> std::result::Result<Target, String> {
    let scheme = http_scheme(url).ok_or("only http and https URLs can be fetched")?;
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    if host_port.contains(['%', '\\']) {
        return Err(format!(
            "the host of {url} has a character that is not permitted"
        ));
    }
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (address, after) = bracketed
            .split_once(']')
            .ok_or_else(|| format!("the host of {url} is not valid"))?;
        let port = match after {
            "" => None,
            _ => Some(
                after
                    .strip_prefix(':')
                    .ok_or_else(|| format!("the host of {url} is not valid"))?,
            ),
        };
        (address, port)
    } else {
        match host_port.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        }
    };
    let port = match port {
        None | Some("") => {
            if scheme == "https" {
                443
            } else {
                80
            }
        }
        Some(digits) => digits
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0 && digits.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("the port of {url} is not valid"))?,
    };
    if host.is_empty() || !host.is_ascii() {
        return Err(format!("the host of {url} is not valid"));
    }
    let host = host.to_ascii_lowercase();
    if host_port.starts_with('[') {
        let ip: Ipv6Addr = host
            .parse()
            .map_err(|_| format!("the host of {url} is not valid"))?;
        return Ok(Target {
            host,
            port,
            literal: Some(IpAddr::V6(ip)),
        });
    }
    let bare = host.trim_end_matches('.');
    if let Ok(ip) = bare.parse::<Ipv4Addr>() {
        return Ok(Target {
            host,
            port,
            literal: Some(IpAddr::V4(ip)),
        });
    }
    // As the URL standard and `curl` do, a host whose last label is a
    // number is an IPv4 address; only the form `a.b.c.d` is permitted.
    let last = bare.rsplit('.').next().unwrap_or_default();
    let numeric = !last.is_empty()
        && (last.bytes().all(|b| b.is_ascii_digit())
            || last
                .strip_prefix("0x")
                .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit())));
    if numeric {
        return Err(format!(
            "the host of {url} is an IP address in a form that is not permitted"
        ));
    }
    Ok(Target {
        host,
        port,
        literal: None,
    })
}

/// The address that `curl` must connect to for a host name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    host: String,
    port: u16,
    ip: IpAddr,
}

impl Pin {
    /// The value of `curl --resolve`: `host:port:address`.
    fn resolve_argument(&self) -> String {
        match self.ip {
            IpAddr::V4(ip) => format!("{}:{}:{ip}", self.host, self.port),
            IpAddr::V6(ip) => format!("{}:{}:[{ip}]", self.host, self.port),
        }
    }
}

/// Checks the target of `url` with `policy` and returns the address that
/// the request must use. `resolve` gives the addresses of a host name.
/// [`AddressPolicy::Any`] gives `None` without a check. Each address of
/// the name must pass, so that a DNS answer with one private address
/// cannot reach it.
pub(crate) fn pin_address(
    url: &str,
    policy: AddressPolicy,
    resolve: impl FnOnce(&str, u16) -> io::Result<Vec<IpAddr>>,
) -> Result<Option<Pin>> {
    if policy == AddressPolicy::Any {
        return Ok(None);
    }
    let target = target(url).map_err(|message| http_error(url, message))?;
    let addresses = match target.literal {
        Some(ip) => vec![ip],
        None => resolve(target.host.trim_end_matches('.'), target.port)
            .map_err(|error| http_error(url, format!("cannot resolve the host: {error}")))?,
    };
    let first = *addresses
        .first()
        .ok_or_else(|| http_error(url, "the host has no address"))?;
    if let Some(blocked) = addresses.iter().find(|ip| !check_address(**ip, policy)) {
        return Err(http_error(
            url,
            format!("the address {blocked} of the host is not a public address"),
        ));
    }
    Ok(Some(Pin {
        host: target.host,
        port: target.port,
        ip: first,
    }))
}

/// Resolves a host name with the resolver of the system.
pub(crate) fn system_resolve(host: &str, port: u16) -> io::Result<Vec<IpAddr>> {
    use std::net::ToSocketAddrs;
    Ok((host, port)
        .to_socket_addrs()?
        .map(|address| address.ip())
        .collect())
}

/// The non-credential request headers kept across a cross-origin redirect.
/// All other caller-supplied headers (`Authorization`, `Cookie`,
/// `Proxy-Authorization`, and custom headers such as `X-Api-Key`) are dropped
/// when a redirect crosses scheme, host, or port.
const SAFE_CROSS_ORIGIN_HEADERS: [&str; 6] = [
    "accept",
    "accept-language",
    "accept-encoding",
    "user-agent",
    "cache-control",
    "pragma",
];

/// The scheme, the host and the port of a URL, in lowercase, with the
/// default port of the scheme. `None` for a URL without them.
fn origin(url: &str) -> Option<(String, String, u16)> {
    let scheme = http_scheme(url)?;
    let target = target(url).ok();
    match target {
        Some(target) => Some((scheme.to_owned(), target.host, target.port)),
        // A host that SSRF protection refuses still has an origin.
        None => {
            let rest = url.split_once("://")?.1;
            let authority = rest.split(['/', '?', '#']).next()?;
            Some((scheme.to_owned(), authority.to_ascii_lowercase(), 0))
        }
    }
}

/// Returns the current time, or `None` where the platform has no clock
/// (WebAssembly without a system interface). Without a clock, each hop
/// keeps the full time limit.
fn now() -> Option<Instant> {
    if cfg!(all(target_arch = "wasm32", target_os = "unknown")) {
        None
    } else {
        Some(Instant::now())
    }
}

/// The `User-Agent` of a request that has no such header.
pub(crate) const USER_AGENT: &str = concat!("weavon/", env!("CARGO_PKG_VERSION"));

/// The start of the line that `curl -w` writes with the metadata.
const MARK: &str = "\u{1}weavon-fetch\t";

/// The largest number of standard error bytes from `curl`.
const MAX_STDERR_BYTES: u64 = 64 << 10;

/// Returns an HTTP error for `url` with `message`.
pub(crate) fn http_error(url: &str, message: impl AsRef<str>) -> Error {
    http_error_str(url, message.as_ref())
}

#[inline(never)]
fn http_error_str(url: &str, message: &str) -> Error {
    Error::Http {
        url: crate::shared::text_from(url),
        message: crate::shared::text_from(message),
    }
}

/// Returns the lowercase scheme of an absolute `http` or `https` URL, or
/// `None` for each other text. A URL with white space or an ASCII control
/// character gives `None`.
pub(crate) fn http_scheme(url: &str) -> Option<&'static str> {
    if url.contains(|c: char| c.is_ascii_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if rest.is_empty() {
        return None;
    }
    if scheme.eq_ignore_ascii_case("http") {
        Some("http")
    } else if scheme.eq_ignore_ascii_case("https") {
        Some("https")
    } else {
        None
    }
}

/// Fetches `request` and follows each redirect in Rust, up to
/// [`FetchRequest::max_redirects`].
///
/// `check` approves each URL before its request, also the first one, and
/// `hop` sends one request without a redirect. A redirect target is
/// resolved against the URL of its response. A redirect to a scheme other
/// than `http` or `https` fails.
///
/// [`FetchRequest::timeout`] is the limit of the full chain: each hop gets
/// the time that is left. A redirect to another origin (scheme, host or
/// port) removes the headers `Authorization`, `Cookie` and
/// `Proxy-Authorization` from that hop and from each next hop.
///
/// ```
/// use weavon_core::{FetchRequest, FetchResponse, follow_redirects};
///
/// let request = FetchRequest::new("https://a.example/start", &[]);
/// let response = follow_redirects(
///     &request,
///     |hop| {
///         let location = (hop.url == "https://a.example/start").then(|| "/end".into());
///         Ok(FetchResponse {
///             status: if location.is_some() { 302 } else { 200 },
///             body: Vec::new(),
///             content_type: None,
///             final_url: hop.url.into(),
///             location,
///         })
///     },
///     |_url| Ok(()),
/// )
/// .unwrap();
/// assert_eq!(response.final_url, "https://a.example/end");
/// ```
///
/// # Errors
///
/// Gives the error of `check` or `hop`, or [`Error::Http`] for a bad
/// redirect target or for too many redirects.
pub fn follow_redirects(
    request: &FetchRequest<'_>,
    mut hop: impl FnMut(&FetchRequest<'_>) -> Result<FetchResponse>,
    mut check: impl FnMut(&str) -> Result<()>,
) -> Result<FetchResponse> {
    let mut url = request.url.to_owned();
    let mut redirects = 0u32;
    let mut headers = Cow::Borrowed(request.headers);
    let deadline = request
        .timeout
        .and_then(|timeout| now().and_then(|start| start.checked_add(timeout)));
    loop {
        check(&url)?;
        let timeout = match deadline {
            Some(deadline) => {
                let left = now().map_or(Duration::ZERO, |now| {
                    deadline.saturating_duration_since(now)
                });
                if left.is_zero() {
                    return Err(http_error(request.url, "the fetch exceeded its time limit"));
                }
                Some(left)
            }
            None => request.timeout,
        };
        let mut response = hop(&FetchRequest {
            url: &url,
            headers: &headers,
            timeout,
            ..request.no_redirects()
        })?;
        response.final_url = crate::shared::text_from(url.as_str());
        if !response.is_redirect() {
            response.location = None;
            return Ok(response);
        }
        if request.max_redirects == 0 {
            return Ok(response);
        }
        let location = response.location.clone().unwrap_or_default();
        if redirects >= request.max_redirects {
            return Err(http_error(
                request.url,
                format!("too many redirects (more than {})", request.max_redirects),
            ));
        }
        let next = resolve_redirect(&url, &location)
            .filter(|next| http_scheme(next).is_some())
            .ok_or_else(|| {
                http_error(&url, format!("the redirect target {location} is not valid"))
            })?;
        redirects += 1;
        if origin(&next) != origin(&url) {
            let kept: Vec<(Text, Text)> = headers
                .iter()
                .filter(|(name, _)| {
                    SAFE_CROSS_ORIGIN_HEADERS
                        .iter()
                        .any(|safe| name.trim().eq_ignore_ascii_case(safe))
                })
                .cloned()
                .collect();
            headers = Cow::Owned(kept);
        }
        url = next;
    }
}

/// Resolves the redirect target `location` against the absolute URL
/// `base`, as RFC 3986 section 5.2 resolves a reference. Returns `None`
/// when `base` has no scheme and authority or when `location` has white
/// space or a control character.
///
/// ```
/// use weavon_core::resolve_redirect;
///
/// let base = "https://example.org/a/b?q";
/// assert_eq!(resolve_redirect(base, "c").as_deref(), Some("https://example.org/a/c"));
/// assert_eq!(resolve_redirect(base, "../d").as_deref(), Some("https://example.org/d"));
/// assert_eq!(resolve_redirect(base, "//other.org/").as_deref(), Some("https://other.org/"));
/// assert_eq!(resolve_redirect(base, "http://x.org").as_deref(), Some("http://x.org"));
/// ```
pub fn resolve_redirect(base: &str, location: &str) -> Option<String> {
    let location = location.trim_matches(|c: char| c == ' ' || c == '\t');
    if location.contains(|c: char| c.is_ascii_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, after_scheme) = base.split_once("://")?;
    // A reference with its own scheme is absolute.
    if let Some((target_scheme, _)) = location.split_once(':')
        && !target_scheme.is_empty()
        && target_scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && target_scheme.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return Some(location.to_owned());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let (authority, base_rest) = after_scheme.split_at(authority_end);
    let base_path_end = base_rest.find(['?', '#']).unwrap_or(base_rest.len());
    let (base_path, base_tail) = base_rest.split_at(base_path_end);
    let base_query = base_tail.split('#').next().unwrap_or_default();
    let origin = format!("{scheme}://{authority}");
    let (path, tail) = match location.find(['?', '#']) {
        Some(index) => location.split_at(index),
        None => (location, ""),
    };
    let merged = if path.is_empty() {
        let tail = if tail.is_empty() || tail.starts_with('#') {
            format!("{base_query}{tail}")
        } else {
            tail.to_owned()
        };
        return Some(format!("{origin}{base_path}{tail}"));
    } else if path.starts_with('/') {
        path.to_owned()
    } else if base_path.is_empty() {
        format!("/{path}")
    } else {
        let directory = base_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{directory}/{path}")
    };
    Some(format!("{origin}{}{tail}", remove_dot_segments(&merged)))
}

/// Removes each `.` and `..` segment of an absolute path, as RFC 3986
/// section 5.2.4 does.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    let last = segments.len().saturating_sub(1);
    let mut ends_with_directory = false;
    for (index, segment) in segments.iter().enumerate() {
        ends_with_directory = false;
        match *segment {
            "." => ends_with_directory = index == last,
            ".." => {
                out.pop();
                ends_with_directory = index == last;
            }
            other => out.push(other),
        }
    }
    let mut result = String::with_capacity(path.len());
    for segment in &out {
        result.push('/');
        result.push_str(segment);
    }
    if ends_with_directory || result.is_empty() {
        result.push('/');
    }
    result
}

/// Returns the header lines for `curl -H @-`, one `Name: value` per line.
/// A header name must be an HTTP token; a value must not have a line
/// break or NUL, so that a header cannot add another header.
fn header_lines(url: &str, headers: &[(Text, Text)]) -> Result<Vec<u8>> {
    let mut lines = Vec::new();
    for (name, value) in headers {
        let token = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token || value.contains(['\r', '\n', '\0']) {
            return Err(http_error(
                url,
                format!("the request header {name} is not valid"),
            ));
        }
        lines.extend_from_slice(name.as_bytes());
        lines.extend_from_slice(b": ");
        lines.extend_from_slice(value.trim().as_bytes());
        lines.push(b'\n');
    }
    Ok(lines)
}

/// The arguments of `curl` for one request without redirects. With `pin`,
/// `curl` connects to the checked address only and uses no proxy.
fn curl_arguments(request: &FetchRequest<'_>, has_headers: bool, pin: Option<&Pin>) -> Vec<Text> {
    use crate::shared::{text_from, text_owned, text_words};
    // `-q` must be first: it stops `curl` from reading `.curlrc`.
    let mut arguments = text_words(
        "-q --silent --show-error --globoff --proto =http,https --proto-redir =http,https --max-redirs 0 --max-filesize",
    );
    arguments.push(text_owned(request.max_bytes.to_string()));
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
        push_pair(
            "--connect-timeout",
            text_owned(format!("{:.3}", seconds.min(30.0))),
        );
    }
    if has_headers {
        push_pair("--header", text_from("@-"));
    }
    if request.addresses != AddressPolicy::Any {
        push_pair("--noproxy", text_from("*"));
    }
    if let Some(pin) = pin {
        push_pair("--resolve", text_owned(pin.resolve_argument()));
    }
    push_pair(
        "--write-out",
        text_owned(format!(
            "%{{stderr}}\n{MARK}%{{http_code}}\t%{{content_type}}\t%{{redirect_url}}\t%{{remote_ip}}\n"
        )),
    );
    push_pair("--url", text_from(request.url));
    arguments
}

/// [`curl_arguments`] for the tests of the module `context`.
#[cfg(test)]
pub(crate) fn curl_arguments_for_test(request: &FetchRequest<'_>, pin: Option<&Pin>) -> Vec<Text> {
    curl_arguments(request, false, pin)
}

/// The metadata that `curl -w` gives.
#[derive(Debug, Default, PartialEq, Eq)]
struct Metadata {
    status: u16,
    content_type: Option<Text>,
    redirect: Option<Text>,
    remote_ip: Option<Text>,
}

/// Splits standard error of `curl` into its messages and the metadata.
fn split_stderr(stderr: &[u8]) -> (String, Option<Metadata>) {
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
    let host_owned = host.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("weavon-dns".to_owned())
        .spawn(move || {
            let _ = tx.send(system_resolve(&host_owned, port));
        })?;
    match rx.recv_timeout(limit) {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the request timed out during host resolution",
        )),
    }
}

/// Sends one request through `curl`, without a redirect. A redirect
/// response gives its absolute target in [`FetchResponse::location`].
///
/// `host` starts the process, so its environment changes (for example a
/// proxy variable) apply. The [`FetchRequest::addresses`] check resolves
/// the host name with the system resolver under [`FetchRequest::timeout`].
pub(crate) fn curl_fetch_once<H: Host + ?Sized>(
    host: &mut H,
    request: &FetchRequest<'_>,
) -> Result<FetchResponse> {
    let timeout = request.timeout;
    curl_fetch_once_with(host, request, move |h, p| {
        system_resolve_with_timeout(h, p, timeout)
    })
}

/// [`curl_fetch_once`] with the resolver `resolve`.
pub(crate) fn curl_fetch_once_with<H: Host + ?Sized>(
    host: &mut H,
    request: &FetchRequest<'_>,
    resolve: impl FnOnce(&str, u16) -> io::Result<Vec<IpAddr>>,
) -> Result<FetchResponse> {
    let url = request.url;
    if http_scheme(url).is_none() {
        return Err(http_error(url, "only http and https URLs can be fetched"));
    }
    let started = now();
    let pin = pin_address(url, request.addresses, resolve)?;
    let mut effective_request = *request;
    if let (Some(limit), Some(start)) = (request.timeout, started) {
        let elapsed = now().map_or(Duration::ZERO, |t| t.saturating_duration_since(start));
        let left = limit.saturating_sub(elapsed);
        if left.is_zero() {
            return Err(http_error(url, "the request timed out"));
        }
        effective_request.timeout = Some(left);
    }
    let headers = header_lines(url, effective_request.headers)?;
    let arguments = curl_arguments(&effective_request, !headers.is_empty(), pin.as_ref());
    let output = host
        .run_process_with(&ProcessRequest {
            program: "curl",
            arguments: &arguments,
            input: &headers,
            working_directory: None,
            environment: &[],
            max_stdout_bytes: Some(request.max_bytes),
            max_stderr_bytes: Some(MAX_STDERR_BYTES),
        })
        .map_err(|error| match error.kind() {
            io::ErrorKind::FileTooLarge => http_error(
                url,
                format!("the response exceeds {} bytes", request.max_bytes),
            ),
            io::ErrorKind::NotFound => http_error(url, "the curl program is not available"),
            _ => http_error(url, format!("curl: {error}")),
        })?;
    let (messages, metadata) = split_stderr(&output.stderr);
    if output.exit_code != 0 {
        let message = match output.exit_code {
            63 => format!("the response exceeds {} bytes", request.max_bytes),
            _ if messages.is_empty() => format!("curl failed with exit code {}", output.exit_code),
            _ => messages,
        };
        return Err(http_error(url, message));
    }
    let metadata =
        metadata.ok_or_else(|| http_error(url, "curl did not report the response status"))?;
    if let Some(pin) = &pin {
        let peer = metadata
            .remote_ip
            .as_deref()
            .and_then(|ip| ip.parse::<IpAddr>().ok());
        if peer != Some(pin.ip) {
            return Err(http_error(
                url,
                "curl connected to an address that was not checked",
            ));
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn response(status: u16, location: Option<&str>) -> FetchResponse {
        FetchResponse {
            status,
            body: b"body".to_vec(),
            content_type: None,
            final_url: Text::default(),
            location: location.map(Text::from),
        }
    }

    #[test]
    fn redirect_targets_resolve_as_rfc_3986_references() {
        let base = "http://a/b/c/d;p?q";
        for (reference, expected) in [
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("g#s", "http://a/b/c/g#s"),
            ("", "http://a/b/c/d;p?q"),
            (".", "http://a/b/c/"),
            ("./", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../..", "http://a/"),
            ("../../g", "http://a/g"),
            ("../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("g.", "http://a/b/c/g."),
            ("https://x.org/p", "https://x.org/p"),
            ("file:///etc/passwd", "file:///etc/passwd"),
        ] {
            assert_eq!(
                resolve_redirect(base, reference).as_deref(),
                Some(expected),
                "{reference}"
            );
        }
        assert_eq!(
            resolve_redirect("http://a", "b").as_deref(),
            Some("http://a/b")
        );
        assert_eq!(resolve_redirect("no-scheme", "b"), None);
        assert_eq!(resolve_redirect(base, "a\nb"), None);
    }

    #[test]
    fn each_hop_passes_the_check_and_a_bad_target_fails() {
        let request = FetchRequest::new("https://a.example/1", &[]);
        let mut checked = Vec::new();
        let result = follow_redirects(
            &request,
            |hop| {
                assert_eq!(hop.max_redirects, 0);
                Ok(match hop.url {
                    "https://a.example/1" => response(301, Some("https://b.example/2")),
                    "https://b.example/2" => response(302, Some("/3")),
                    _ => response(200, None),
                })
            },
            |url| {
                checked.push(url.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(result.final_url, "https://b.example/3");
        assert_eq!(
            checked,
            [
                "https://a.example/1",
                "https://b.example/2",
                "https://b.example/3"
            ]
        );

        let denied = follow_redirects(
            &request,
            |_| Ok(response(302, Some("http://169.254.169.254/latest"))),
            |url| {
                if url.contains("169.254") {
                    Err(http_error(url, "denied"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(denied, Err(Error::Http { message, .. }) if message == "denied"));

        let file = follow_redirects(
            &request,
            |_| Ok(response(302, Some("file:///etc/passwd"))),
            |_| Ok(()),
        );
        assert!(file.is_err());

        let endless =
            follow_redirects(&request, |hop| Ok(response(302, Some(hop.url))), |_| Ok(()));
        let Err(Error::Http { message, .. }) = endless else {
            panic!("an endless redirect must fail");
        };
        assert!(message.contains("too many redirects"));

        let single = follow_redirects(
            &request.no_redirects(),
            |_| Ok(response(302, Some("https://c.example/"))),
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(single.location.as_deref(), Some("https://c.example/"));
    }

    #[test]
    fn a_header_cannot_add_a_line_and_the_url_stays_last() {
        let ok = header_lines("u", &[("Authorization".into(), "Bearer t".into())]).unwrap();
        assert_eq!(ok, b"Authorization: Bearer t\n");
        assert!(header_lines("u", &[("A".into(), "x\r\nB: y".into())]).is_err());
        assert!(header_lines("u", &[("A: b".into(), "x".into())]).is_err());
        assert!(header_lines("u", &[("".into(), "x".into())]).is_err());

        let request = FetchRequest::new("https://example.org/-o", &[]);
        let arguments = curl_arguments(&request, true, None);
        assert!(arguments.iter().any(|arg| arg == "--user-agent"));

        let custom_ua = [(Text::from("User-Agent"), Text::from("pandoc/3.14"))];
        let custom_req = FetchRequest::new("https://example.org/a", &custom_ua);
        let custom_args = curl_arguments(&custom_req, true, None);
        assert!(!custom_args.iter().any(|arg| arg == "--user-agent"));
        assert_eq!(arguments.first().map(Text::as_str), Some("-q"));
        assert_eq!(
            arguments.iter().rev().take(2).collect::<Vec<_>>(),
            ["https://example.org/-o", "--url"]
        );
        assert!(arguments.iter().any(|a| a == "@-"));
        assert!(!arguments.iter().any(|a| a.contains("Bearer")));
        assert!(http_scheme("ftp://x").is_none());
        assert!(http_scheme("http://x y").is_none());
        assert_eq!(http_scheme("HTTPS://x"), Some("https"));
    }

    #[test]
    fn the_metadata_line_is_split_from_the_messages() {
        let stderr = format!("curl: warning\n\n{MARK}302\ttext/html\thttps://x/\n");
        let (messages, metadata) = split_stderr(stderr.as_bytes());
        assert_eq!(messages, "curl: warning");
        assert_eq!(
            metadata,
            Some(Metadata {
                status: 302,
                content_type: Some("text/html".into()),
                redirect: Some("https://x/".into()),
                remote_ip: None,
            })
        );
        assert_eq!(split_stderr(b"curl: (6) no host").1, None);
    }
}
