//! Sends requests over a loopback connection to the server.

#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;
#[cfg(feature = "lua")]
use std::time::Instant;

use serde_json::{Value, json};
use weavon_server::{
    CompatMode, ServerConfig, ServerHandle, ServerLimits, bind_server, bind_server_with_limits,
};

fn config(timeout_secs: u64) -> ServerConfig {
    ServerConfig {
        port: 0,
        bind_addr: "127.0.0.1".into(),
        timeout_secs,
        ..ServerConfig::default()
    }
}

fn server() -> ServerHandle {
    bind_server(&config(5)).unwrap()
}

fn connect(server: &ServerHandle) -> TcpStream {
    let stream = TcpStream::connect(server.local_addr()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    stream
}

struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Reply {
    /// Reads one response. A response with `Connection: close` ends at the
    /// end of the stream; another response ends after `Content-Length` bytes,
    /// so that a persistent connection can carry a next request.
    fn read(stream: impl BufRead) -> Self {
        Self::read_after(stream, false)
    }

    /// Reads the response to a `HEAD` request when `head` is true: it has no body.
    fn read_after(mut stream: impl BufRead, head: bool) -> Self {
        let mut status_line = String::new();
        stream.read_line(&mut status_line).unwrap();
        let mut fields = status_line.split_whitespace();
        assert_eq!(fields.next(), Some("HTTP/1.1"));
        let status = fields.next().unwrap().parse().unwrap();
        let mut headers = String::new();
        loop {
            let old = headers.len();
            assert_ne!(stream.read_line(&mut headers).unwrap(), 0);
            if &headers[old..] == "\r\n" {
                break;
            }
        }
        let field = |name: &str| {
            headers
                .lines()
                .filter_map(|field| field.split_once(':'))
                .find_map(|(key, value)| {
                    key.eq_ignore_ascii_case(name)
                        .then(|| value.trim().to_owned())
                })
        };
        let close = field("connection").is_some_and(|value| value.eq_ignore_ascii_case("close"));
        let mut body = Vec::new();
        if close {
            stream.read_to_end(&mut body).unwrap();
        } else if !head {
            let length: usize = field("content-length").unwrap().parse().unwrap();
            body.resize(length, 0);
            stream.read_exact(&mut body).unwrap();
        }
        Self {
            status,
            headers,
            body,
        }
    }

    fn body(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .lines()
            .filter_map(|field| field.split_once(':'))
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value.trim()))
    }
}

fn request(server: &ServerHandle, bytes: impl AsRef<[u8]>) -> Reply {
    let mut stream = connect(server);
    let bytes = bytes.as_ref();
    stream.write_all(bytes).unwrap();
    Reply::read_after(BufReader::new(stream), bytes.starts_with(b"HEAD "))
}

fn post(server: &ServerHandle, path: &str, accept: &str, body: Value) -> Reply {
    let body = body.to_string();
    request(
        server,
        format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json; charset=utf-8\r\nAccept: {accept}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        ),
    )
}

#[test]
fn version_and_head() {
    let server = server();
    for (method, body) in [("GET", "3.14"), ("HEAD", "")] {
        let reply = request(
            &server,
            format!("{method} /version HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        );
        assert_eq!(reply.status, 200);
        assert_eq!(
            reply.header("Content-Type"),
            Some("text/plain;charset=utf-8")
        );
        assert_eq!(reply.header("Content-Length"), Some("4"));
        assert_eq!(reply.body(), body);
    }
    server.shutdown().unwrap();
}

#[test]
fn babelmark_query_order_and_decoding() {
    let server = server();
    let reply = request(
        &server,
        "GET /babelmark?text=caf%C3%A9+test%2B&text=no HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert_eq!(
        reply.json(),
        json!({"html":"<p>café test+</p>","version":"3.14"})
    );
    let reply = request(
        &server,
        "GET /babelmark?text&text=hi HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert_eq!(
        (reply.status, reply.body()),
        (400, "Query parameter text is required")
    );
    let reply = request(
        &server,
        "HEAD /babelmark?text=hi HTTP/1.1\r\nHost: localhost\r\n\r\n",
    );
    assert_eq!(reply.status, 200);
    assert!(reply.body.is_empty());
}

#[test]
fn fragment_bytes_and_alias_messages() {
    let server = server();
    for (params, expected) in [
        (
            json!({"text":"", "to":"native", "standalone":true}),
            "Pandoc Meta { unMeta = fromList [] } []\n",
        ),
        (
            json!({"text":"[Plain [Str \"a\tb\"]]", "from":"native","to":"native"}),
            "[ Plain [ Str \"a\\tb\" ] ]",
        ),
        (json!({"text":"é", "ascii":true}), "<p>&#xE9;</p>"),
        (
            json!({"text":"# x","to":"markdown","setext-headers":true}),
            "x\n=\n",
        ),
        (
            json!({"text":"[x](u)","to":"markdown","reference-links":true}),
            "[x]\n\n  [x]: u",
        ),
        (json!({"text":"x","to":"plain"}), "x\n"),
        (
            json!({"text":"[x](u)","to":"plain","reference-links":true}),
            "x\n\n  [x]: u",
        ),
        (json!({"text":"x","to":"asciidoc_legacy"}), "x\n"),
        (json!({"text":"x","to":"asciidoctor"}), "x\n"),
        (json!({"text":"x","to":"markdown_github"}), "x\n"),
        (
            json!({"text":"x^[y]","to":"ms"}),
            ".LP\nx\\**\n.FS\ny\n.FE\n",
        ),
        (
            json!({"text":"a![b](c.png)","to":"ms"}),
            ".LP\na\n[IMAGE: b] \\\" \"c.png\"\n",
        ),
        (
            json!({"text":"1. > q","to":"ansi"}),
            "1. \n   │ q\n\u{1b}[0m\u{1b}]8;;\u{1b}\\",
        ),
        (
            json!({"text":"- x","to":"texinfo"}),
            "@node Top\n@top Top\n\n@itemize\n@item\nx\n@end itemize\n",
        ),
        (
            json!({"text":"    x","to":"texinfo"}),
            "@node Top\n@top Top\n\n@verbatim\nx\n@end verbatim\n",
        ),
        (
            json!({"text":"[z \x60a,b\x60](https://a/b,c)","to":"texinfo"}),
            "@node Top\n@top Top\n\n@uref{https://a/b,c,z @code{a@comma{}b}}",
        ),
    ] {
        let reply = post(&server, "/", "application/json", params.clone());
        assert_eq!(reply.status, 200, "{params}: {}", reply.body());
        let result = reply.json();
        assert_eq!(result["output"], expected, "{params}");
        assert_eq!(result["messages"], json!([]), "{params}");
    }
}

#[test]
fn request_json_errors_preserve_the_input() {
    let server = server();
    for (format, prefix) in [("json", "JSON parse error: "), ("csljson", "")] {
        let reply = post(
            &server,
            "/",
            "text/plain",
            json!({"text":"bad","from":format}),
        );
        assert_eq!(reply.status, 500);
        assert_eq!(
            reply.body(),
            format!("{prefix}Unexpected \"bad\", expecting JSON value")
        );
    }
}

#[test]
fn reference_documents_use_the_request_files_and_resource_path() {
    let server = server();
    let params = json!({"text":"x","to":"odt","reference-doc":"x.odt","resource-path":["refs"]});
    let reply = post(&server, "/", "text/plain", params.clone());
    assert_eq!(reply.status, 500);
    assert_eq!(reply.body(), "File 'x.odt' not found in resource path");
    let reference = post(
        &server,
        "/",
        "application/json",
        json!({"text":"", "to":"odt"}),
    )
    .json();
    let mut params = params;
    params["files"] = json!({"refs/x.odt":reference["output"]});
    let reply = post(&server, "/", "application/json", params);
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(reply.json()["base64"], true);
}

#[test]
fn route_and_method_errors() {
    let server = server();
    for (method, path, status) in [
        ("GET", "/", 405),
        ("GET", "/batch", 405),
        ("POST", "/version", 405),
        ("OPTIONS", "/", 405),
        ("GET", "/convert", 404),
        ("GET", "/%76ersion", 200),
        ("GET", "/version%2F", 404),
        ("GET", "/%2576ersion", 404),
    ] {
        let reply = request(
            &server,
            format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        );
        assert_eq!(reply.status, status);
    }
}

#[test]
fn post_media_selection_and_errors() {
    let server = server();
    for (accept, media) in [
        ("*/*", "application/octet-stream"),
        ("application/*", "application/octet-stream"),
        (
            "application/json;q=0.7, text/plain;q=0.9",
            "text/plain;charset=utf-8",
        ),
    ] {
        let reply = post(&server, "/", accept, json!({"text":"# Hi"}));
        assert_eq!(reply.header("Content-Type"), Some(media));
        assert_eq!(reply.body(), "<h1 id=\"hi\">Hi</h1>");
    }
    assert_eq!(
        post(&server, "/", "text/html", json!({"text":"hi"})).status,
        406
    );
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":"hi", "to":"unknown"}),
    );
    assert_eq!(
        reply.json(),
        json!({"error":"Unknown output format 'unknown'"})
    );
    let reply = post(&server, "/", "*/*", json!({"text":"hi", "from":"unknown"}));
    assert_eq!(
        (reply.status, reply.body()),
        (500, "Unknown input format 'unknown'")
    );
    for (accept, status) in [("*/*", 415), ("application/json", 406)] {
        let reply = request(
            &server,
            format!(
                "POST / HTTP/1.1\r\nHost: localhost\r\nAccept: {accept}\r\nOrigin: https://example.test\r\n\r\n"
            ),
        );
        assert_eq!(reply.status, status);
        assert_eq!(reply.header("Access-Control-Allow-Origin"), Some("*"));
    }
}

#[test]
fn cors_preflight() {
    let server = server();
    for (headers, status, origin) in [
        ("content-type, ACCEPT", 200, Some("*")),
        ("X-Custom", 400, None),
    ] {
        let reply = request(
            &server,
            format!(
                "OPTIONS / HTTP/1.1\r\nHost: localhost\r\nOrigin: https://example.test\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: {headers}\r\n\r\n"
            ),
        );
        assert_eq!(reply.status, status);
        assert_eq!(reply.header("Access-Control-Allow-Origin"), origin);
        if status == 200 {
            assert_eq!(
                reply.header("Access-Control-Allow-Methods"),
                Some("GET, HEAD, POST")
            );
            assert_eq!(
                reply.header("Access-Control-Allow-Headers"),
                Some("Content-Type, Accept, Accept-Language, Content-Language")
            );
            assert!(reply.body.is_empty());
        }
    }
}

#[test]
fn batch_validation_and_order() {
    let server = server();
    let path = "/batch";
    let accept = "application/json";
    assert_eq!(post(&server, path, accept, json!([])).json(), json!([]));
    let reply = post(
        &server,
        path,
        accept,
        json!([{"text":"hi"}, {"text":"hi","table-of-contents":"true"}]),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body(),
        "Error in $[1]['table-of-contents']: expected Bool, but encountered String"
    );
    let reply = post(
        &server,
        path,
        accept,
        json!([{"text":"first"}, {"text":"hi","to":"bad"}, {"text":"last"}]),
    );
    let result = reply.json();
    assert_eq!(result[0]["output"], "<p>first</p>");
    assert_eq!(result[1]["error"], "Unknown output format 'bad'");
    assert_eq!(result[2]["output"], "<p>last</p>");
}

#[test]
fn batch_virtual_files_and_embedding_are_isolated() {
    let server = server();
    let reply = post(
        &server,
        "/batch",
        "application/json",
        json!([
            {"text":"Look ![x](x.png).","self-contained":true,"resource-path":["assets"],"files":{"assets/x.png":"!eA"}},
            {"text":"Look ![x](x.png).","embed-resources":true,"resource-path":["assets"]}
        ]),
    );
    let result = reply.json();
    assert_eq!(
        result[0]["output"],
        "<p>Look <img src=\"data:image/png;base64,eA==\" alt=\"x\" />.</p>"
    );
    assert_eq!(result[0]["messages"][0]["verbosity"], "INFO");
    assert_eq!(
        result[1]["output"],
        "<p>Look <img src=\"x.png\" alt=\"x\" />.</p>"
    );
    assert_eq!(
        result[1]["messages"][0],
        json!({"verbosity":"WARNING","message":"Could not fetch resource x.png"})
    );
}

#[test]
fn template_variables_override_tagged_metadata() {
    let server = server();
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({
            "text":"hi","standalone":true,"template":"$x$|$card()$",
            "files":{"card.html":"JGJvZHkk"},
            "metadata":{"x":{"t":"MetaString","c":"meta"}},"variables":{"x":"variable"}
        }),
    );
    assert_eq!(reply.json()["output"], "variable|<p>hi</p>");
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":"hi","standalone":true,"template":"$if(x)$"}),
    );
    assert!(
        reply.json()["error"]
            .as_str()
            .unwrap()
            .contains("\"custom.html\" (line 1, column 8):")
    );
}

