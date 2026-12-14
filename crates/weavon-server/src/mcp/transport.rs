//! The stdio and Streamable HTTP transports of the MCP server.

use std::io::{self, BufRead, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use weavon::Host as _;

use super::{MAX_SESSIONS, McpServer, ProtocolVersion, Response, SESSION_IDLE, too_large};
use crate::http::{Deadline, ReadError, RequestReader};
use crate::rpc::{self, FrameReader, Framing};
use crate::sse::{self, ServeHandle};

/// Serves MCP over a byte stream until its end. The framing comes from the
/// first byte; each response uses the same framing. The stream is one
/// session. A tool call gets the results of the protocol version that the
/// last `initialize` request negotiated.
///
/// # Errors
///
/// A read or write error of the streams, or a bad header block. A frame
/// over [`McpConfig::max_frame`](super::McpConfig::max_frame) gets an error
/// reply, and the stream goes on.
pub fn serve_stream(
    server: &McpServer,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> io::Result<()> {
    let config = server.config();
    let mut reader = FrameReader::new(input, None).with_max_frame(config.max_frame());
    let mut version = ProtocolVersion::ASSUMED;
    loop {
        let reply = match reader.read_frame() {
            Ok(Some(frame)) => {
                let response = server.respond(rpc::parse(&frame), frame.len(), version);
                version = response.negotiated.unwrap_or(version);
                response.json
            }
            Ok(None) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                let limit = u64::try_from(config.max_frame()).unwrap_or(u64::MAX);
                let message = too_large("message", limit, config.max_input);
                Some(rpc::error("null", rpc::INVALID_REQUEST, &message))
            }
            Err(error) => return Err(error),
        };
        if let Some(reply) = reply {
            rpc::write_frame(out, reader.framing().unwrap_or(Framing::Lines), &reply)?;
        }
    }
}

/// Serves MCP on standard input and standard output. Messages for people
/// go to standard error only.
///
/// # Errors
///
/// See [`serve_stream`].
pub fn run_mcp_stdio(server: &McpServer) -> io::Result<()> {
    serve_stream(server, &mut io::stdin().lock(), &mut io::stdout().lock())
}

struct HttpState {
    server: McpServer,
    sessions: Mutex<Vec<Session>>,
}

struct Session {
    id: String,
    last_request: Instant,
    version: ProtocolVersion,
}

/// Starts the Streamable HTTP transport on `addr` and serves `/mcp`.
///
/// # Errors
///
/// The bind error of the address.
pub fn bind_mcp_http(server: McpServer, addr: &str) -> io::Result<ServeHandle> {
    let listener = TcpListener::bind(addr)?;
    let state = Arc::new(HttpState {
        server,
        sessions: Mutex::new(Vec::new()),
    });
    sse::serve(
        listener,
        Arc::new(AtomicBool::new(false)),
        Arc::new(move |stream| serve_http(&state, &stream)),
    )
}

impl HttpState {
    fn sessions(&self) -> std::sync::MutexGuard<'_, Vec<Session>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|session| session.last_request.elapsed() < SESSION_IDLE);
        sessions
    }

    fn touch_session(&self, id: Option<&str>) -> Option<ProtocolVersion> {
        let mut sessions = self.sessions();
        let found = id.and_then(|id| {
            sessions
                .iter_mut()
                .find(|session| sse::constant_time_eq(session.id.as_bytes(), id.as_bytes()))
        });
        found.map(|session| {
            session.last_request = Instant::now();
            session.version
        })
    }

    /// Starts a session, or returns `None` when the server has the largest
    /// number of live sessions. The id comes from the system random source
    /// (`/dev/urandom` on Unix; elsewhere the standard library hash keys,
    /// which come from the random source of the operating system).
    fn new_session(&self, version: ProtocolVersion) -> Option<String> {
        let mut sessions = self.sessions();
        if sessions.len() >= MAX_SESSIONS {
            return None;
        }
        let id = loop {
            let id: String = weavon::NativeHost
                .random_bytes(16)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if !sessions.iter().any(|session| session.id == id) {
                break id;
            }
        };
        sessions.push(Session {
            id: id.clone(),
            last_request: Instant::now(),
            version,
        });
        Some(id)
    }
}

