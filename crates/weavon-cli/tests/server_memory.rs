//! The memory limit of `weavon server`. Each conversion runs in a worker
//! process, a conversion over the limit gets `413` with the named error, and
//! the server goes on.

#![cfg(feature = "server")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed command or socket operation stops the test"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStderr, Command, Stdio};

#[cfg(unix)]
mod process;

const MEMORY_ERROR: &str = "The conversion needs more than 32 MiB of memory.";

struct Server(Child, BufReader<ChildStderr>);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(options: &[&str]) -> (Server, String) {
    start_program(env!("CARGO_BIN_EXE_weavon").as_ref(), options)
}

fn start_program(program: &std::path::Path, options: &[&str]) -> (Server, String) {
    let mut child = Command::new(program)
        .args(["server", "--port", "0"])
        .args(options)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("weavon starts");
    let mut line = String::new();
    let mut log = BufReader::new(child.stderr.take().expect("stderr is piped"));
    log.read_line(&mut line)
        .expect("the server writes its address");
    let address = line
        .trim()
        .strip_prefix("Starting server on ")
        .and_then(|rest| rest.strip_suffix("..."))
        .unwrap_or_else(|| panic!("no address in {line:?}"))
        .to_owned();
    (Server(child, log), address)
}

fn post(address: &str, target: &str, content_type: &str, body: &[u8]) -> (u16, String) {
    post_with_header(address, target, content_type, "", body)
}

fn post_with_header(
    address: &str,
    target: &str,
    content_type: &str,
    header: &str,
    body: &[u8],
) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("the server accepts");
    write!(
        stream,
        "POST {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: {content_type}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("no status in {head:?}"));
    (status, body.to_owned())
}

fn big_markdown() -> String {
    "Some *emphasis*, a [link](https://example.com) and `code` in a paragraph.\n\n".repeat(40_000)
}

fn pandoc_json(text: &str, to: &str) -> Vec<u8> {
    serde_json::json!({"text": text, "from": "markdown", "to": to})
        .to_string()
        .into_bytes()
}

#[test]
fn a_conversion_over_the_memory_limit_gets_413_and_the_server_goes_on() {
    let (mut server, address) = start(&["--max-memory", "32"]);
    let pid = server.0.id();
    let big = big_markdown();

    let (status, body) = post(
        &address,
        "/",
        "application/json",
        &pandoc_json(&big, "native"),
    );
    assert_eq!(status, 413, "{body}");
    assert_eq!(body, MEMORY_ERROR);

    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=native",
        "text/markdown",
        big.as_bytes(),
    );
    assert_eq!(status, 413, "{body}");
    let error: serde_json::Value = serde_json::from_str(&body).expect("a JSON error");
    assert_eq!(error["error"], MEMORY_ERROR);

    for _ in 0..8 {
        let (status, body) = post(
            &address,
            "/",
            "application/json",
            &pandoc_json("A *small* document.", "html"),
        );
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, "<p>A <em>small</em> document.</p>");
    }
    assert_eq!(server.0.id(), pid);
    assert!(
        server.0.try_wait().unwrap().is_none(),
        "the server is still running"
    );
}

#[test]
fn max_memory_must_be_a_positive_number_of_mebibytes() {
    for value in ["0", "lots"] {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(["server", "--max-memory", value])
            .env_remove("WEAVON_COMPAT")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(6));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!(
                "--max-memory must be a whole number of MiB from 1, not '{value}'"
            )),
            "{stderr}"
        );
    }
}

#[cfg(feature = "lua")]
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0_u32, |word, (index, byte)| {
            word | u32::from(*byte) << (16 - 8 * index)
        });
        for index in 0..4 {
            text.push(if index <= chunk.len() {
                char::from(DIGITS[(word >> (18 - 6 * index) & 63) as usize])
            } else {
                '='
            });
        }
    }
    text
}

#[cfg(feature = "lua")]
fn lua_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("\\{byte}")).collect()
}