#[test]
fn citeproc_resolves_virtual_bibliography() {
    let server = server();
    let refs = b"@book{source, title={Example}, author={Smith, Alice}, year={2024}}";
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({
            "text":"[@source]","citeproc":true,
            "metadata":{"bibliography":{"t":"MetaString","c":"refs.bib"}},
            "files":{"refs.bib":weavon_archive::media::base64_encode(refs)}
        }),
    );
    let result = reply.json();
    assert!(result["output"].as_str().unwrap().contains("Smith 2024"));
    assert_eq!(
        result["messages"],
        json!([{"verbosity":"INFO","message":"Loaded refs.bib from refs.bib"}])
    );
}

#[test]
fn docx_round_trip_and_track_changes_validation() {
    let server = server();
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":"DOCX marker","to":"docx"}),
    );
    let result = reply.json();
    assert_eq!(result["base64"], true);
    let text = format!(
        " !{}",
        result["output"].as_str().unwrap().trim_end_matches('=')
    );
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":text,"from":"docx","track-changes":"reject"}),
    );
    assert_eq!(reply.json()["output"], "<p>DOCX marker</p>");
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":text,"from":"docx","track-changes":"bogus"}),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body(),
        "Error in $['track-changes']: Unknown track changes method \"bogus\""
    );
}

#[test]
fn native_files_and_subprocess_filters_are_inaccessible() {
    let server = server();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({
            "text":"Hi","citeproc":true,"metadata":{"csl":{"t":"MetaString","c":path}}
        }),
    );
    assert!(
        reply.json()["error"]
            .as_str()
            .unwrap()
            .contains("does not exist")
    );
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":"Hi","filters":[path],"output-file":path}),
    );
    assert_eq!(reply.json()["output"], "<p>Hi</p>");
}

