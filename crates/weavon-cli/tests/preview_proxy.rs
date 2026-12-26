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
        let mut stream = self.connect();
        let text = format!(
            "{request} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.addr,
            body.len()
        );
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
