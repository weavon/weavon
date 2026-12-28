use super::*;

#[test]
fn http_10_accepts_requests_without_host() {
    let server = server();
    let reply = request(&server, "GET /version HTTP/1.0\r\n\r\n");
    assert_eq!((reply.status, reply.body()), (200, "3.15"));
}

/// `I-SERVER-02`: <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> `pandoc-server` keeps an `HTTP/1.1` connection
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
    assert_eq!((reply.status, reply.body()), (200, "3.15"));
    assert_eq!(reply.header("Connection"), None);
    let reply = send(
        &mut stream,
        "GET /version HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.json()), (200, json!("3.15")));
    let reply = send(
        &mut stream,
        "GET /version HTTP/1.1\r\nHost: localhost\r\nAccept: text/plain\r\n\r\n",
        false,
    );
    assert_eq!((reply.status, reply.body()), (200, "3.15"));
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
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < Duration::from_secs(4));
    }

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
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "healthz starved for {:?}",
            started.elapsed()
        );
    }
    drop(idle);
    server.shutdown().unwrap();
}

#[test]
fn slow_header_clients_do_not_starve_healthz_or_version() {
    const SLOW: usize = 80;
    let server = bind_server(&config(10).with_compat(CompatMode::Native)).unwrap();
    let mut slow = Vec::with_capacity(SLOW);
    for _ in 0..SLOW {
        let mut stream = TcpStream::connect(server.local_addr()).expect("open slow connection");
        stream
            .write_all(b"GET /version HTTP/1.1\r\nHost: localhost\r\n")
            .expect("send partial headers");
        slow.push(stream);
    }
    let started = std::time::Instant::now();
    for path in ["/healthz", "/version"] {
        let reply = request(
            &server,
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        );
        assert_eq!(reply.status, 200, "{path}: {}", reply.body());
    }
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "probes starved for {:?}",
            started.elapsed()
        );
    }
    drop(slow);
    server.shutdown().unwrap();
}

#[test]
fn incomplete_4100_byte_headers_do_not_starve_server_healthz() {
    let server = bind_server(&config(5).with_compat(CompatMode::Native)).unwrap();
    let pad = "A".repeat(4100);
    let ver_bomb = format!("GET /version HTTP/1.1\r\nHost: localhost\r\nX-Pad: {pad}\r\n");
    let hz_bomb = format!("GET /healthz HTTP/1.1\r\nHost: localhost\r\nX-Pad: {pad}\r\n");
    let mut bombs = Vec::with_capacity(96);
    for _ in 0..80 {
        let mut stream = TcpStream::connect(server.local_addr()).expect("open ver bomb");
        stream
            .write_all(ver_bomb.as_bytes())
            .expect("send partial /version header");
        bombs.push(stream);
    }
    for _ in 0..16 {
        let mut stream = TcpStream::connect(server.local_addr()).expect("open hz bomb");
        stream
            .write_all(hz_bomb.as_bytes())
            .expect("send partial /healthz header");
        bombs.push(stream);
    }
    std::thread::sleep(Duration::from_millis(80));
    for i in 0..5 {
        let started = std::time::Instant::now();
        let reply = request(&server, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(reply.status, 200, "probe {i}: {}", reply.body());
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "probe {i} stalled for {:?}",
                started.elapsed()
            );
        }
    }
    drop(bombs);
    server.shutdown().unwrap();
}

#[test]
fn a_request_that_comes_after_the_connect_gets_its_response() {
    let server = server();
    let mut stream = connect(&server);
    std::thread::sleep(Duration::from_millis(50));
    stream
        .write_all(b"GET /version HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let reply = Reply::read(BufReader::new(stream));
    assert_eq!((reply.status, reply.body()), (200, "3.15"));
}

#[test]
fn a_silent_connection_gets_503_at_the_first_byte_time() {
    let server = bind_server(&config(1)).unwrap();
    let started = std::time::Instant::now();
    let reply = Reply::read(BufReader::new(connect(&server)));
    assert_eq!(reply.status, 503);
    assert!(started.elapsed() >= Duration::from_millis(900));
}

/// A wait of 5 ms before each accept gives 400 requests at least 2 s.
#[test]
fn a_new_connection_for_each_request_has_no_poll_wait() {
    const REQUESTS: u32 = 400;
    let server = server();
    let started = std::time::Instant::now();
    for _ in 0..REQUESTS {
        let reply = request(
            &server,
            "GET /version HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(reply.status, 200);
    }
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            started.elapsed() < Duration::from_millis(1500),
            "{REQUESTS} requests took {:?}",
            started.elapsed()
        );
    }
    server.shutdown().unwrap();
}