#[test]
fn valid_chunk_extensions_trailer_and_continue() {
    let server = server();
    let mut stream = BufReader::new(connect(&server));
    stream.get_mut().write_all(b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n").unwrap();
    let mut interim = [0; 25];
    stream.read_exact(&mut interim).unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
        .get_mut()
        .write_all(
            b"8; label = \"x\\\"y\"\r\n{\"text\":\r\n5\r\n\"hi\"}\r\n0;end\r\nX-Trace: yes\r\n\r\n",
        )
        .unwrap();
    let reply = Reply::read(stream);
    assert_eq!((reply.status, reply.body()), (200, "<p>hi</p>"));
}

#[test]
fn rejects_ambiguous_or_invalid_framing() {
    let server = server();
    for headers in [
        "Content-Length: 1\r\nContent-Length: 2\r\n",
        "Content-Length: 0, 1\r\n",
        "Content-Length: +0\r\n",
        "Content-Length: 0\r\nTransfer-Encoding: chunked\r\n",
        "Transfer-Encoding: gzip, chunked\r\n",
        "Host: second\r\n",
        "Content-Length : 0\r\n",
    ] {
        let reply = request(
            &server,
            format!("GET /version HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n"),
        );
        assert_eq!(reply.status, 400, "{headers}");
        assert_eq!(reply.header("Connection"), Some("close"));
    }
    let reply = request(&server, "GET /version HTTP/1.1\r\n\r\n");
    assert_eq!(reply.status, 400);
    let reply = request(
        &server,
        "GET /version HTTP/1.1\r\nHost: localhost\r\nContent-Length: 00, 0\r\n\r\n",
    );
    assert_eq!(reply.status, 200);
}

#[test]
fn framing_and_body_caps_apply_before_conversion() {
    let server = bind_server_with_limits(
        &config(5),
        ServerLimits {
            max_body_bytes: 16,
            ..ServerLimits::default()
        },
    )
    .unwrap();
    for (framing, status) in [
        ("Content-Length: 17\r\n\r\n", 413),
        ("Transfer-Encoding: chunked\r\n\r\n11\r\n", 413),
        ("Transfer-Encoding: chunked\r\n\r\n1;=bad\r\n", 400),
        (
            "Transfer-Encoding: chunked\r\n\r\n0\r\nContent-Length: 2\r\n\r\n",
            400,
        ),
    ] {
        let reply = request(
            &server,
            format!("POST / HTTP/1.1\r\nHost: localhost\r\n{framing}"),
        );
        assert_eq!(reply.status, status);
    }
    for headers in [
        format!("X-Pad: {}\r\n", "x".repeat(65536)),
        "X: y\r\n".repeat(128),
    ] {
        let reply = request(
            &server,
            format!("GET /version HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n"),
        );
        assert_eq!(reply.status, 431);
    }
    let reply = request(
        &server,
        format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0;x={}\r\n\r\n",
            "x".repeat(65536)
        ),
    );
    assert_eq!(reply.status, 431);
}

#[test]
fn aggregate_batch_response_limit() {
    let server = bind_server_with_limits(
        &config(5),
        ServerLimits {
            max_response_bytes: 75,
            ..ServerLimits::default()
        },
    )
    .unwrap();
    let value = json!({"text":"hi"});
    let reply = post(&server, "/", "application/json", value.clone());
    assert_eq!(reply.status, 200);
    let reply = post(&server, "/batch", "application/json", json!([value, value]));
    assert_eq!(reply.status, 500);
    assert!(reply.body.is_empty());
}

#[test]
fn zero_and_stalled_requests_timeout_without_cors() {
    let zero = bind_server(&config(0)).unwrap();
    for (method, path) in [("GET", "/version"), ("POST", "/"), ("POST", "/batch")] {
        let reply = request(
            &zero,
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nOrigin: https://example.test\r\n\r\n"
            ),
        );
        assert_eq!(reply.status, 504);
        assert_eq!(reply.header("Access-Control-Allow-Origin"), None);
        assert!(reply.body.is_empty());
    }
    let slow = bind_server(&config(1)).unwrap();
    let reply = request(
        &slow,
        "POST / HTTP/1.1\r\nHost: localhost\r\nOrigin: https://example.test\r\nContent-Type: application/json\r\nContent-Length: 40\r\n\r\n{\"text\":",
    );
    assert_eq!(reply.status, 504);
    assert_eq!(reply.header("Access-Control-Allow-Origin"), None);
    assert!(reply.body.is_empty());
}

#[test]
fn archive_reader_uses_restricted_entry_limit() {
    let server = server();
    let limit = weavon_core::Limits::restricted().max_archive_entries;
    let mut archive = weavon_archive::zip::ArchiveWriter::new();
    for index in 0..=limit {
        archive.write_stored(&format!("part-{index}"), b"").unwrap();
    }
    let data = weavon_archive::media::base64_encode(&archive.finish().unwrap());
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({"text":data,"from":"docx"}),
    );
    let value = reply.json();
    let error = value["error"].as_str().unwrap();
    assert!(
        error.contains(&format!("exceeding limit of {limit}")),
        "{error}"
    );
}

#[test]
fn default_body_limit_accepts_eight_mib_json() {
    let server = server();
    let mut body = String::from(r#"{"text":"hi"}"#);
    body.extend(std::iter::repeat_n(' ', (8 << 20) - body.len()));
    let reply = request(
        &server,
        format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        ),
    );
    assert_eq!((reply.status, reply.body()), (200, "<p>hi</p>"));
}

#[test]
fn markdown_indentation_and_fragment_line_endings() {
    let server = server();
    for (tab_stop, fragment) in [(4, "<p>x</p>"), (2, "<pre><code>\tx</code></pre>")] {
        let reply = post(
            &server,
            "/",
            "*/*",
            json!({"text":"  \tx","tab-stop":tab_stop}),
        );
        assert_eq!((reply.status, reply.body()), (200, fragment));
    }
    for (to, text, expected) in [
        ("markdown", "Hi", "Hi\n"),
        ("plain", "Hi", "Hi\n"),
        ("html", "Hi", "<p>Hi</p>"),
        ("markdown", "", ""),
        ("html", "", ""),
    ] {
        let reply = post(&server, "/", "*/*", json!({"text":text,"to":to}));
        assert_eq!((reply.status, reply.body()), (200, expected));
    }
}

#[test]
fn image_extension_applies_to_markdown_images() {
    let server = server();
    let reply = post(
        &server,
        "/",
        "*/*",
        json!({
            "text":"![a](dir.name/x) ![b](y.png)","default-image-extension":"png"
        }),
    );
    assert_eq!(
        reply.body(),
        "<p><img src=\"dir.name/x.png\" alt=\"a\" /> <img src=\"y.png\" alt=\"b\" /></p>"
    );
}

#[test]
fn http_10_accepts_requests_without_host() {
    let server = server();
    let reply = request(&server, "GET /version HTTP/1.0\r\n\r\n");
    assert_eq!((reply.status, reply.body()), (200, "3.14"));
}

#[test]
fn early_body_limit_response_arrives_with_body_in_flight() {
    let server = bind_server_with_limits(
        &config(5),
        ServerLimits {
            max_body_bytes: 1024,
            ..ServerLimits::default()
        },
    )
    .unwrap();
    let body = "a".repeat(128 << 10);
    let mut stream = connect(&server);
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let reply = Reply::read(BufReader::new(stream));
    assert_eq!(reply.status, 413);
}

#[test]
fn a_stalled_request_times_out_at_the_request_deadline() {
    // Review Neon 1.3.1: Pandoc 3.13 `pandoc-server --timeout 10` accepts a
    // pause of 3.5 seconds in a request. Only the request deadline ends the wait.
    let server = bind_server(&config(2)).unwrap();
    let start = std::time::Instant::now();
    let reply = request(&server, "GET /version HTTP/1.1\r\n");
    assert_eq!(reply.status, 504);
    assert!(start.elapsed() >= Duration::from_millis(1_900));
}

#[test]
fn batch_item_limit_is_reported_before_reading_later_items() {
    let server = server();
    let body = format!("[{},null,", "null,".repeat(255) + "null");
    let reply = request(
        &server,
        format!(
            "POST /batch HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        ),
    );
    assert_eq!(
        (reply.status, reply.body()),
        (400, "The batch has more than 256 requests.")
    );
}

#[test]
fn standalone_template_respects_the_output_limit() {
    let server = bind_server_with_limits(
        &config(5),
        ServerLimits {
            max_response_bytes: 4096,
            ..ServerLimits::default()
        },
    )
    .unwrap();
    let reply = post(
        &server,
        "/",
        "application/json",
        json!({
            "text": "Test", "standalone": true,
            "template": "$for(items)$$items$$sep$ $endfor$",
            "variables": {"items": ["x".repeat(2048), "y".repeat(2048)]}
        }),
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["error"],
        "The template exceeds the output limit."
    );
    assert_eq!(
        request(&server, "GET /version HTTP/1.0\r\n\r\n").status,
        200
    );
}

#[test]
fn markdown_references_respect_the_output_limit() {
    let server = bind_server_with_limits(
        &config(5),
        ServerLimits {
            max_response_bytes: 1024,
            ..ServerLimits::default()
        },
    )
    .unwrap();
    let text = format!("[label]: /{}\n\n[label] and [label]", "a".repeat(600));
    let reply = post(&server, "/", "application/json", json!({"text": text}));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["error"],
        "Markdown references exceed the expansion limit."
    );
    assert_eq!(
        request(&server, "GET /version HTTP/1.0\r\n\r\n").status,
        200
    );
}

