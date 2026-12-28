use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, Read as _};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use weavon::ast::json::JsonTape;
use weavon_archive::media::decode_percent_bytes;

use crate::http::{Deadline, RequestReader};
use crate::sse;
use crate::ws;

use super::client::{Channel, Client, event, frame};
use super::{
    MAX_SSE_CLIENTS, MAX_SYNC_BODY_BYTES, MAX_SYNC_JSON_VALUES, MAX_WS_CLIENTS, PreviewFormat,
    SSE_KEEPALIVE, State, WS_IDLE, WS_PING, document_csp, json_error, slides_csp,
};

#[inline(never)]
pub(super) fn shell(format: PreviewFormat, version: u64) -> String {
    let frame = match format {
        PreviewFormat::Pdf => cold!(r#"<iframe id="preview-frame" src="/document.pdf"></iframe>"#),
        PreviewFormat::Slides => {
            cold!(r#"<iframe id="preview-frame" sandbox="allow-scripts" src="/content"></iframe>"#)
        }
        PreviewFormat::Html => {
            cold!(
                r#"<iframe id="preview-frame" sandbox="allow-same-origin" src="/content"></iframe>"#
            )
        }
    };
    let toolbar = if format == PreviewFormat::Html {
        cold!(
            r#"<div id="wv-toolbar" role="toolbar" aria-label="Preview sync"><button id="wv-sync-toggle" type="button" aria-pressed="true">Sync: ON</button><span id="wv-line-status">Line 1</span></div>"#
        )
    } else {
        ""
    };
    let frame_height = if format == PreviewFormat::Html {
        "calc(100vh - 28px)"
    } else {
        "100vh"
    };
    crate::cold_text::get(crate::cold_text::PREVIEW_PAGE)
        .replace("__HEIGHT__", frame_height)
        .replace("__TOOLBAR__", toolbar)
        .replace("__FRAME__", frame)
        .replace("__FMT__", format.name())
        .replace("__SCRIPT__", crate::cold_text::preview_client_js())
        .replace("__VERSION__", &version.to_string())
}

/// The count separates the servers of one process. The random number separates
/// two processes.
pub(super) fn new_server_id() -> String {
    static STARTED: AtomicU64 = AtomicU64::new(0);
    let count = STARTED.fetch_add(1, Ordering::Relaxed);
    let random = RandomState::new().build_hasher().finish();
    let mut out = String::with_capacity(24);
    weavon_data::push_hex(&mut out, random, 1, false);
    out.push('-');
    weavon_data::push_hex(&mut out, count, 1, false);
    out
}

fn last_query_value(query: &str, name: &str) -> Option<String> {
    let decode = |text: &str| {
        let bytes = decode_percent_bytes(text, text.len())?;
        String::from_utf8(bytes).ok()
    };
    query.rsplit('&').find_map(|field| {
        let (key, value) = field.split_once('=').unwrap_or((field, "true"));
        let is_named = decode(key)?.eq_ignore_ascii_case(name);
        is_named.then(|| decode(value).unwrap_or_default())
    })
}

/// Returns the event of a position that a WebSocket client sends, or `None` for
/// each other text.
fn position_event(json: &str) -> Option<(&'static str, Channel)> {
    let tape = JsonTape::parse_with_max_values(json.as_bytes(), MAX_SYNC_JSON_VALUES).ok()?;
    let root = tape.root();
    State::parse_line_range(root).ok()?;
    State::parse_opt_str(root, "file", "").ok()?;
    State::parse_opt_str(root, "source", "").ok()?;
    let has_jump_flag = root
        .lookup("jump")
        .is_none_or(|jump| jump.is_null() || jump.as_bool().is_some());
    // `lookup` gives the first of two equal keys, but `JSON.parse` in the page
    // gives the last.
    let mut keys = HashSet::new();
    if !has_jump_flag || !root.entries().all(|(key, _)| keys.insert(key)) {
        return None;
    }
    match root.lookup("type")?.as_str()? {
        "scroll" => Some(("scroll", Channel::All)),
        "cursor" => Some(("cursor", Channel::CursorOnly)),
        _ => None,
    }
}

impl State {
    pub(super) fn connection(&self, stream: TcpStream) {
        let mut reader = RequestReader::new(&stream, Deadline::new(Duration::from_secs(10)));
        let Ok(request) = reader.head(false) else {
            return;
        };
        let mut out = &stream;
        if !sse::local_request(request.header("host"), request.headers("origin")) {
            let _ = sse::write_response(&mut out, 403, &[], b"forbidden origin");
            return;
        }
        let nosniff = ("X-Content-Type-Options", "nosniff");
        let html = ("Content-Type", "text/html; charset=utf-8");
        let json_ct = ("Content-Type", "application/json; charset=utf-8");
        let (path, query) = request
            .target
            .split_once('?')
            .unwrap_or((&request.target, ""));
        let applies_patches = last_query_value(query, "patch")
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
        let _ = match (request.method.as_str(), path) {
            ("GET", "/ws") => {
                let single = |name: &str| {
                    let mut iter = request
                        .headers
                        .iter()
                        .filter(|(k, _)| k == name)
                        .map(|(_, v)| v.as_str());
                    let first = iter.next()?;
                    iter.next().is_none().then_some(first)
                };
                let key = if request.http_1_1 {
                    ws::handshake_key(|name| match name {
                        "sec-websocket-key" | "sec-websocket-version" => single(name),
                        _ => request
                            .headers
                            .iter()
                            .find(|(k, _)| k == name)
                            .map(|(_, v)| v.as_str()),
                    })
                } else {
                    None
                };
                return match key {
                    Some(key) => self.websocket(&stream, key, applies_patches),
                    None => {
                        let _ = sse::write_response(&mut out, 400, &[], b"not a WebSocket upgrade");
                    }
                };
            }
            ("GET", "/events") => {
                return self.sse_stream(&stream, Channel::All, applies_patches);
            }
            ("GET", "/cursor/events") => {
                return self.sse_stream(&stream, Channel::CursorOnly, false);
            }
            ("GET", "/") => {
                let body = shell(self.config.format, self.version.load(Ordering::Acquire));
                let headers = [
                    html,
                    nosniff,
                    ("X-Frame-Options", "DENY"),
                    ("Content-Security-Policy", "frame-ancestors 'none'"),
                ];
                sse::write_response(&mut out, 200, &headers, body.as_bytes())
            }
            ("GET", "/content") => {
                let (page, version) = self.shown();
                let mut body = page.body();
                // The page script reads the version of the document, because the
                // document has no script. It uses `performance`, or this
                // element in a browser without the `Server-Timing` entries.
                if self.config.format == PreviewFormat::Html
                    && last_query_value(query, "v").is_some_and(|value| {
                        !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
                    })
                {
                    let meta = weavon_ast::join_text!(
                        "<meta name=\"weavon-version\" content=\"",
                        version,
                        "\">"
                    );
                    body.insert_str(0, &meta);
                }
                let csp = if self.config.format == PreviewFormat::Slides {
                    slides_csp()
                } else {
                    document_csp()
                };
                let timing = weavon_ast::join_text!("v;dur=", version);
                let headers = [
                    html,
                    nosniff,
                    ("Content-Security-Policy", csp),
                    ("Server-Timing", &timing),
                ];
                sse::write_response(&mut out, 200, &headers, body.as_bytes())
            }
            ("GET", "/sourcemap") => {
                let body = self.sourcemap_json();
                sse::write_response(&mut out, 200, &[json_ct, nosniff], body.as_bytes())
            }
            ("GET", "/cursor") => {
                let body = self.cursor_json();
                sse::write_response(&mut out, 200, &[json_ct, nosniff], body.as_bytes())
            }
            ("POST", "/sync" | "/scroll" | "/cursor") => {
                let is_cursor = path == "/cursor";
                let (status, body) = match reader.body(&request, MAX_SYNC_BODY_BYTES) {
                    Ok(body) => {
                        let res = if is_cursor {
                            self.handle_cursor_post(&body)
                        } else {
                            self.handle_sync_post(&body)
                        };
                        match res {
                            Ok(reply) => (200, reply),
                            Err(msg) => (400, json_error(&msg)),
                        }
                    }
                    Err(err) => (
                        err.status(true).unwrap_or(400),
                        json_error("invalid request body"),
                    ),
                };
                sse::write_response(&mut out, status, &[json_ct, nosniff], body.as_bytes())
            }
            ("GET", "/document.pdf") => {
                let page = self.shown().0;
                let error = page.body();
                if page.pdf.is_empty() && !error.is_empty() {
                    let headers = [html, nosniff, ("Content-Security-Policy", document_csp())];
                    sse::write_response(&mut out, 500, &headers, error.as_bytes())
                } else {
                    let headers = [("Content-Type", "application/pdf"), nosniff];
                    sse::write_response(&mut out, 200, &headers, &page.pdf)
                }
            }
            _ => sse::write_response(&mut out, 404, &[], b"not found"),
        };
    }

    fn connected_message(&self) -> String {
        weavon_ast::join_text!(
            "{\"type\":\"connected\",\"version\":",
            self.version.load(Ordering::Acquire),
            ",\"server\":\"",
            self.server_id,
            "\"}"
        )
    }

    /// Serves one Server-Sent Events subscriber until the client closes or the
    /// server shuts down.
    #[inline(never)]
    fn sse_stream(&self, stream: &TcpStream, channel: Channel, applies_patches: bool) {
        let greeting = || {
            let mut head = Vec::new();
            let _ = sse::write_stream_head(&mut head, &[("X-Content-Type-Options", "nosniff")]);
            head.extend_from_slice(&event("connected", &self.connected_message()));
            head.into()
        };
        self.sse_clients.serve(
            stream,
            (channel, applies_patches),
            MAX_SSE_CLIENTS,
            greeting,
            |client| self.read_events_client(stream, client),
        );
    }

    fn read_events_client(&self, mut stream: &TcpStream, client: &Client) {
        let mut last_keepalive = Instant::now();
        while !self.stop.load(Ordering::Acquire) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
            // The client has nothing to say, so its bytes are dropped.
            match stream.read(&mut [0; 64]) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if last_keepalive.elapsed() >= SSE_KEEPALIVE {
                        last_keepalive = Instant::now();
                        if !client.send(b": keepalive\n\n".as_slice().into()) {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    /// Serves one WebSocket client until it closes, it stays silent for
    /// [`WS_IDLE`], or the server stops.
    #[inline(never)]
    fn websocket(&self, stream: &TcpStream, key: &str, applies_patches: bool) {
        let greeting = || {
            let mut head = ws::handshake_response(key).into_bytes();
            if applies_patches
                && let Some(connected) = frame(ws::TEXT, self.connected_message().as_bytes())
            {
                head.extend_from_slice(&connected);
            }
            head.into()
        };
        self.clients.serve(
            stream,
            (Channel::All, applies_patches),
            MAX_WS_CLIENTS,
            greeting,
            |client| self.read_websocket_client(stream, client),
        );
    }

    fn read_websocket_client(&self, mut stream: &TcpStream, client: &Client) {
        let mut messages = ws::MessageReader::default();
        let (mut seen, mut pinged) = (Instant::now(), Instant::now());
        while !self.stop.load(Ordering::Acquire) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            match stream.peek(&mut [0]) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if seen.elapsed() >= WS_IDLE {
                        break;
                    }
                    if pinged.elapsed() >= WS_PING {
                        pinged = Instant::now();
                        if !frame(ws::PING, b"").is_some_and(|ping| client.send(ping)) {
                            break;
                        }
                    }
                    continue;
                }
                Err(_) => break,
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let Ok((opcode, payload)) = messages.read(&mut stream, 64 << 10) else {
                break;
            };
            seen = Instant::now();
            if opcode == ws::TEXT {
                // An event stream cannot hold a line break in its data.
                let json = String::from_utf8_lossy(&payload).replace(['\r', '\n'], " ");
                if let Some((name, channel)) = position_event(&json) {
                    self.relay(Some(client.id), name, channel, json.as_bytes());
                }
                continue;
            }
            let mut answer = Vec::new();
            let is_open = ws::answer_control(&mut answer, opcode, &payload).unwrap_or(false);
            if !answer.is_empty() && !client.send(answer.into()) || !is_open {
                break;
            }
        }
    }
}
