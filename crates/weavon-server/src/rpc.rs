//! JSON-RPC 2.0 framing and messages for the MCP and LSP servers.
//!
//! A stream uses one of two framings. The `Content-Length: N` header form
//! is the LSP form and an MCP form. Newline-delimited JSON is the MCP stdio
//! form. [`FrameReader`] finds the framing from the first byte of the stream.

use std::io::{self, BufRead, Write};
use std::time::Instant;

use weavon_ast::json::{JsonTape, JsonValue, JsonWriter};

/// The largest frame, in bytes, of a [`FrameReader`] with no other limit.
pub const MAX_FRAME_BYTES: usize = 16 << 20;
/// The largest number of JSON values in one message.
pub const MAX_JSON_VALUES: usize = 1 << 20;
/// The largest number of messages in one batch.
pub const MAX_BATCH_LEN: usize = 64;
/// The largest number of bytes of all responses to one batch of the
/// language server.
pub const MAX_BATCH_RESPONSE_BYTES: usize = 16 << 20;
/// The largest header block of a frame, in bytes and in lines.
const MAX_HEADER_BYTES: usize = 8 << 10;
const MAX_HEADER_LINES: usize = 32;

/// The JSON-RPC error code for JSON that a parser cannot read.
pub const PARSE_ERROR: i64 = -32700;
/// The JSON-RPC error code for a message that is not a request.
pub const INVALID_REQUEST: i64 = -32600;
/// The JSON-RPC error code for an unknown method.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// The JSON-RPC error code for bad parameters.
pub const INVALID_PARAMS: i64 = -32602;
/// The JSON-RPC error code for a failure in the server.
pub const INTERNAL_ERROR: i64 = -32603;
/// The LSP error code for a request received before `initialize`.
pub const SERVER_NOT_INITIALIZED: i64 = -32002;
/// The LSP error code for a cancelled request.
pub const REQUEST_CANCELLED: i64 = -32800;

/// The framing of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// One JSON message on each line.
    Lines,
    /// A `Content-Length` header block before each message.
    Headers,
}

/// Reads frames from a stream.
pub struct FrameReader<'a> {
    reader: &'a mut dyn BufRead,
    framing: Option<Framing>,
    max_frame: usize,
}

impl<'a> FrameReader<'a> {
    /// Makes a reader. `framing` `None` finds the framing from the first
    /// byte: `{` or `[` selects [`Framing::Lines`], another byte
    /// [`Framing::Headers`].
    pub fn new(reader: &'a mut dyn BufRead, framing: Option<Framing>) -> Self {
        FrameReader {
            reader,
            framing,
            max_frame: MAX_FRAME_BYTES,
        }
    }

    /// Sets the largest frame, in bytes. The default is [`MAX_FRAME_BYTES`].
    #[must_use]
    pub fn with_max_frame(mut self, max_frame: usize) -> Self {
        self.max_frame = max_frame;
        self
    }

    /// Returns the framing, after the first frame.
    pub fn framing(&self) -> Option<Framing> {
        self.framing
    }