fn native_server() -> ServerHandle {
    bind_server(&config(10).with_compat(CompatMode::Native)).unwrap()
}

fn raw_post(server: &ServerHandle, target: &str, body: &[u8]) -> Reply {
    raw_post_with_headers(server, target, "", body)
}

fn raw_post_with_headers(server: &ServerHandle, target: &str, headers: &str, body: &[u8]) -> Reply {
    let mut bytes = format!(
        "POST {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{headers}\r\n",
        body.len(),
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    request(server, bytes)
}

#[cfg(feature = "lua")]
const UPPER_LUA: &str = "function Str(s) s.text = string.upper(s.text); return s end";

fn inline_lua_header(source: &[u8]) -> String {
    let encoded = weavon_archive::media::base64_encode(source);
    format!("X-Weavon-Lua-Filter: {encoded}\r\n")
}

#[cfg(feature = "lua")]
#[test]
fn v1_named_lua_filter_transforms_html_pdf_and_docx() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings
        .lua_filters
        .insert("upper".into(), UPPER_LUA.into());
    let server = bind_server(&settings).unwrap();
    let reply = raw_post(
        &server,
        "/v1/convert?from=markdown&to=html&lua_filter=upper",
        b"Some words.",
    );
    assert_eq!((reply.status, reply.body()), (200, "<p>SOME WORDS.</p>\n"));
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("markdown"));
    let reply = raw_post(
        &server,
        "/v1/convert?from=markdown&to=pdf&lua_filter=upper",
        b"Some words.",
    );
    assert_pdf(&reply);
    assert_eq!(pdf_extracted_text(&reply.body), "SOME WORDS.");
    let docx = raw_post(
        &server,
        "/v1/convert?from=markdown&to=docx&lua_filter=upper",
        b"Some words.",
    );
    assert_eq!(docx.status, 200);
    let text = raw_post(&server, "/v1/convert?from=docx&to=plain", &docx.body);
    assert_eq!((text.status, text.body()), (200, "SOME WORDS.\n"));
    let reply = raw_post(&server, "/v1/convert?lua_filter=unknown", b"Some words.");
    assert_eq!(reply.status, 400);
    assert_eq!(reply.json()["error"], "The Lua filter name is unknown.");
}

#[test]
fn v1_inline_lua_is_disabled_by_default() {
    let server = native_server();
    let header = inline_lua_header(b"return {}");
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"Some words.");
    assert_eq!(reply.status, 403);
    assert_eq!(
        reply.json()["error"],
        "This server does not permit inline Lua filters."
    );
}

#[test]
fn v1_disabled_inline_lua_uses_the_regular_header_limit() {
    let server = native_server();
    let header = inline_lua_header(&vec![b'x'; 56 << 10]);
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!(reply.status, 431);
}

#[cfg(feature = "lua")]
#[test]
fn v1_inline_lua_reads_binary_docx_and_text_with_a_byte_order_mark() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    let docx = raw_post(&server, "/v1/convert?from=markdown&to=docx", b"Some words.");
    assert_eq!(docx.status, 200);
    let header = inline_lua_header(UPPER_LUA.as_bytes());
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, &docx.body);
    assert_eq!((reply.status, reply.body()), (200, "<p>SOME WORDS.</p>\n"));
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("docx"));

    let utf16 = |mark, encode: fn(u16) -> [u8; 2]| {
        let mut bytes: Vec<u8> = mark;
        bytes.extend("Some words.".encode_utf16().flat_map(encode));
        bytes
    };
    for input in [
        b"\xef\xbb\xbfSome words.".to_vec(),
        utf16(vec![0xff, 0xfe], u16::to_le_bytes),
        utf16(vec![0xfe, 0xff], u16::to_be_bytes),
    ] {
        let reply = raw_post_with_headers(
            &server,
            "/v1/convert?from=markdown&to=html",
            &header,
            &input,
        );
        assert_eq!((reply.status, reply.body()), (200, "<p>SOME WORDS.</p>\n"));
    }
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_stops_shared_inline_nodes_at_the_document_tree_limit() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    let header = inline_lua_header(
        br#"
function Pandoc(doc)
    local child = pandoc.Str("word")
    for _ = 1, 6 do
        local parent = pandoc.Emph{}
        parent.content = {child, child, child, child, child, child, child, child, child, child}
        child = parent
    end
    doc.blocks = {pandoc.Para{child}}
    return doc
end
"#,
    );
    let start = Instant::now();
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.json()["error"],
        "The Lua filter exceeded the document tree limit."
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(raw_post(&server, "/v1/convert", b"word").status, 200);
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_stops_expensive_patterns_at_the_work_limit() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    let header = inline_lua_header(br#"string.find(string.rep("a", 20000), ".-.-.-.-.-b")"#);
    let start = Instant::now();
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.json()["error"],
        "The Lua filter exceeded the string pattern limit."
    );
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(raw_post(&server, "/v1/convert", b"word").status, 200);
}

#[cfg(feature = "lua")]
#[test]
fn v1_inline_lua_applies_before_clean_and_url_resolution() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    let header = inline_lua_header(
        br#"
function Link(link)
    assert(link.target == "original.html")
    assert(link.identifier == "original")
    link.target = "changed.html"
    return link
end
"#,
    );
    let reply = raw_post_with_headers(
        &server,
        "/v1/convert?from=markdown%2Blink_attributes&to=html&clean&base_url=https%3A%2F%2Fexample.test%2Fdocs%2F",
        &header,
        b"[A link](original.html){#original}",
    );
    assert_eq!(
        (reply.status, reply.body()),
        (
            200,
            "<p><a href=\"https://example.test/docs/changed.html\">A link</a></p>\n"
        )
    );
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_rejects_bad_encoding_and_multiple_filters() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    settings
        .lua_filters
        .insert("upper".into(), UPPER_LUA.into());
    let server = bind_server(&settings).unwrap();
    let inline = inline_lua_header(UPPER_LUA.as_bytes());
    for (target, headers, message) in [
        ("/v1/convert?lua_filter=upper", inline.clone(), "only one"),
        ("/v1/convert", inline.repeat(2), "only one"),
        (
            "/v1/convert?lua_filter=upper&lua_filter=upper",
            String::new(),
            "more than once",
        ),
        (
            "/v1/convert",
            "X-Weavon-Lua-Filter: $$$\r\n".into(),
            "Base64",
        ),
        (
            "/v1/convert",
            "X-Weavon-Lua-Filter: Zg==AAAA\r\n".into(),
            "Base64",
        ),
        ("/v1/convert", inline_lua_header(&[0xff]), "UTF-8"),
    ] {
        let reply = raw_post_with_headers(&server, target, &headers, b"x");
        assert_eq!(reply.status, 400, "{target}: {}", reply.body());
        assert!(
            reply.json()["error"].as_str().unwrap().contains(message),
            "{}",
            reply.body()
        );
    }
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_caps_source_bytes_and_validates_registered_filters() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let limits = ServerLimits::default();
    let server = bind_server(&settings).unwrap();
    let prefix = format!("{UPPER_LUA}\n--");
    let source = prefix.clone() + &"x".repeat(limits.max_lua_filter_bytes - prefix.len());
    let header = inline_lua_header(source.as_bytes());
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!((reply.status, reply.body()), (200, "<p>WORD</p>\n"));
    let source = source + "x";
    let header = inline_lua_header(source.as_bytes());
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.json()["error"],
        "The Lua filter exceeds the source byte limit."
    );
    let huge = inline_lua_header(&vec![b'x'; 2 * limits.max_lua_filter_bytes]);
    let reply = raw_post_with_headers(&server, "/v1/convert", &huge, b"word");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.json()["error"],
        "The Lua filter exceeds the source byte limit."
    );
    let reply = raw_post_with_headers(&server, "/", &header, b"word");
    assert_eq!(reply.status, 431);
    settings.lua_filters.insert("large".into(), source);
    let error = bind_server(&settings).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("source byte limit"));
    settings.lua_filters.clear();
    settings.lua_filters.insert(String::new(), UPPER_LUA.into());
    assert_eq!(
        bind_server(&settings).err().unwrap().kind(),
        std::io::ErrorKind::InvalidInput
    );
    settings.lua_filters.clear();
    let limits = ServerLimits {
        max_lua_filter_bytes: 16,
        ..limits
    };
    let server = bind_server_with_limits(&settings, limits).unwrap();
    let header = inline_lua_header(UPPER_LUA.as_bytes());
    let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
    assert_eq!(reply.status, 400);
    assert!(
        reply.json()["error"]
            .as_str()
            .unwrap()
            .contains("source byte limit")
    );
}

