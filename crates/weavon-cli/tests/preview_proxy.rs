//! The requests that `weavon preview` accepts, and slow clients that do not
//! send a complete request.

#![cfg(feature = "server")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

struct Preview {
    child: Child,
    dir: PathBuf,
    addr: String,
}

impl Preview {
    fn start(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("doc.md"), "# Title\n\nThe text.\n").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(["preview", "doc.md", "--port", "0"])
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let (_, addr) = line.trim().rsplit_once("http://").expect("the address");
        let addr = addr.trim_end_matches('/').to_owned();
        Self { child, dir, addr }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(&self.addr).unwrap();
        stream.set_read_timeout(Some(REPLY_TIMEOUT)).unwrap();
        stream
    }

    /// Returns the first line of the reply.
    fn status(&self, request: &str, headers: &str) -> String {
        let (method, _) = request.split_once(' ').unwrap();
        let body = if method == "POST" {
            r#"{"line":1}"#
        } else {
            ""
        };
        self.reply(&format!(
            "{request} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.addr,
            body.len()
        ))
    }

    /// Sends `text` and returns the first line of the reply.
    fn reply(&self, text: &str) -> String {
        let mut stream = self.connect();
        stream.write_all(text.as_bytes()).unwrap();
        let mut line = String::new();
        let _ = BufReader::new(stream).read_line(&mut line);
        line.trim().to_owned()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const UPGRADE: &str = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

#[test]
fn only_a_page_of_the_same_origin_gets_a_reply() {
    let preview = Preview::start("preview-origin");
    let port = preview.addr.rsplit_once(':').unwrap().1;
    let other_origins = [
        "http://127.0.0.1:9999".to_owned(),
        "http://127.0.0.1".to_owned(),
        format!("http://localhost:{port}"),
        format!("https://{}", preview.addr),
        "null".to_owned(),
    ];
    for (request, headers, expected) in [
        ("GET /", "", "HTTP/1.1 200 OK"),
        ("GET /content", "", "HTTP/1.1 200 OK"),
        ("GET /sourcemap", "", "HTTP/1.1 200 OK"),
        ("GET /cursor", "", "HTTP/1.1 200 OK"),
        ("GET /events", "", "HTTP/1.1 200 OK"),
        ("GET /cursor/events", "", "HTTP/1.1 200 OK"),
        ("POST /cursor", "", "HTTP/1.1 200 OK"),
        ("POST /sync", "", "HTTP/1.1 200 OK"),
        ("POST /scroll", "", "HTTP/1.1 200 OK"),
        ("GET /ws", UPGRADE, "HTTP/1.1 101 Switching Protocols"),
    ] {
        assert_eq!(preview.status(request, headers), expected, "{request}");
        let same = format!("{headers}Origin: http://{}\r\n", preview.addr);
        assert_eq!(preview.status(request, &same), expected, "{request}");
        for origin in &other_origins {
            assert_eq!(
                preview.status(request, &format!("{headers}Origin: {origin}\r\n")),
                "HTTP/1.1 403 Forbidden",
                "{request} from {origin}"
            );
        }
    }
}

#[test]
fn clients_without_a_complete_request_delay_no_other_client() {
    let preview = Preview::start("preview-slow");
    let long_header = format!("GET / HTTP/1.1\r\nX-Pad: {}\r\n", "A".repeat(4100));
    for start in ["", "GET /content HTTP/1.1\r\n", &long_header] {
        let mut slow: Vec<TcpStream> = (0..75).map(|_| preview.connect()).collect();
        for client in &mut slow {
            client.write_all(start.as_bytes()).unwrap();
        }
        for request in ["GET /", "GET /content", "GET /"] {
            assert_eq!(preview.status(request, ""), "HTTP/1.1 200 OK", "{start:?}");
            for client in &mut slow {
                let _ = client.write_all(b"x");
            }
        }
        for client in &mut slow {
            let read = client.read(&mut [0]);
            assert!(
                matches!(&read, Ok(0))
                    || read
                        .as_ref()
                        .is_err_and(|error| error.kind() == ErrorKind::ConnectionReset),
                "the program must close a slow client: {read:?}"
            );
        }
    }
}

#[test]
fn a_long_header_in_two_parts_gets_a_reply() {
    let preview = Preview::start("preview-long-header");
    let mut stream = preview.connect();
    write!(
        stream,
        "GET /content HTTP/1.1\r\nHost: {}\r\nCookie: {}",
        preview.addr,
        "a".repeat(8 << 10)
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    stream.write_all(b"b\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
    assert!(reply.contains("The text."), "{reply}");
}

#[test]
fn a_control_byte_in_a_line_of_the_head_gets_a_bad_request() {
    let preview = Preview::start("preview-control-bytes");
    std::fs::write(preview.dir.join("ok.png"), b"\x89PNG").unwrap();
    let addr = &preview.addr;
    for path in ["/ok.png", "/content"] {
        for byte in ["\n", "\r", "\0"] {
            for text in [
                format!(
                    "GET {path} HTTP/1.1\r\nHost: {addr}\r\nX-Smug: a{byte}Origin: http://evil.example\r\n\r\n"
                ),
                format!(
                    "GET {path} HTTP/1.1{byte}Origin: http://evil.example\r\nHost: {addr}\r\n\r\n"
                ),
            ] {
                assert_eq!(preview.reply(&text), "HTTP/1.1 400 Bad Request", "{text:?}");
            }
        }
        assert_eq!(
            preview.status(&format!("GET {path}"), "X-Tab: a\tb\r\n"),
            "HTTP/1.1 200 OK",
            "{path}"
        );
    }
}

#[test]
fn only_the_port_of_the_preview_gets_a_reply() {
    let preview = Preview::start("preview-port");
    std::fs::write(preview.dir.join("ok.png"), b"\x89PNG").unwrap();
    let port: u16 = preview.addr.rsplit_once(':').unwrap().1.parse().unwrap();
    let request = |path: &str, host: &str, origin: Option<&str>| {
        let upgrade = if path == "/ws" { UPGRADE } else { "" };
        let origin =
            origin.map_or_else(String::new, |origin| format!("Origin: http://{origin}\r\n"));
        preview.reply(&format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\n{upgrade}{origin}\r\n"
        ))
    };
    for (path, expected) in [
        ("/", "HTTP/1.1 200 OK"),
        ("/content", "HTTP/1.1 200 OK"),
        ("/ok.png", "HTTP/1.1 200 OK"),
        ("/ws", "HTTP/1.1 101 Switching Protocols"),
    ] {
        for host in ["127.0.0.1", "localhost", "[::1]"] {
            let own = format!("{host}:{port}");
            assert_eq!(request(path, &own, None), expected, "{path} {own}");
            assert_eq!(request(path, &own, Some(&own)), expected, "{path} {own}");
            for other in [
                host.to_owned(),
                format!("{host}:0"),
                format!("{host}:00000"),
                format!("{host}:00080"),
                format!("{host}:01234"),
                format!("{host}:0{port}"),
                format!("{host}:{}", port ^ 1),
            ] {
                for (host, origin) in [
                    (&other, None),
                    (&other, Some(other.as_str())),
                    (&own, Some(other.as_str())),
                    (&other, Some(own.as_str())),
                ] {
                    assert_eq!(
                        request(path, host, origin),
                        "HTTP/1.1 403 Forbidden",
                        "{path} for {host} from {origin:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_closed_event_stream_gives_its_place_to_the_next_client() {
    const PLACES: usize = 16;
    let preview = Preview::start("preview-closed-events");
    for path in ["/events", "/cursor/events"] {
        for count in 0..20 {
            assert_eq!(
                preview.status(&format!("GET {path}"), ""),
                "HTTP/1.1 200 OK",
                "{path} after {count} closed streams"
            );
        }
    }
    // Each place becomes free soon after its client closes.
    let open_stream = || {
        let stream = (0..1_000).find_map(|_| {
            let mut stream = preview.connect();
            write!(
                stream,
                "GET /events HTTP/1.1\r\nHost: {}\r\n\r\n",
                preview.addr
            )
            .unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            if line.starts_with("HTTP/1.1 200 OK") {
                return Some(stream);
            }
            std::thread::sleep(Duration::from_millis(20));
            None
        });
        stream.expect("a place becomes free")
    };
    let open: Vec<TcpStream> = (0..PLACES).map(|_| open_stream()).collect();
    let full = "HTTP/1.1 503 Service Unavailable";
    assert_eq!(preview.status("GET /events", ""), full);
    assert_eq!(preview.status("GET /content", ""), "HTTP/1.1 200 OK");
    drop(open);
    drop(open_stream());
}

#[test]
fn a_page_loads_while_each_event_stream_and_each_socket_is_open() {
    let preview = Preview::start("preview-all-streams");
    let mut open = Vec::new();
    for (path, headers, count) in [("/events", "", 16), ("/ws", UPGRADE, 16)] {
        for _ in 0..count {
            let mut stream = preview.connect();
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {}\r\n{headers}\r\n",
                preview.addr
            )
            .unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert!(line.contains(" 200 ") || line.contains(" 101 "), "{line}");
            open.push(stream);
        }
    }
    for request in ["GET /", "GET /content", "GET /cursor"] {
        assert_eq!(preview.status(request, ""), "HTTP/1.1 200 OK", "{request}");
    }
}