    /// Reads one frame. `Ok(None)` is the end of the stream.
    ///
    /// # Errors
    ///
    /// A frame larger than the largest frame gives
    /// [`io::ErrorKind::FileTooLarge`]. The reader skips that frame, so the
    /// next call reads the frame after it. A bad header block gives
    /// [`io::ErrorKind::InvalidData`].
    pub fn read_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let framing = match self.framing {
            Some(framing) => framing,
            None => loop {
                let bytes = self.reader.fill_buf()?;
                let Some(&first) = bytes.first() else {
                    return Ok(None);
                };
                if first.is_ascii_whitespace() {
                    self.reader.consume(1);
                    continue;
                }
                let found = if matches!(first, b'{' | b'[') {
                    Framing::Lines
                } else {
                    Framing::Headers
                };
                self.framing = Some(found);
                break found;
            },
        };
        match framing {
            Framing::Lines => loop {
                let mut line = Vec::new();
                let room = u64::try_from(self.max_frame).unwrap_or(u64::MAX);
                let read = io::Read::take(&mut *self.reader, room.saturating_add(1))
                    .read_until(b'\n', &mut line)?;
                if read == 0 {
                    return Ok(None);
                }
                if line.len() > self.max_frame {
                    if line.last() != Some(&b'\n') {
                        self.skip_line()?;
                    }
                    return Err(too_large());
                }
                if !line.iter().all(u8::is_ascii_whitespace) {
                    return Ok(Some(line));
                }
            },
            Framing::Headers => {
                let mut length = None;
                let (mut used, mut lines) = (0, 0);
                let mut line = String::new();
                loop {
                    line.clear();
                    let room = (MAX_HEADER_BYTES + 1 - used) as u64;
                    let read = io::Read::take(&mut *self.reader, room).read_line(&mut line)?;
                    if read == 0 {
                        return if lines == 0 {
                            Ok(None)
                        } else {
                            Err(invalid(cold!("end of stream in a header block")))
                        };
                    }
                    let field = line.trim_end_matches(['\r', '\n']);
                    if field.is_empty() && lines == 0 {
                        continue;
                    }
                    used += read;
                    lines += 1;
                    if used > MAX_HEADER_BYTES || lines > MAX_HEADER_LINES {
                        return Err(invalid(cold!("header block too large")));
                    }
                    if field.is_empty() {
                        break;
                    }
                    let (name, value) =
                        field.split_once(':').ok_or_else(|| invalid("bad header"))?;
                    if name.trim().eq_ignore_ascii_case("content-length") {
                        let value = value.trim();
                        if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                            return Err(invalid(cold!("bad Content-Length")));
                        }
                        length = Some(
                            value
                                .parse::<usize>()
                                .map_err(|_| invalid(cold!("bad Content-Length")))?,
                        );
                    }
                }
                let length = length.ok_or_else(|| invalid(cold!("missing Content-Length")))?;
                let declared = u64::try_from(length).unwrap_or(u64::MAX);
                let mut frame = io::Read::take(&mut *self.reader, declared);
                if length > self.max_frame {
                    io::copy(&mut frame, &mut io::sink())?;
                    return Err(too_large());
                }
                let mut body = Vec::new();
                io::Read::read_to_end(&mut frame, &mut body)?;
                if body.len() < length {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Ok(Some(body))
            }
        }
    }

    fn skip_line(&mut self) -> io::Result<()> {
        loop {
            let bytes = self.reader.fill_buf()?;
            if bytes.is_empty() {
                return Ok(());
            }
            if let Some(at) = bytes.iter().position(|&b| b == b'\n') {
                self.reader.consume(at + 1);
                return Ok(());
            }
            let length = bytes.len();
            self.reader.consume(length);
        }
    }
}

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, "frame too large")
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Writes one message with a framing and flushes the stream.
///
/// # Errors
///
/// A write error of the stream.
pub fn write_frame(out: &mut dyn Write, framing: Framing, message: &str) -> io::Result<()> {
    match framing {
        Framing::Lines => {
            out.write_all(message.as_bytes())?;
            out.write_all(b"\n")?;
        }
        Framing::Headers => {
            let head =
                weavon_data::concat3("Content-Length: ", &message.len().to_string(), "\r\n\r\n");
            out.write_all(head.as_bytes())?;
            out.write_all(message.as_bytes())?;
        }
    }
    out.flush()
}

/// Parses a message with the value limit [`MAX_JSON_VALUES`].
///
/// # Errors
///
/// JSON that is not valid gives the parser message.
pub fn parse(bytes: &[u8]) -> Result<JsonTape<'_>, String> {
    JsonTape::parse_with_max_values(bytes, MAX_JSON_VALUES).map_err(|error| error.to_string())
}

/// One incoming request or notification.
#[derive(Debug, Clone, Copy)]
pub struct Call<'t> {
    /// The request id, or `None` for a notification. An explicit `null`
    /// id is `Some`: the request gets a response with the id `null`.
    pub id: Option<JsonValue<'t>>,
    /// The method name.
    pub method: &'t str,
    /// The parameters.
    pub params: Option<JsonValue<'t>>,
}