#[test]
fn v1_pandoc_mode_rejects_lua_parameters() {
    let server = native_server();
    let header = inline_lua_header(b"return {}");
    for (target, headers) in [
        ("/v1/convert?compat=pandoc-3.13&lua_filter=upper", ""),
        ("/v1/convert?compat=pandoc-3.13", header.as_str()),
    ] {
        let reply = raw_post_with_headers(&server, target, headers, b"word");
        assert_eq!(reply.status, 400);
        assert_eq!(reply.json()["error"], "Lua filters require native mode.");
    }
}

#[cfg(feature = "lua")]
#[test]
fn pandoc_endpoints_ignore_lua_on_a_native_server() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings
        .lua_filters
        .insert("upper".into(), UPPER_LUA.into());
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    let header = inline_lua_header(b"error('This filter must not run.')");
    let single = r#"{"text":"word","from":"markdown","to":"html"}"#;
    let batch = format!("[{single}]");
    for (method, target, body) in [
        ("POST", "/?lua_filter=upper", single),
        ("POST", "/batch?lua_filter=upper", batch.as_str()),
        ("GET", "/version?lua_filter=upper", ""),
        ("GET", "/babelmark?text=word&lua_filter=upper", ""),
    ] {
        let send = |headers: &str| {
            request(
                &server,
                format!(
                    "{method} {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}\r\n{body}",
                    body.len(),
                ),
            )
        };
        let original = send("");
        let with_lua = send(&header);
        assert_eq!(original.status, 200, "{target}");
        assert_eq!(
            (with_lua.status, with_lua.body()),
            (200, original.body()),
            "{target}"
        );
        assert!(!with_lua.body().contains("WORD"));
    }
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_stops_at_instruction_and_memory_limits() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    for (source, limit) in [
        ("while true do end", "instruction limit"),
        (
            r#"local t = {}; while true do t[#t+1] = string.rep("x", 1048576) end"#,
            "memory limit",
        ),
    ] {
        let start = std::time::Instant::now();
        let header = inline_lua_header(source.as_bytes());
        let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
        assert_eq!(reply.status, 400, "{}", reply.body());
        assert!(
            reply.json()["error"].as_str().unwrap().contains(limit),
            "{}",
            reply.body()
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    let reply = raw_post(&server, "/v1/convert", b"word");
    assert_eq!((reply.status, reply.body()), (200, "<p>word</p>\n"));
}

#[cfg(feature = "lua")]
#[test]
fn v1_lua_denies_host_access_and_bytecode_without_exposing_error_details() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    let server = bind_server(&settings).unwrap();
    for source in [
        r#"assert(io.open("/etc/passwd"))"#,
        r#"os.execute("id")"#,
        r#"package.loadlib("example", "example")"#,
        "debug.getinfo(1)",
        r#"assert(load("\x1bLua", "test", "b"))"#,
        "\x1bLua",
        "function (",
        r#"error("/private/server-filter-test")"#,
    ] {
        let header = inline_lua_header(source.as_bytes());
        let reply = raw_post_with_headers(&server, "/v1/convert", &header, b"word");
        assert_eq!(reply.status, 400, "{source}: {}", reply.body());
        assert_eq!(
            reply.json(),
            json!({"error": "The Lua filter failed."}),
            "{source}"
        );
    }
}

#[cfg(not(feature = "lua"))]
#[test]
fn v1_rejects_lua_when_the_feature_is_off() {
    let mut settings = config(10).with_compat(CompatMode::Native);
    settings.allow_inline_lua_filters = true;
    settings
        .lua_filters
        .insert("filter".into(), "return {}".into());
    let server = bind_server(&settings).unwrap();
    for (target, header) in [
        ("/v1/convert?lua_filter=filter", String::new()),
        ("/v1/convert", inline_lua_header(b"return {}")),
    ] {
        let reply = raw_post_with_headers(&server, target, &header, b"word");
        assert_eq!(reply.status, 400);
        assert_eq!(
            reply.json()["error"],
            "This server build does not support Lua filters."
        );
    }
}

const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