fn serve_http(state: &HttpState, stream: &TcpStream) {
    let mut reader = RequestReader::new(stream, Deadline::new(Duration::from_secs(30)));
    let Ok(request) = reader.head(false) else {
        return;
    };
    let mut out = stream;
    let mut reply = |status: u16, headers: &[(&str, &str)], body: &[u8]| {
        let _ = sse::write_response(&mut out, status, headers, body);
    };
    if request.target.split('?').next() != Some("/mcp") {
        return reply(404, &[], b"");
    }
    if !sse::local_request(request.header("host"), request.headers("origin")) {
        return reply(403, &[], b"forbidden origin");
    }
    if let Some(token) = &state.server.config.token
        && !sse::bearer_matches(request.header("authorization"), token)
    {
        return reply(401, &[("WWW-Authenticate", "Bearer")], b"");
    }
    let session = request.header("mcp-session-id");
    match request.method.as_str() {
        "POST" => {
            let config = state.server.config();
            let body = match reader.body(&request, config.max_frame()) {
                Ok(body) => body,
                Err(ReadError::BodyLimit) => {
                    let limit = u64::try_from(config.max_frame()).unwrap_or(u64::MAX);
                    let message = too_large("message", limit, config.max_input);
                    return reply(413, &[], message.as_bytes());
                }
                Err(_) => return reply(413, &[], b""),
            };
            // An `initialize` request is one message, never a batch.
            let parsed = rpc::parse(&body);
            let init = parsed.as_ref().is_ok_and(|tape| {
                let root = tape.root();
                root.is_object()
                    && root.lookup("method").and_then(|m| m.as_str()) == Some("initialize")
            });
            if !init && session.is_none() {
                return reply(400, &[], b"missing Mcp-Session-Id");
            }
            let version = if init {
                ProtocolVersion::ASSUMED
            } else {
                let Some(negotiated) = state.touch_session(session) else {
                    return reply(404, &[], b"unknown session");
                };
                match request
                    .header("mcp-protocol-version")
                    .map(ProtocolVersion::parse)
                {
                    None => negotiated,
                    Some(Some(version)) => version,
                    Some(None) => return reply(400, &[], b"unsupported MCP-Protocol-Version"),
                }
            };
            if init && state.sessions().len() >= MAX_SESSIONS {
                return reply(503, &[("Retry-After", "60")], b"too many sessions");
            }
            let Response {
                json: Some(json),
                negotiated,
            } = state.server.respond(parsed, body.len(), version)
            else {
                return reply(202, &[], b"");
            };
            let id = if init && let Some(version) = negotiated {
                match state.new_session(version) {
                    Some(id) => Some(id),
                    None => return reply(503, &[("Retry-After", "60")], b"too many sessions"),
                }
            } else {
                None
            };
            let mut headers = vec![("Content-Type", "application/json")];
            if let Some(id) = &id {
                headers.push(("Mcp-Session-Id", id));
            }
            let accept = request.header("accept").unwrap_or("application/json");
            if accept.contains(sse::EVENT_STREAM) && !accept.contains("application/json") {
                headers[0].1 = sse::EVENT_STREAM;
                return reply(
                    200,
                    &headers,
                    sse::event(Some("message"), None, &json).as_bytes(),
                );
            }
            reply(200, &headers, json.as_bytes());
        }
        "DELETE" if state.touch_session(session).is_some() => {
            state
                .sessions()
                .retain(|live| Some(live.id.as_str()) != session);
            reply(200, &[], b"");
        }
        "DELETE" => reply(404, &[], b"unknown session"),
        // The server sends no requests of its own, so it has no GET stream.
        _ => reply(405, &[("Allow", "POST, DELETE")], b""),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::SocketAddr;

    use super::*;
    use crate::mcp::McpConfig;

    fn post(addr: SocketAddr, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
        let mut request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(body);
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_owned(), body.to_owned())
    }

    #[test]
    fn an_http_session_keeps_its_version_and_checks_the_version_header() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let handle = bind_mcp_http(server, "127.0.0.1:0").unwrap();
        let addr = handle.local_addr();
        let init = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
        let (status, head, body) = post(addr, &[], init);
        assert_eq!(status, 200, "{body}");
        assert!(body.contains(r#""protocolVersion":"2025-06-18""#), "{body}");
        let id = head
            .lines()
            .find_map(|line| line.strip_prefix("Mcp-Session-Id: "))
            .unwrap();
        let session = ("Mcp-Session-Id", id);
        let call = r##"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fmt","arguments":{"input":"# A"}}}"##;
        let (status, _, body) = post(addr, &[session], call);
        assert_eq!(status, 200, "{body}");
        assert!(body.contains(r#""structuredContent""#), "{body}");
        let older = ("MCP-Protocol-Version", "2025-03-26");
        let (status, _, body) = post(addr, &[session, older], call);
        assert_eq!(status, 200, "{body}");
        assert!(
            body.contains(r#""isError":false"#) && !body.contains("structuredContent"),
            "{body}"
        );
        let unknown = ("MCP-Protocol-Version", "2099-01-01");
        assert_eq!(post(addr, &[session, unknown], call).0, 400);
    }

    #[test]
    fn sessions_expire_and_a_full_table_refuses_new_ones() {
        let state = HttpState {
            server: McpServer::new(McpConfig::default()).unwrap(),
            sessions: Mutex::new(Vec::new()),
        };
        let version = ProtocolVersion::LATEST;
        let ids: Vec<String> = (0..MAX_SESSIONS)
            .map(|_| state.new_session(version).unwrap())
            .collect();
        assert!(state.new_session(version).is_none());
        assert_eq!(state.touch_session(Some(&ids[0])), Some(version));
        assert_eq!(state.touch_session(Some("0")), None);
        if let Some(old) = Instant::now().checked_sub(SESSION_IDLE) {
            state.sessions.lock().unwrap()[1].last_request = old;
            assert_eq!(state.touch_session(Some(&ids[1])), None);
            assert!(state.new_session(version).is_some());
        }
    }
}