/// The kind of one message of a stream.
enum Message<'t> {
    Call(Call<'t>),
    Response,
    /// A message that is not valid, with the id for the error response.
    Invalid(String),
}

/// Returns `true` for a JSON-RPC id: a string, a number or `null`.
fn valid_id(id: JsonValue<'_>) -> bool {
    id.is_null() || id.is_string() || id.as_number_str().is_some()
}

/// Returns the id of a message as compact JSON, or `null` when the id is
/// missing or not valid.
fn id_of(value: JsonValue<'_>) -> String {
    value
        .lookup("id")
        .filter(|id| valid_id(*id))
        .map_or_else(|| "null".to_owned(), |id| id.to_compact_json())
}

impl<'t> Message<'t> {
    fn of(value: JsonValue<'t>) -> Self {
        if !value.is_object() {
            return Message::Invalid("null".to_owned());
        }
        let id = value.lookup("id");
        let params = value.lookup("params");
        let version = value.lookup("jsonrpc").and_then(|v| v.as_str());
        match value.lookup("method") {
            Some(method)
                if version == Some("2.0")
                    && id.is_none_or(valid_id)
                    && params.is_none_or(|p| p.is_object() || p.is_array() || p.is_null()) =>
            {
                match method.as_str() {
                    Some(method) => Message::Call(Call { id, method, params }),
                    None => Message::Invalid(id_of(value)),
                }
            }
            None if version == Some("2.0")
                && (value.lookup("result").is_some() || value.lookup("error").is_some()) =>
            {
                Message::Response
            }
            _ => Message::Invalid(id_of(value)),
        }
    }
}

impl<'t> Call<'t> {
    /// Returns the id as compact JSON, or `null`.
    pub fn id_json(&self) -> String {
        self.id
            .map_or_else(|| "null".to_owned(), |id| id.to_compact_json())
    }

    /// Returns a parameter.
    pub fn param(&self, key: &str) -> Option<JsonValue<'t>> {
        self.params.and_then(|params| params.lookup(key))
    }
}

/// Returns a JSON string literal.
pub fn quote(text: &str) -> String {
    let mut w = JsonWriter::new();
    w.str(text);
    w.into_string()
}

/// Returns a success response.
pub fn response(id: &str, result: &str) -> String {
    weavon_data::concat5(
        r#"{"jsonrpc":"2.0","id":"#,
        id,
        r#","result":"#,
        result,
        "}",
    )
}

/// Returns an error response.
pub fn error(id: &str, code: i64, message: &str) -> String {
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("jsonrpc", "2.0")
            .field_raw("id", id)
            .field("error", |w| {
                w.object(|w| {
                    w.field_i64("code", code).field_str("message", message);
                });
            });
    });
    w.into_string()
}

/// Returns a notification.
pub fn notification(method: &str, params: &str) -> String {
    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("jsonrpc", "2.0")
            .field_str("method", method)
            .field_raw("params", params);
    });
    w.into_string()
}

