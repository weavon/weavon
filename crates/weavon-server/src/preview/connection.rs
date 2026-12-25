use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, Write as _};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use weavon_archive::media::decode_percent_bytes;

use crate::http::{Deadline, RequestReader};
use crate::sse;
use crate::ws;

use super::{
    Client, MAX_SSE_CLIENTS, MAX_SYNC_BODY_BYTES, MAX_WS_CLIENTS, PreviewFormat, SSE_KEEPALIVE,
    SseChannel, SseClient, State, WS_IDLE, WS_PING, document_csp, json_error, lock, slides_csp,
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
                return self.sse_stream(&stream, SseChannel::All, applies_patches);
            }
            ("GET", "/cursor/events") => {
                return self.sse_stream(&stream, SseChannel::CursorOnly, false);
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
    fn sse_stream(&self, stream: &TcpStream, channel: SseChannel, applies_patches: bool) {
        let Ok(writer) = stream.try_clone() else {
            return;
        };
        let _ = writer.set_write_timeout(Some(sse::WRITE_TIMEOUT));
        let client = Arc::new(SseClient {
            stream: writer,
            write: Mutex::new(()),
            channel,
            applies_patches,
        });
        let id = self.next_client.fetch_add(1, Ordering::Relaxed);
        {
            // Hold `client.write` while registering and sending the initial
            // head + `connected` event so no broadcast can interleave before
            // the stream header AND no event emitted right after `connected`
            // can be lost.
            let _guard = lock(&client.write);
            {
                let mut clients = lock(&self.sse_clients);
                if clients.len() >= MAX_SSE_CLIENTS {
                    drop(clients);
                    drop(_guard);
                    let mut out = stream;
                    let _ = sse::write_response(&mut out, 503, &[], b"too many SSE subscribers");
                    return;
                }
                clients.push((id, Arc::clone(&client)));
            }
            let mut out = &client.stream;
            let ready = sse::event(Some("connected"), None, &self.connected_message());
            if sse::write_stream_head(&mut out, &[("X-Content-Type-Options", "nosniff")]).is_err()
                || out.write_all(ready.as_bytes()).is_err()
                || out.flush().is_err()
            {
                drop(_guard);
                lock(&self.sse_clients).retain(|(c, _)| *c != id);
                return;
            }
        }
        let mut last_keepalive = Instant::now();
        while !self.stop.load(Ordering::Acquire) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
            match stream.peek(&mut [0]) {
                Ok(0) => break,
                Ok(_) => {
                    // Drain unexpected bytes from SSE client; close on error.
                    let mut buf = [0u8; 64];
                    if matches!(io::Read::read(&mut &*stream, &mut buf), Ok(0) | Err(_)) {
                        break;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if last_keepalive.elapsed() >= SSE_KEEPALIVE {
                        last_keepalive = Instant::now();
                        if client.send_raw(b": keepalive\n\n").is_err() {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        lock(&self.sse_clients).retain(|(c, _)| *c != id);
        let _ = stream.shutdown(Shutdown::Both);
    }

    /// Serves one WebSocket client until it closes, it stays silent for
    /// [`WS_IDLE`], or the server stops.
    #[inline(never)]
    fn websocket(&self, stream: &TcpStream, key: &str, applies_patches: bool) {
        let Ok(writer) = stream.try_clone() else {
            return;
        };
        let _ = writer.set_write_timeout(Some(sse::WRITE_TIMEOUT));
        let client = Arc::new(Client {
            stream: writer,
            write: Mutex::new(()),
            applies_patches,
        });
        let id = self.next_client.fetch_add(1, Ordering::Relaxed);
        {
            let _guard = lock(&client.write);
            {
                let mut clients = lock(&self.clients);
                if clients.len() >= MAX_WS_CLIENTS {
                    drop(clients);
                    drop(_guard);
                    let mut out = stream;
                    let _ =
                        sse::write_response(&mut out, 503, &[], b"too many WebSocket subscribers");
                    return;
                }
                clients.push((id, Arc::clone(&client)));
            }
            let mut out = &client.stream;
            let is_open = out
                .write_all(ws::handshake_response(key).as_bytes())
                .and_then(|()| {
                    if applies_patches {
                        ws::write_frame(&mut out, ws::TEXT, self.connected_message().as_bytes())
                    } else {
                        Ok(())
                    }
                });
            if is_open.is_err() {
                drop(_guard);
                lock(&self.clients).retain(|(c, _)| *c != id);
                return;
            }
        }
        let mut messages = ws::MessageReader::default();
        let (mut seen, mut pinged) = (Instant::now(), Instant::now());
        let mut input = stream;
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
                        if client.send(ws::PING, b"").is_err() {
                            break;
                        }
                    }
                    continue;
                }
                Err(_) => break,
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let Ok((opcode, payload)) = messages.read(&mut input, 64 << 10) else {
                break;
            };
            seen = Instant::now();
            if opcode == ws::TEXT {
                if payload.starts_with(br#"{"type":"scroll""#) {
                    self.broadcast(Some(id), |_| &payload);
                    if let Ok(text) = std::str::from_utf8(&payload) {
                        let clean = text.replace(['\r', '\n'], " ");
                        let event = sse::event(Some("scroll"), None, &clean);
                        self.broadcast_sse(SseChannel::All, |_| &event);
                    }
                } else if payload.starts_with(br#"{"type":"cursor""#) {
                    self.broadcast(Some(id), |_| &payload);
                    if let Ok(text) = std::str::from_utf8(&payload) {
                        let clean = text.replace(['\r', '\n'], " ");
                        let event = sse::event(Some("cursor"), None, &clean);
                        self.broadcast_sse(SseChannel::CursorOnly, |_| &event);
                    }
                }
                continue;
            }
            let answer = {
                let _guard = lock(&client.write);
                ws::answer_control(&mut &client.stream, opcode, &payload)
            };
            if !answer.unwrap_or(false) {
                break;
            }
        }
        lock(&self.clients).retain(|(c, _)| *c != id);
        let _ = stream.shutdown(Shutdown::Both);
    }
}