#[cfg(feature = "lua")]
#[test]
fn text_that_a_filter_writes_to_standard_output_does_not_reach_a_client() {
    use std::path::PathBuf;

    use weavon_server::worker::Isolation;
    use weavon_server::{CompatMode, ServerConfig, bind_server};

    let mut config = ServerConfig::default().with_compat(CompatMode::Native);
    config.port = 0;
    config.bind_addr = "127.0.0.1".into();
    config.allow_inline_lua_filters = true;
    config.isolation = Isolation::Children(PathBuf::from(env!("CARGO_BIN_EXE_weavon")));
    let server = bind_server(&config).expect("the server starts");
    let address = server.local_addr().to_string();

    let mut reply = Vec::new();
    for value in [1_u64, 0, 0, 200, 0] {
        reply.extend_from_slice(&value.to_le_bytes());
    }
    reply.extend_from_slice(&7_u64.to_le_bytes());
    reply.extend_from_slice(b"spoofed");
    let mut frame = (reply.len() as u64).to_le_bytes().to_vec();
    frame.extend_from_slice(&reply);
    let filter = format!(
        "function Pandoc(doc)\n  print('printed')\n  io.stdout:write('{}')\n  io.stderr:write('{}')\n  return doc\nend\n",
        lua_bytes(&frame),
        lua_bytes(&frame),
    );
    let header = format!("X-Weavon-Lua-Filter: {}\r\n", base64(filter.as_bytes()));

    for round in 0..3 {
        let (status, body) = post_with_header(
            &address,
            "/v1/convert?from=markdown&to=html",
            "text/markdown",
            &header,
            format!("# Filtered {round}").as_bytes(),
        );
        assert_eq!(
            (status, body.as_str()),
            (
                200,
                format!("<h1 id=\"filtered-{round}\">Filtered {round}</h1>\n").as_str()
            )
        );
        let (status, body) = post(
            &address,
            "/v1/convert?from=markdown&to=html",
            "text/markdown",
            format!("# Plain {round}").as_bytes(),
        );
        assert_eq!(
            (status, body.as_str()),
            (
                200,
                format!("<h1 id=\"plain-{round}\">Plain {round}</h1>\n").as_str()
            )
        );
    }
}

#[cfg(unix)]
fn workers(server: &Server) -> Vec<u32> {
    process::children(server.0.id())
}

#[cfg(unix)]
fn replaced_workers(server: &Server, before: &[u32]) -> Vec<u32> {
    let started = std::time::Instant::now();
    let mut after = workers(server);
    while (after.len() != 4 || after == before) && started.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        after = workers(server);
    }
    assert_eq!(after.len(), 4, "{after:?}");
    assert_ne!(after, before, "no worker was replaced");
    after
}

#[cfg(unix)]
struct Stopped(Vec<nix::unistd::Pid>);

#[cfg(unix)]
impl Stopped {
    fn new(pids: &[u32]) -> Self {
        let stopped = Self(
            pids.iter()
                .map(|pid| nix::unistd::Pid::from_raw(i32::try_from(*pid).unwrap()))
                .collect(),
        );
        for pid in &stopped.0 {
            nix::sys::signal::kill(*pid, nix::sys::signal::Signal::SIGSTOP).unwrap();
        }
        // `kill` returns before the threads stop. Until then, on Linux, the
        // thread that reads the jobs of a worker can still reply.
        for pid in pids {
            wait_for_stop(*pid);
        }
        stopped
    }
}

#[cfg(unix)]
fn wait_for_stop(pid: u32) {
    let started = std::time::Instant::now();
    while started.elapsed().as_secs() < 10 {
        if process::stopped(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the process {pid} did not stop");
}

#[cfg(unix)]
impl Drop for Stopped {
    fn drop(&mut self) {
        for pid in &self.0 {
            let _ = nix::sys::signal::kill(*pid, nix::sys::signal::Signal::SIGCONT);
        }
    }
}

#[cfg(unix)]
#[test]
fn a_worker_is_replaced_after_a_timeout() {
    let (server, address) = start(&["--timeout", "1"]);
    let before = replaced_workers(&server, &[]);
    let _stopped = Stopped::new(&before);
    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=html",
        "text/markdown",
        b"*a*",
    );
    assert_eq!(status, 504, "{body}");
    replaced_workers(&server, &before);
}

#[cfg(unix)]
#[test]
fn a_worker_is_replaced_after_a_memory_stop_and_after_a_large_conversion() {
    let (server, address) = start(&["--max-memory", "32"]);
    let before = replaced_workers(&server, &[]);
    let (status, body) = post(
        &address,
        "/",
        "application/json",
        &pandoc_json(&big_markdown(), "native"),
    );
    assert_eq!(status, 413, "{body}");
    replaced_workers(&server, &before);

    let (server, address) = start(&["--timeout", "120"]);
    let before = replaced_workers(&server, &[]);
    let text = "Some *emphasis*, a [link](https://example.com) and `code` in a paragraph.\n\n"
        .repeat(60_000);
    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=html",
        "text/markdown",
        text.as_bytes(),
    );
    assert_eq!(status, 200, "{}", &body[..body.len().min(200)]);
    for pid in replaced_workers(&server, &before) {
        let mib = process::resident_mib(pid);
        assert!(mib < 64, "the worker {pid} uses {mib} MiB");
    }
}