/// Handles one message or a batch. `handle` returns the response of a
/// request, or `None` for a notification. The result is `None` when no
/// message needs a response.
///
/// A batch has at most [`MAX_BATCH_LEN`] messages. All of its messages
/// share `deadline`: a request that starts after it gets an error. A
/// response that makes the batch response larger than `max_response`
/// bytes changes into an error.
pub fn dispatch(
    bytes: &[u8],
    deadline: Option<Instant>,
    max_response: usize,
    handle: &mut dyn FnMut(Call<'_>) -> Option<String>,
) -> Option<String> {
    dispatch_parsed(parse(bytes), deadline, max_response, handle)
}

/// Dispatches a message that [`parse`] read, like [`dispatch`].
pub fn dispatch_parsed(
    parsed: Result<JsonTape<'_>, String>,
    deadline: Option<Instant>,
    max_response: usize,
    handle: &mut dyn FnMut(Call<'_>) -> Option<String>,
) -> Option<String> {
    let tape = match parsed {
        Ok(tape) => tape,
        Err(message) => return Some(error("null", PARSE_ERROR, &message)),
    };
    let root = tape.root();
    let mut one = |value: JsonValue<'_>| match Message::of(value) {
        Message::Call(call) if deadline.is_some_and(|d| Instant::now() >= d) => call
            .id
            .map(|_| error(&call.id_json(), INTERNAL_ERROR, "the deadline passed")),
        Message::Call(call) => handle(call),
        Message::Response => None,
        Message::Invalid(id) => Some(error(&id, INVALID_REQUEST, "not a JSON-RPC 2.0 request")),
    };
    if !root.is_array() {
        return one(root).map(|reply| {
            if reply.len() > max_response {
                let id = id_of(root);
                let safe_id = if id.len() <= 256 { id.as_str() } else { "null" };
                error(safe_id, INTERNAL_ERROR, "the response is too large")
            } else {
                reply
            }
        });
    }
    match root.items().take(MAX_BATCH_LEN + 1).count() {
        0 => return Some(error("null", INVALID_REQUEST, "empty batch")),
        count if count > MAX_BATCH_LEN => {
            return Some(error("null", INVALID_REQUEST, "batch too large"));
        }
        _ => {}
    }
    let mut out = String::from("[");
    let mut capped = false;
    for value in root.items() {
        let mut reply = if capped {
            match Message::of(value) {
                Message::Call(call) if call.id.is_none() => continue,
                Message::Response => continue,
                Message::Call(call) => {
                    let id = call.id_json();
                    let safe_id = if id.len() <= 256 { id.as_str() } else { "null" };
                    error(
                        safe_id,
                        INTERNAL_ERROR,
                        cold!("the batch response is too large"),
                    )
                }
                Message::Invalid(id) => {
                    let safe_id = if id.len() <= 256 { id.as_str() } else { "null" };
                    error(safe_id, INVALID_REQUEST, "not a JSON-RPC 2.0 request")
                }
            }
        } else {
            let Some(reply) = one(value) else {
                continue;
            };
            reply
        };
        let sep = usize::from(out.len() > 1);
        if out.len() + sep + reply.len() + 1 > max_response {
            capped = true;
            let id = id_of(value);
            let safe_id = if id.len() <= 256 { id.as_str() } else { "null" };
            reply = error(
                safe_id,
                INTERNAL_ERROR,
                cold!("the batch response is too large"),
            );
            if out.len() + sep + reply.len() + 1 > max_response {
                return Some(error(
                    "null",
                    INTERNAL_ERROR,
                    cold!("the batch response is too large"),
                ));
            }
        }
        if sep != 0 {
            out.push(',');
        }
        out.push_str(&reply);
    }
    (out.len() > 1).then(|| out + "]")
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn reads_both_framings_and_skips_blank_lines() {
        let mut input = &b"\n{\"a\":1}\n\n[2]\n"[..];
        let mut lines = FrameReader::new(&mut input, None);
        assert_eq!(lines.read_frame().unwrap().unwrap(), b"{\"a\":1}\n");
        assert_eq!(lines.framing(), Some(Framing::Lines));
        assert_eq!(lines.read_frame().unwrap().unwrap(), b"[2]\n");
        assert!(lines.read_frame().unwrap().is_none());

        let input = b"Content-Length: 2\r\nContent-Type: x\r\n\r\n{}Content-Length: 3\r\n\r\n[1]";
        let mut input = &input[..];
        let mut headers = FrameReader::new(&mut input, None);
        assert_eq!(headers.read_frame().unwrap().unwrap(), b"{}");
        assert_eq!(headers.read_frame().unwrap().unwrap(), b"[1]");
        assert!(headers.read_frame().unwrap().is_none());
    }

    #[test]
    fn skips_a_frame_over_the_limit_and_reads_the_next_one() {
        let lines = b"[1,2,3,4]\n{}\n";
        let headers = b"Content-Length: 9\r\n\r\n[1,2,3,4]Content-Length: 2\r\n\r\n{}";
        for input in [&lines[..], &headers[..]] {
            let mut input = input;
            let mut reader = FrameReader::new(&mut input, None).with_max_frame(4);
            let error = reader.read_frame().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
            assert_eq!(reader.read_frame().unwrap().unwrap().trim_ascii(), b"{}");
            assert!(reader.read_frame().unwrap().is_none());
        }
    }

    #[test]
    fn a_declared_length_does_not_allocate_before_the_bytes_arrive() {
        let input = format!("Content-Length: {}\r\n\r\n{{}}", MAX_FRAME_BYTES);
        let mut input = input.as_bytes();
        let mut reader = FrameReader::new(&mut input, None);
        let error = reader.read_frame().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn writes_frames() {
        let mut out = Vec::new();
        write_frame(&mut out, Framing::Headers, "{}").unwrap();
        write_frame(&mut out, Framing::Lines, "[]").unwrap();
        assert_eq!(out, b"Content-Length: 2\r\n\r\n{}[]\n");
    }

    #[test]
    fn dispatches_requests_batches_and_errors() {
        let mut echo = |call: Call<'_>| call.id.map(|_| response(&call.id_json(), "true"));
        let mut run = |bytes: &[u8]| dispatch(bytes, None, MAX_BATCH_RESPONSE_BYTES, &mut echo);
        assert_eq!(
            run(br#"{"jsonrpc":"2.0","id":7,"method":"x"}"#).unwrap(),
            r#"{"jsonrpc":"2.0","id":7,"result":true}"#
        );
        assert!(run(br#"{"jsonrpc":"2.0","method":"n"}"#).is_none());
        assert!(run(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#).is_none());
        assert_eq!(
            run(br#"[{"jsonrpc":"2.0","id":"a","method":"x"},{"jsonrpc":"2.0","method":"n"}]"#)
                .unwrap(),
            r#"[{"jsonrpc":"2.0","id":"a","result":true}]"#
        );
        assert!(run(b"{").unwrap().contains("-32700"));
        assert!(run(b"{}").unwrap().contains("-32600"));
    }

    #[test]
    fn validates_versions_ids_and_batches() {
        let mut echo = |call: Call<'_>| call.id.map(|_| response(&call.id_json(), "true"));
        let mut run = |bytes: &[u8]| {
            dispatch(bytes, None, MAX_BATCH_RESPONSE_BYTES, &mut echo).unwrap_or_default()
        };
        // An explicit null id is a request; a missing id is a notification.
        assert_eq!(
            run(br#"{"jsonrpc":"2.0","id":null,"method":"x"}"#),
            r#"{"jsonrpc":"2.0","id":null,"result":true}"#
        );
        assert_eq!(run(br#"{"jsonrpc":"2.0","method":"x"}"#), "");
        for bad in [
            &br#"{"id":1,"method":"x"}"#[..],
            br#"{"jsonrpc":"1.0","id":1,"method":"x"}"#,
            br#"{"jsonrpc":"2.0","id":[1],"method":"x"}"#,
            br#"{"jsonrpc":"2.0","id":{},"method":"x"}"#,
            br#"{"jsonrpc":"2.0","id":true,"method":"x"}"#,
            br#"{"jsonrpc":"2.0","id":1,"method":7}"#,
            br#"{"jsonrpc":"2.0","id":1,"method":"x","params":3}"#,
            b"[]",
            b"7",
        ] {
            let reply = run(bad);
            assert!(reply.starts_with(r#"{"jsonrpc":"2.0""#), "{reply}");
            assert!(reply.contains("-32600"), "{reply}");
        }
        assert!(run(br#"{"id":5,"method":"x"}"#).contains(r#""id":5"#));
        assert!(run(br#"{"jsonrpc":"2.0","id":[5],"method":"x"}"#).contains(r#""id":null"#));
    }

    #[test]
    fn limits_batch_length_time_and_response_size() {
        let item = r#"{"jsonrpc":"2.0","id":1,"method":"x"}"#;
        let batch = |n: usize| format!("[{}]", vec![item; n].join(","));
        let mut small = |call: Call<'_>| Some(response(&call.id_json(), "1"));
        let full = dispatch(
            batch(MAX_BATCH_LEN).as_bytes(),
            None,
            MAX_BATCH_RESPONSE_BYTES,
            &mut small,
        )
        .unwrap();
        assert_eq!(full.matches(r#""result":1"#).count(), MAX_BATCH_LEN);
        let over = dispatch(
            batch(MAX_BATCH_LEN + 1).as_bytes(),
            None,
            MAX_BATCH_RESPONSE_BYTES,
            &mut small,
        )
        .unwrap();
        assert!(over.starts_with('{') && over.contains("-32600"), "{over}");
        // One deadline for the whole batch.
        let deadline = Instant::now() + std::time::Duration::from_millis(500);
        let mut calls = 0;
        let mut slow = |call: Call<'_>| {
            calls += 1;
            if calls == 2 {
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            }
            Some(response(&call.id_json(), "1"))
        };
        let timed = dispatch(
            batch(8).as_bytes(),
            Some(deadline),
            MAX_BATCH_RESPONSE_BYTES,
            &mut slow,
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(timed.matches("the deadline passed").count(), 6);
        // A large response changes into an error and stops dispatching remaining calls.
        let big = format!("\"{}\"", "x".repeat(MAX_BATCH_RESPONSE_BYTES / 3));
        let mut large_calls = 0usize;
        let mut large = |call: Call<'_>| {
            large_calls += 1;
            Some(response(&call.id_json(), &big))
        };
        let capped = dispatch(
            batch(5).as_bytes(),
            None,
            MAX_BATCH_RESPONSE_BYTES,
            &mut large,
        )
        .unwrap();
        assert!(capped.len() <= MAX_BATCH_RESPONSE_BYTES);
        assert_eq!(capped.matches("the batch response is too large").count(), 3);
        assert_eq!(large_calls, 3);
        // A batch near the byte ceiling never overflows even with a large id.
        let huge_id = "z".repeat(4096);
        let fill = format!("\"{}\"", "a".repeat(MAX_BATCH_RESPONSE_BYTES - 80));
        let tight_batch = format!(
            r#"[{{"jsonrpc":"2.0","id":1,"method":"x"}},{{"jsonrpc":"2.0","id":"{huge_id}","method":"x"}}]"#
        );
        let mut filler = |call: Call<'_>| Some(response(&call.id_json(), &fill));
        let tight = dispatch(
            tight_batch.as_bytes(),
            None,
            MAX_BATCH_RESPONSE_BYTES,
            &mut filler,
        )
        .unwrap();
        assert!(tight.len() <= MAX_BATCH_RESPONSE_BYTES, "{}", tight.len());
        // Single oversized response is also capped.
        let too_big = format!("\"{}\"", "y".repeat(MAX_BATCH_RESPONSE_BYTES));
        let mut huge_single = |call: Call<'_>| Some(response(&call.id_json(), &too_big));
        let single = dispatch(
            item.as_bytes(),
            None,
            MAX_BATCH_RESPONSE_BYTES,
            &mut huge_single,
        )
        .unwrap();
        assert!(single.len() <= MAX_BATCH_RESPONSE_BYTES);
        assert!(single.contains("the response is too large"));
    }

    #[test]
    fn refuses_bad_header_blocks() {
        let read = |input: &[u8]| {
            let mut input = input;
            FrameReader::new(&mut input, Some(Framing::Headers)).read_frame()
        };
        assert!(read(b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}").is_err());
        assert!(read(b"Content-Length: +2\r\n\r\n{}").is_err());
        assert!(read(b"Content-Type: x\r\n\r\n{}").is_err());
        let many = "X: y\r\n".repeat(MAX_HEADER_LINES) + "Content-Length: 2\r\n\r\n{}";
        assert!(read(many.as_bytes()).is_err());
        let long = format!(
            "X: {}\r\nContent-Length: 2\r\n\r\n{{}}",
            "y".repeat(MAX_HEADER_BYTES)
        );
        assert!(read(long.as_bytes()).is_err());
        assert_eq!(
            read(b"\r\nContent-Length: 2\r\n\r\n{}").unwrap().unwrap(),
            b"{}"
        );
    }
}