fn raw_reply(server: &ServerHandle, bytes: &str) -> String {
    let mut stream = connect(server);
    stream.write_all(bytes.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn compat_mode_answers_native_routes_with_the_pandoc_404() {
    let server = server();
    for (method, path) in [
        ("GET", "/healthz"),
        ("GET", "/metrics"),
        ("POST", "/v1/convert"),
        ("POST", "/v1/diff"),
        ("POST", "/v1/chunk"),
        ("POST", "/v1/lint"),
    ] {
        let reply = raw_reply(
            &server,
            &format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
        assert_eq!(reply, NOT_FOUND, "{method} {path}");
    }
}

#[test]
fn native_mode_keeps_the_pandoc_routes() {
    let server = native_server();
    let reply = request(&server, "GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!((reply.status, reply.body()), (200, "3.14"));
    let reply = post(&server, "/", "application/json", json!({"text":"*hi*"}));
    assert_eq!(reply.json()["output"], "<p><em>hi</em></p>");
    let reply = raw_reply(
        &server,
        "GET /convert HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(reply, NOT_FOUND);
}

#[test]
fn native_health_and_metrics() {
    let server = native_server();
    let reply = request(&server, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        reply.json(),
        json!({"status":"ok","version":env!("CARGO_PKG_VERSION"),"mode":"native"})
    );
    let reply = raw_post(&server, "/v1/convert?from=markdown&to=html", b"*hi*");
    assert_eq!(reply.status, 200);
    let reply = request(&server, "GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(reply.status, 200);
    let reply = request(&server, "GET /nothing HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(reply.status, 404);
    let reply = request(&server, "GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/plain; version=0.0.4; charset=utf-8")
    );
    let text = reply.body();
    let value = |name: &str| -> u64 {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{name} ")))
            .unwrap()
            .parse()
            .unwrap()
    };
    for name in [
        "weavon_requests_total",
        "weavon_conversions_total",
        "weavon_errors_total",
        "weavon_timeouts_total",
        "weavon_rejected_503_total",
        "weavon_in_flight",
    ] {
        assert!(text.contains(&format!("# HELP {name} ")), "{name}");
        assert!(text.contains(&format!("# TYPE {name} ")), "{name}");
    }
    assert!(value("weavon_requests_total") >= 4);
    assert_eq!(value("weavon_conversions_total"), 1);
    assert!(value("weavon_errors_total") >= 1);
    assert_eq!(value("weavon_in_flight"), 1);
    let reply = request(
        &server,
        "POST /healthz HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n",
    );
    assert_eq!(reply.status, 405);
}

#[test]
fn v1_convert_sniffs_html_and_writes_clean_markdown() {
    let server = native_server();
    let paragraph = "The main article text explains the result in plain words for each reader. ";
    let html = format!(
        "<!DOCTYPE html><html><head><title>T</title><style>p {{ color: red }}</style></head><body>\
         <nav><a href=\"/a\">Home</a> <a href=\"/b\">About</a></nav>\
         <article><h1 id=\"x\" class=\"c\">Results</h1><p>{}</p><p><span class=\"s\">{}</span></p></article>\
         <footer>Copyright footer</footer></body></html>",
        paragraph.repeat(6),
        paragraph.repeat(4),
    );
    let reply = raw_post(
        &server,
        "/v1/convert?to=llm-markdown&main_content=true&clean=true",
        html.as_bytes(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("html"));
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/markdown; charset=utf-8")
    );
    assert!(
        reply
            .header("X-Weavon-Duration-Ms")
            .unwrap()
            .parse::<u64>()
            .is_ok()
    );
    let body = reply.body();
    assert!(body.starts_with("# Results\n"), "{body}");
    assert!(body.contains("The main article text"), "{body}");
    for noise in ["Home", "Copyright", "color", "{", "<span"] {
        assert!(!body.contains(noise), "{noise} in {body}");
    }
}

#[test]
fn v1_convert_writes_raw_docx_bytes() {
    let server = native_server();
    let reply = raw_post(
        &server,
        "/v1/convert?from=markdown&to=docx",
        b"# Title\n\nText.\n",
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    );
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("markdown"));
    assert!(reply.body.starts_with(b"PK\x03\x04"));
    assert_eq!(
        reply.header("Content-Length"),
        Some(reply.body.len().to_string().as_str())
    );
    // The DOCX output goes back in as raw bytes, and the format is sniffed.
    let back = raw_post(&server, "/v1/convert?to=markdown", &reply.body);
    assert_eq!(back.status, 200, "{}", back.body());
    assert_eq!(back.header("X-Weavon-Detected-Format"), Some("docx"));
    assert!(back.body().contains("Title"), "{}", back.body());
}

#[test]
fn v1_diff_writes_criticmarkup_and_a_docx_redline() {
    let server = native_server();
    let body = json!({"old":"The cat sat.\n","new":"The dog sat.\n","author":"Ann"}).to_string();
    let reply = raw_post(&server, "/v1/diff", body.as_bytes());
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(reply.body(), "The {~~cat~>dog~~} sat.\n");
    let body =
        json!({"old":"The cat sat.","new":"The dog sat.","to":"docx","author":"Ann"}).to_string();
    let reply = raw_post(&server, "/v1/diff", body.as_bytes());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    );
    assert!(reply.body.starts_with(b"PK\x03\x04"));
    for bad in [
        r#"{"old":"a"}"#,
        r#"{"old":"a","new":"b","to":"odt"}"#,
        "[",
        r#"{"old":"a","new":"b","x":1}"#,
    ] {
        let reply = raw_post(&server, "/v1/diff", bad.as_bytes());
        assert_eq!(reply.status, 400, "{bad}");
        assert!(reply.json()["error"].is_string());
    }
}

/// Checks a PDF response from the embedded engine.
fn assert_pdf(reply: &Reply) {
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    assert_eq!(reply.header("Content-Type"), Some("application/pdf"));
    assert!(reply.body.starts_with(b"%PDF-1.7"));
    assert!(reply.body.ends_with(b"%%EOF\n"));
    assert_eq!(
        reply.header("Content-Length"),
        Some(reply.body.len().to_string().as_str())
    );
    // The engine writes a tagged PDF (PDF/UA) with compressed page content.
    let text = String::from_utf8_lossy(&reply.body);
    assert!(
        text.contains("/MarkInfo << /Marked true >>"),
        "no /MarkInfo"
    );
    assert!(text.contains("/StructTreeRoot "), "no /StructTreeRoot");
    assert!(
        text.contains("/Filter /FlateDecode"),
        "no compressed stream"
    );
}

fn pdf_extracted_text(pdf: &[u8]) -> String {
    let mut ctx = weavon::Context::pure();
    let doc = weavon_pdf::read_pdf(pdf, &weavon::ReaderOptions::default(), &mut ctx).unwrap();
    weavon::shared::stringify_blocks(&doc.blocks).into_string()
}

#[test]
fn v1_convert_writes_pdf_with_the_embedded_engine() {
    let server = native_server();
    let reply = raw_post(
        &server,
        "/v1/convert?from=markdown&to=pdf",
        b"# Title\n\nHello PDF.\n",
    );
    assert_pdf(&reply);
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("markdown"));
    let extracted = pdf_extracted_text(&reply.body);
    assert!(extracted.contains("Hello PDF."), "{extracted}");
    // HTML input is sniffed, and the main content and clean options apply.
    let html = b"<html><body><nav>Menu</nav><main><p>Article words.</p></main></body></html>";
    let reply = raw_post(&server, "/v1/convert?to=pdf&main_content&clean", html);
    assert_pdf(&reply);
    assert_eq!(reply.header("X-Weavon-Detected-Format"), Some("html"));
    let text = pdf_extracted_text(&reply.body);
    assert!(text.contains("Article") && !text.contains("Menu"), "{text}");
    // In compat mode, `pdf` is an unknown writer.
    let reply = raw_post(&server, "/v1/convert?to=pdf&compat=pandoc-3.13", b"x");
    assert_eq!(reply.status, 400);
    assert!(reply.json()["error"].is_string());

    let limits = ServerLimits {
        max_response_bytes: 512,
        ..ServerLimits::default()
    };
    let small =
        bind_server_with_limits(&config(10).with_compat(CompatMode::Native), limits).unwrap();
    let reply = raw_post(&small, "/v1/convert?to=pdf", b"Some text.\n");
    assert_eq!(reply.status, 400);
    assert!(reply.json()["error"].as_str().unwrap().contains("bytes"));
}

#[test]
fn v1_reads_pdf_input_in_native_mode_only() {
    let server = native_server();
    let pdf = raw_post(
        &server,
        "/v1/convert?from=markdown&to=pdf",
        b"# Title\n\nHello *world* paragraph.\n\n- one\n- two\n",
    );
    assert_pdf(&pdf);
    let expected = "# Title\n\nHello *world* paragraph.\n\n- one\n- two\n";
    // `from=pdf` and the sniffed `%PDF-` signature select the PDF reader.
    for target in [
        "/v1/convert?from=pdf&to=markdown",
        "/v1/convert?to=markdown",
    ] {
        let reply = raw_post(&server, target, &pdf.body);
        assert_eq!((reply.status, reply.body()), (200, expected), "{target}");
        assert_eq!(
            reply.header("X-Weavon-Detected-Format"),
            Some("pdf"),
            "{target}"
        );
    }
    let reply = raw_post(&server, "/v1/chunk?from=pdf", &pdf.body);
    assert_eq!(reply.status, 200, "{}", reply.body());
    let chunk: Value = serde_json::from_str(reply.body().lines().next().unwrap()).unwrap();
    assert_eq!(chunk["heading_path"], json!(["Title"]));
    assert!(
        chunk["markdown"]
            .as_str()
            .unwrap()
            .contains("Hello *world*")
    );
    // PDF to PDF reads the input and writes it again.
    let again = raw_post(&server, "/v1/convert?to=pdf", &pdf.body);
    assert_pdf(&again);
    assert_eq!(again.header("X-Weavon-Detected-Format"), Some("pdf"));

    // Compat mode does not know the `pdf` reader.
    let reply = raw_post(
        &server,
        "/v1/convert?from=pdf&to=html&compat=pandoc-3.13",
        &pdf.body,
    );
    assert_eq!(reply.status, 400);
    assert_eq!(reply.json()["error"], "Unknown input format 'pdf'.");
    let compat = server_with_pdf_request(&pdf.body);
    assert_eq!(compat, PANDOC_PDF_INPUT);
}

/// The error of Pandoc 3.13 for PDF input, from `pandoc server`.
const PANDOC_PDF_INPUT: &str =
    "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF.";

/// Sends PDF bytes to the Pandoc-compatible `/` route of a compat server.
/// Returns the error text, after a check that both response forms agree.
fn server_with_pdf_request(pdf: &[u8]) -> String {
    let server = server();
    let text = weavon_archive::media::base64_encode(pdf);
    let body = json!({"text":text,"from":"pdf","to":"markdown"});
    let reply = post(&server, "/", "*/*", body.clone());
    assert_eq!(reply.status, 500);
    let reply_json = post(&server, "/", "application/json", body);
    assert_eq!(reply_json.status, 200);
    assert_eq!(reply_json.json()["error"], reply.body());
    reply.body().to_owned()
}

#[test]
fn v1_diff_writes_a_pdf_redline() {
    let server = native_server();
    let body = json!({"old":"The cat sat.","new":"The dog sat.","to":"pdf","author":"Ann"});
    let reply = raw_post(&server, "/v1/diff", body.to_string().as_bytes());
    assert_pdf(&reply);
    let text = pdf_extracted_text(&reply.body);
    assert!(text.contains("cat") && text.contains("dog"), "{text}");
}

#[test]
fn v1_convert_writes_svg_math_on_request() {
    let server = native_server();
    let body = b"Inline $x^2$ and $$\\frac{a}{b}$$\n";
    let reply = raw_post(&server, "/v1/convert?from=markdown&to=html&math=svg", body);
    assert_eq!(reply.status, 200, "{}", reply.body());
    let html = reply.body();
    assert_eq!(html.matches("<svg ").count(), 2, "{html}");
    assert!(html.contains("class=\"math inline\"") && html.contains("class=\"math display\""));
    assert!(
        !html.contains("<math") && !html.contains("<script"),
        "{html}"
    );
    // The default is MathML, and `math=plain` gives HTML text.
    let reply = raw_post(&server, "/v1/convert?from=markdown&to=html", body);
    assert!(reply.body().contains("<math") && !reply.body().contains("<svg"));
    let reply = raw_post(
        &server,
        "/v1/convert?from=markdown&to=html&math=plain",
        body,
    );
    assert!(!reply.body().contains("<math") && !reply.body().contains("<svg"));
    // Compat mode refuses SVG math, and an unknown value gives 400.
    for target in [
        "/v1/convert?to=html&math=svg&compat=pandoc-3.13",
        "/v1/convert?to=html&math=katex",
    ] {
        let reply = raw_post(&server, target, body);
        assert_eq!(reply.status, 400, "{target}");
        assert!(reply.json()["error"].is_string(), "{target}");
    }
}

#[test]
fn v1_chunk_writes_json_lines() {
    let server = native_server();
    let mut source = String::from("# Intro\n\n");
    for index in 0..40 {
        source.push_str(&format!(
            "Sentence number {index} of the first part has some words.\n\n"
        ));
    }
    source.push_str("## Details\n\nMore text.\n");
    let reply = raw_post(
        &server,
        "/v1/chunk?from=markdown&max_tokens=128",
        source.as_bytes(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/x-ndjson; charset=utf-8")
    );
    let chunks: Vec<Value> = reply
        .body()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(chunks.len() > 2, "{}", reply.body());
    for chunk in &chunks {
        assert!(chunk["token_estimate"].as_u64().unwrap() <= 128 + 64);
    }
    assert_eq!(chunks[0]["heading_path"], json!(["Intro"]));
    assert_eq!(
        chunks.last().unwrap()["heading_path"],
        json!(["Intro", "Details"])
    );
}

#[test]
fn v1_lint_writes_sarif() {
    let server = native_server();
    let source = "# Top\n\n### Deep\n\n![](image.png)\n";
    let reply = raw_post(&server, "/v1/lint?format=sarif", source.as_bytes());
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/sarif+json; charset=utf-8")
    );
    let sarif = reply.json();
    assert_eq!(sarif["version"], "2.1.0");
    let rules: Vec<&str> = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["ruleId"].as_str().unwrap())
        .collect();
    assert!(rules.contains(&"W001"), "{rules:?}");
    assert!(rules.contains(&"W002"), "{rules:?}");
    let reply = raw_post(&server, "/v1/lint?format=human", source.as_bytes());
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/plain; charset=utf-8")
    );
    assert!(reply.body().contains("W001"), "{}", reply.body());
}

#[test]
fn v1_request_errors_have_json_bodies() {
    let server = native_server();
    for path in ["/v1/convert", "/v1/diff", "/v1/chunk", "/v1/lint"] {
        let reply = request(
            &server,
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        );
        assert_eq!(reply.status, 405, "{path}");
        assert_eq!(reply.header("Allow"), Some("POST"));
        assert!(reply.json()["error"].is_string());
    }
    for target in [
        "/v1/convert?standalone=maybe",
        "/v1/convert?to=nonsense",
        "/v1/convert?from=nonsense",
        "/v1/convert?compat=pandoc-2",
        "/v1/convert?unknown=1",
        "/v1/convert?to=html&to=docx",
        "/v1/convert?to=%zz",
        "/v1/chunk?max_tokens=0",
        "/v1/chunk?overlap=-3",
        "/v1/lint?format=xml",
    ] {
        let reply = raw_post(&server, target, b"text");
        assert_eq!(reply.status, 400, "{target}");
        assert_eq!(
            reply.header("Content-Type"),
            Some("application/json; charset=utf-8")
        );
        assert!(reply.json()["error"].is_string(), "{target}");
    }
    let reply = raw_post(&server, "/v1/other", b"");
    assert_eq!(reply.status, 404);
    assert!(reply.json()["error"].is_string());

    let limits = ServerLimits {
        max_body_bytes: 16,
        ..ServerLimits::default()
    };
    let small =
        bind_server_with_limits(&config(10).with_compat(CompatMode::Native), limits).unwrap();
    let reply = raw_post(&small, "/v1/convert", &[b'a'; 64]);
    assert_eq!(reply.status, 413);
    assert!(reply.json()["error"].is_string());
    let reply = raw_post(&small, "/v1/convert?to=plain", b"short");
    assert_eq!((reply.status, reply.body()), (200, "short\n"));
}

#[test]
fn v1_large_responses_are_client_errors() {
    let limits = ServerLimits {
        max_response_bytes: 64,
        ..ServerLimits::default()
    };
    let small =
        bind_server_with_limits(&config(10).with_compat(CompatMode::Native), limits).unwrap();
    let reply = raw_post(&small, "/v1/convert?to=plain", &[b'a'; 200]);
    assert_eq!(reply.status, 400, "{}", reply.body());
    assert!(reply.json()["error"].is_string());
}

#[test]
fn v1_chunk_stops_at_the_output_limit_with_a_large_title() {
    let server = native_server();
    let mut source = format!("---\ntitle: {}\n---\n\n", "t".repeat(1 << 20));
    for index in 0..2_000 {
        source.push_str(&format!("w{index}\n\n"));
    }
    let reply = raw_post(&server, "/v1/chunk?max_tokens=1", source.as_bytes());
    assert_eq!(reply.status, 400, "{}", reply.body());
    let error = reply.json()["error"].as_str().unwrap().to_owned();
    assert!(error.contains("output limit"), "{error}");
}

#[test]
fn v1_responses_expose_the_weavon_headers_to_browsers() {
    let server = native_server();
    let body = b"*hi*";
    let mut bytes = format!(
        "POST /v1/convert?from=markdown&to=html HTTP/1.1\r\nHost: localhost\r\nOrigin: https://app.test\r\nContent-Length: {}\r\n\r\n",
        body.len(),
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    let reply = request(&server, bytes);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("Access-Control-Allow-Origin"), Some("*"));
    assert_eq!(
        reply.header("Access-Control-Expose-Headers"),
        Some("X-Weavon-Detected-Format, X-Weavon-Duration-Ms")
    );
}

/// `I-SERVER-02`: Pandoc 3.13 `pandoc-server` keeps an `HTTP/1.1` connection
/// open. Each request on one socket gets its response; `Connection: close`
/// ends the connection after its response.
#[test]
fn http_11_requests_share_one_connection() {
    let server = server();
    let mut stream = BufReader::new(connect(&server));
    let send = |stream: &mut BufReader<TcpStream>, bytes: &str, head: bool| {
        stream.get_mut().write_all(bytes.as_bytes()).unwrap();
        Reply::read_after(stream, head)
    };
    let reply = send(
        &mut stream,
        "GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.body()), (200, "3.14"));
    assert_eq!(reply.header("Connection"), None);
    let reply = send(
        &mut stream,
        "GET /version HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.json()), (200, json!("3.14")));
    let reply = send(
        &mut stream,
        "GET /version HTTP/1.1\r\nHost: localhost\r\nAccept: text/plain\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.body()), (200, "3.14"));
    // A 404 is a normal response: the connection stays open.
    let reply = send(
        &mut stream,
        "GET /nothing HTTP/1.1\r\nHost: localhost\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.header("Connection")), (404, None));
    let reply = send(
        &mut stream,
        "HEAD /version HTTP/1.1\r\nHost: localhost\r\n\r\n",
        true,
    );
    assert_eq!(reply.status, 200);
    let batch = json!([{"text":"*a*"},{"text":"b","to":"plain"}]).to_string();
    let reply = send(
        &mut stream,
        &format!(
            "POST /batch HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\n\r\n{batch}",
            batch.len()
        ),
        false,
    );
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(reply.json()[0]["output"], "<p><em>a</em></p>");
    assert_eq!(reply.json()[1]["output"], "b\n");
    let body = json!({"text":"*hi*"}).to_string();
    let reply = send(
        &mut stream,
        &format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
        false,
    );
    assert_eq!(reply.json()["output"], "<p><em>hi</em></p>");
    assert_eq!(reply.header("Connection"), Some("close"));
    // The server closed the connection after the last response.
    let mut rest = Vec::new();
    assert_eq!(stream.read_to_end(&mut rest).unwrap(), 0);
}

/// Two requests in one write get two responses in order.
#[test]
fn pipelined_requests_get_responses_in_order() {
    let server = server();
    let mut stream = BufReader::new(connect(&server));
    stream
        .get_mut()
        .write_all(
            b"GET /version HTTP/1.1\r\nHost: localhost\r\n\r\nGET /version HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let first = Reply::read(&mut stream);
    assert_eq!((first.status, first.header("Connection")), (200, None));
    let second = Reply::read(&mut stream);
    assert_eq!(
        (second.status, second.header("Connection")),
        (200, Some("close"))
    );
}

/// An `HTTP/1.0` request and a request with an error close the connection.
#[test]
fn http_10_and_errors_close_the_connection() {
    let server = server();
    for bytes in [
        "GET /version HTTP/1.0\r\n\r\n",
        "GET /version HTTP/1.1\r\nHost: localhost\r\nContent-Length: x\r\n\r\n",
    ] {
        let mut stream = BufReader::new(connect(&server));
        stream.get_mut().write_all(bytes.as_bytes()).unwrap();
        let reply = Reply::read(&mut stream);
        assert_eq!(reply.header("Connection"), Some("close"), "{bytes:?}");
    }
}

/// An idle persistent connection closes after the idle time, and the
/// server stops the connection after 64 requests.
#[test]
fn persistent_connections_have_an_idle_time_and_a_request_cap() {
    let short = bind_server(&config(1)).unwrap();
    let mut stream = BufReader::new(connect(&short));
    stream
        .get_mut()
        .write_all(b"GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    assert_eq!(Reply::read(&mut stream).status, 200);
    let started = std::time::Instant::now();
    let mut rest = Vec::new();
    assert_eq!(stream.read_to_end(&mut rest).unwrap(), 0);
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert!(started.elapsed() < Duration::from_secs(4));

    let server = server();
    let mut stream = BufReader::new(connect(&server));
    let mut closed_after = None;
    for index in 1..=64 {
        stream
            .get_mut()
            .write_all(b"GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let reply = Reply::read(&mut stream);
        assert_eq!(reply.status, 200);
        if reply.header("Connection") == Some("close") {
            closed_after = Some(index);
            break;
        }
    }
    assert_eq!(closed_after, Some(64));
}

/// Idle persistent connections cannot hold all connection workers: past
/// the keep-alive places (a quarter of the 64 workers), each response has
/// `Connection: close`, and a connection that closes frees its place.
#[test]
fn keep_alive_degrades_to_connection_close_under_the_cap() {
    let server = server();
    let ask = |stream: &mut BufReader<TcpStream>| {
        stream
            .get_mut()
            .write_all(b"GET /version HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        Reply::read(stream)
    };
    let mut idle = Vec::new();
    for _ in 0..16 {
        let mut stream = BufReader::new(connect(&server));
        let reply = ask(&mut stream);
        assert_eq!((reply.status, reply.header("Connection")), (200, None));
        idle.push(stream);
    }
    let mut extra = BufReader::new(connect(&server));
    let reply = ask(&mut extra);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("Connection"), Some("close"));
    // A closed idle connection gives its place back.
    drop(idle.pop());
    let mut place = None;
    for _ in 0..50 {
        let mut stream = BufReader::new(connect(&server));
        let reply = ask(&mut stream);
        if reply.header("Connection").is_none() {
            place = Some(stream);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        place.is_some(),
        "a freed place must permit keep-alive again"
    );
    drop(idle);
    server.shutdown().unwrap();
}

#[test]
fn dense_json_payload_exceeding_max_values_is_rejected_with_400() {
    let server = server();

    // 300,000 JSON values (> MAX_JSON_VALUES = 262,144) in a ~600 KB payload
    // (well below the 8 MiB HTTP body cap) must be rejected immediately during parsing.
    let mut dense = String::with_capacity(620_000);
    dense.push_str(r#"{"text":"hi","variables":{"a":["#);
    for i in 0..300_000 {
        if i > 0 {
            dense.push(',');
        }
        dense.push('1');
    }
    dense.push_str("]}}");

    let reply = request(
        &server,
        format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\n\r\n{dense}",
            dense.len(),
        ),
    );
    assert_eq!(
        (reply.status, reply.body()),
        (400, "The JSON request has too many values.")
    );

    // Same limit enforced cumulatively across `/batch` items during prefix parsing.
    let mut item = String::with_capacity(310_000);
    item.push_str(r#"{"text":"hi","variables":{"a":["#);
    for i in 0..150_000 {
        if i > 0 {
            item.push(',');
        }
        item.push('1');
    }
    item.push_str("]}}");
    let batch_body = format!("[{item},{item}]");
    let reply = request(
        &server,
        format!(
            "POST /batch HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\n\r\n{batch_body}",
            batch_body.len(),
        ),
    );
    assert_eq!(
        (reply.status, reply.body()),
        (400, "The JSON request has too many values.")
    );

    server.shutdown().unwrap();
}

#[test]
fn v1_standalone_html_stamps_weavon_generator_and_non_empty_title() {
    let server = native_server();
    let with_heading = raw_post(
        &server,
        "/v1/convert?from=markdown&to=html&standalone=true",
        b"# Quarterly Report\n\nBody.\n",
    );
    assert_eq!(with_heading.status, 200);
    let body = with_heading.body();
    let expected_gen = format!(
        "<meta name=\"generator\" content=\"weavon {}\" />",
        weavon::WEAVON_VERSION
    );
    assert!(body.contains(&expected_gen), "{body}");
    assert!(!body.contains("content=\"pandoc \""), "{body}");
    assert!(body.contains("<title>Quarterly Report</title>"), "{body}");

    let no_heading = raw_post(
        &server,
        "/v1/convert?from=markdown&to=html&standalone=true",
        b"Just a paragraph.\n",
    );
    assert_eq!(no_heading.status, 200);
    let body = no_heading.body();
    assert!(body.contains("<title>Document</title>"), "{body}");
    assert!(!body.contains("<title></title>"), "{body}");
}

#[test]
fn v1_lint_accepts_text_format_alias() {
    let server = native_server();
    let reply = raw_post(
        &server,
        "/v1/lint?from=markdown&format=text",
        b"# Title\n\n![](img.png)\n",
    );
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/plain; charset=utf-8")
    );
    assert!(reply.body().contains("W002"), "{}", reply.body());
}

#[test]
fn idle_half_open_connections_do_not_starve_healthz() {
    // More than the 64 connection workers. Each idle connection holds two
    // descriptors in this process, so 100 stays under the macOS default
    // `ulimit -n` of 256.
    const IDLE: usize = 100;
    let server = bind_server(&config(10).with_compat(CompatMode::Native)).unwrap();
    let idle = (0..IDLE)
        .map(|_| TcpStream::connect(server.local_addr()))
        .collect::<std::io::Result<Vec<_>>>()
        .expect("open idle connections");
    let started = std::time::Instant::now();
    let reply = request(&server, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(reply.status, 200, "{}", reply.body());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "healthz starved for {:?}",
        started.elapsed()
    );
    drop(idle);
    server.shutdown().unwrap();
}