#[test]
fn a_request_larger_than_the_memory_limit_gets_413() {
    let (mut server, address) = start(&["--max-memory", "4"]);
    let (status, body) = post(
        &address,
        "/",
        "application/json",
        &pandoc_json(&"a".repeat(9 << 20), "html"),
    );
    assert_eq!(status, 413, "{body}");
    assert_eq!(body, "The conversion needs more than 4 MiB of memory.");
    let mut log = String::new();
    server.1.read_line(&mut log).unwrap();
    assert_eq!(
        log,
        "weavon server: The conversion needs more than 4 MiB of memory. Raise the limit with --max-memory.\n"
    );
    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=html",
        "text/markdown",
        &vec![b'a'; 10 << 20],
    );
    assert_eq!(status, 413, "{body}");
}

#[cfg(unix)]
#[test]
fn a_request_larger_than_the_memory_limit_keeps_each_worker() {
    let (server, address) = start(&["--max-memory", "4"]);
    let before = replaced_workers(&server, &[]);
    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=html",
        "text/markdown",
        &vec![b'a'; 10 << 20],
    );
    assert_eq!(status, 413, "{body}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(workers(&server), before);
}

/// Waits until the parent of the process `pid` can read its end.
#[cfg(unix)]
fn wait_for_end(pid: u32) {
    let started = std::time::Instant::now();
    while started.elapsed().as_secs() < 10 {
        if process::reapable(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the process {pid} did not end");
}

#[cfg(unix)]
#[test]
fn a_conversion_after_each_idle_worker_died_gets_a_new_worker() {
    let (server, address) = start(&[]);
    let before = replaced_workers(&server, &[]);
    for pid in &before {
        let pid = nix::unistd::Pid::from_raw(i32::try_from(*pid).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL).unwrap();
    }
    for pid in &before {
        wait_for_end(*pid);
    }
    let (status, body) = post(
        &address,
        "/v1/convert?from=markdown&to=html",
        "text/markdown",
        b"*a*",
    );
    assert_eq!((status, body.as_str()), (200, "<p><em>a</em></p>\n"));
}

#[cfg(unix)]
fn get(address: &str, target: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("the server accepts");
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("no status in {head:?}"));
    (status, body.to_owned())
}

#[cfg(unix)]
#[test]
fn a_server_whose_program_moved_reports_its_workers() {
    let dir = std::env::temp_dir().join(format!("weavon-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("weavon");
    std::fs::copy(env!("CARGO_BIN_EXE_weavon"), &program).unwrap();
    let (mut server, address) = start_program(&program, &[]);
    let before = replaced_workers(&server, &[]);
    assert_eq!(get(&address, "/healthz").0, 200);

    let moved = dir.join("weavon-moved");
    std::fs::rename(&program, &moved).unwrap();
    for pid in &before {
        let pid = nix::unistd::Pid::from_raw(i32::try_from(*pid).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL).unwrap();
    }
    for pid in &before {
        wait_for_end(*pid);
    }
    let (status, body) = get(&address, "/healthz");
    if cfg!(target_os = "linux") {
        assert_eq!(status, 200, "{body}");
        let (status, body) = post(
            &address,
            "/v1/convert?from=markdown&to=html",
            "text/markdown",
            b"*a*",
        );
        assert_eq!((status, body.as_str()), (200, "<p><em>a</em></p>\n"));
    } else {
        assert_eq!(status, 503, "{body}");
        let mut log = String::new();
        server.1.read_line(&mut log).unwrap();
        assert!(
            log.starts_with("weavon: a conversion process did not start: "),
            "{log}"
        );
        std::fs::rename(&moved, &program).unwrap();
        assert_eq!(get(&address, "/healthz").0, 200);
    }
    drop(server);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_body_over_the_size_limit_gets_413_and_not_a_reset() {
    let (_server, address) = start(&[]);
    let body = vec![b'a'; 36_000_000];
    for round in 0..8 {
        let mut stream = TcpStream::connect(&address).unwrap();
        let sent = write!(
            stream,
            "POST /v1/convert?from=markdown&to=html HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/markdown\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .and_then(|()| stream.write_all(&body));
        let mut reply = Vec::new();
        let read = stream.read_to_end(&mut reply);
        let reply = String::from_utf8_lossy(&reply);
        assert!(
            sent.is_ok() && reply.starts_with("HTTP/1.1 413 "),
            "round {round}: sent {sent:?}, read {read:?}, reply {reply:?}"
        );
    }
}
