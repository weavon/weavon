//! The stdio and Streamable HTTP transports of the MCP server.

use std::io::{self, BufRead, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use weavon::Host as _;

use super::{MAX_SESSIONS, McpServer, SESSION_IDLE, too_large};
use crate::http::{Deadline, ReadError, RequestReader};
use crate::rpc::{self, FrameReader, Framing};
use crate::sse::{self, ServeHandle};

/// Serves MCP over a byte stream until its end. The framing comes from the
/// first byte; each response uses the same framing.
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
    loop {
        let reply = match reader.read_frame() {
            Ok(Some(frame)) => server.handle(&frame),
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
    /// Each session id with the time of its last request.
    sessions: Mutex<Vec<(String, Instant)>>,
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
    fn sessions(&self) -> std::sync::MutexGuard<'_, Vec<(String, Instant)>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|(_, last)| last.elapsed() < SESSION_IDLE);
        sessions
    }

    /// Returns `true` for a live session, and records the request.
    fn has_session(&self, id: Option<&str>) -> bool {
        let mut sessions = self.sessions();
        let found = id.and_then(|id| {
            sessions
                .iter_mut()
                .find(|(s, _)| sse::constant_time_eq(s.as_bytes(), id.as_bytes()))
        });
        found.map(|(_, last)| *last = Instant::now()).is_some()
    }

    /// Starts a session, or returns `None` when the server has the largest
    /// number of live sessions. The id comes from the system random source
    /// (`/dev/urandom` on Unix; elsewhere the standard library hash keys,
    /// which come from the random source of the operating system).
    fn new_session(&self) -> Option<String> {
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
            if !sessions.iter().any(|(s, _)| *s == id) {
                break id;
            }
        };
        sessions.push((id.clone(), Instant::now()));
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
            let init = rpc::parse(&body).is_ok_and(|tape| {
                let root = tape.root();
                root.is_object()
                    && root.lookup("method").and_then(|m| m.as_str()) == Some("initialize")
            });
            if !init && session.is_none() {
                return reply(400, &[], b"missing Mcp-Session-Id");
            }
            if !init && !state.has_session(session) {
                return reply(404, &[], b"unknown session");
            }
            if init && state.sessions().len() >= MAX_SESSIONS {
                return reply(503, &[("Retry-After", "60")], b"too many sessions");
            }
            let (Some(json), initialized) = state.server.respond(&body) else {
                return reply(202, &[], b"");
            };
            let id = if init && initialized {
                match state.new_session() {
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
        "DELETE" if state.has_session(session) => {
            state
                .sessions()
                .retain(|(s, _)| Some(s.as_str()) != session);
            reply(200, &[], b"");
        }
        "DELETE" => reply(404, &[], b"unknown session"),
        // The server sends no requests of its own, so it has no GET stream.
        _ => reply(405, &[("Allow", "POST, DELETE")], b""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::McpConfig;

    #[test]
    fn sessions_expire_and_a_full_table_refuses_new_ones() {
        let state = HttpState {
            server: McpServer::new(McpConfig::default()).unwrap(),
            sessions: Mutex::new(Vec::new()),
        };
        let ids: Vec<String> = (0..MAX_SESSIONS)
            .map(|_| state.new_session().unwrap())
            .collect();
        assert!(state.new_session().is_none());
        assert!(state.has_session(Some(&ids[0])));
        assert!(!state.has_session(Some("0")));
        if let Some(old) = Instant::now().checked_sub(SESSION_IDLE) {
            state.sessions.lock().unwrap()[1].1 = old;
            assert!(!state.has_session(Some(&ids[1])));
            assert!(state.new_session().is_some());
        }
    }
}
