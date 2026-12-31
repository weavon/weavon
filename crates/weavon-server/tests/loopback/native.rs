use super::*;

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
    assert_eq!((reply.status, reply.body()), (200, "3.15"));
    let reply = post(&server, "/", "application/json", json!({"text":"*hi*"}));
    assert_eq!(reply.json()["output"], "<p><em>hi</em></p>");
    let reply = raw_reply(
        &server,
        "GET /convert HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(reply, NOT_FOUND);
}

#[test]
fn a_response_ends_the_request_before_the_connection_drains() {
    let server = native_server();
    let mut stream = connect(&server);
    stream
        .write_all(b"GET / HTTP/1.1\r\nBad header\r\n\r\n")
        .unwrap();
    assert_eq!(Reply::read(BufReader::new(&stream)).status, 400);
    let reply = request(&server, "GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(
        reply
            .body()
            .lines()
            .any(|line| line == "weavon_in_flight 1"),
        "{}",
        reply.body()
    );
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
    let reply = raw_post(&server, "/v1/convert?to=pdf&compat=pandoc-3.14", b"x");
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
        "/v1/convert?from=pdf&to=html&compat=pandoc-3.14",
        &pdf.body,
    );
    assert_eq!(reply.status, 400);
    assert_eq!(reply.json()["error"], "Unknown input format 'pdf'.");
    let compat = server_with_pdf_request(&pdf.body);
    assert_eq!(compat, PANDOC_PDF_INPUT);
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
        "/v1/convert?to=html&math=svg&compat=pandoc-3.14",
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
        "/v1/chunk?max_tokens=10&overlap=10",
        "/v1/chunk?overlap=512",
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
fn v1_responses_expose_the_weavon_headers_to_allowed_browsers() {
    let default_server = native_server();
    let send = |server: &ServerHandle, origin: &str| {
        let body = b"*hi*";
        let mut bytes = format!(
            "POST /v1/convert?from=markdown&to=html HTTP/1.1\r\nHost: localhost\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n",
            body.len(),
        )
        .into_bytes();
        bytes.extend_from_slice(body);
        request(server, bytes)
    };
    let blocked = send(&default_server, "https://app.test");
    assert_eq!(blocked.status, 403);
    assert_eq!(blocked.header("Access-Control-Allow-Origin"), None);
    assert_eq!(blocked.header("Access-Control-Expose-Headers"), None);

    let mut allowed_config = config(10).with_compat(CompatMode::Native);
    allowed_config.cors_allow_origins = vec!["https://app.test".into()];
    let allowed_server = bind_server(&allowed_config).unwrap();

    let allowed = send(&allowed_server, "https://app.test");
    assert_eq!(allowed.status, 200);
    assert_eq!(
        allowed.header("Access-Control-Allow-Origin"),
        Some("https://app.test")
    );
    assert_eq!(allowed.header("Vary"), Some("Origin"));
    assert_eq!(
        allowed.header("Access-Control-Expose-Headers"),
        Some("X-Weavon-Detected-Format, X-Weavon-Duration-Ms")
    );

    let other = send(&allowed_server, "https://other.test");
    assert_eq!(other.status, 403);
    assert_eq!(other.header("Access-Control-Allow-Origin"), None);
    assert_eq!(other.header("Access-Control-Expose-Headers"), None);
}

/// Sends `*hi*` to `/v1/convert` with the `Host` header `host` and the
/// `Origin` header `origin`.
fn convert_from(server: &ServerHandle, host: &str, origin: Option<&str>) -> Reply {
    let body = b"*hi*";
    let origin = origin.map_or(String::new(), |origin| format!("Origin: {origin}\r\n"));
    let mut bytes = format!(
        "POST /v1/convert?from=markdown&to=html HTTP/1.1\r\nHost: {host}\r\n{origin}Content-Length: {}\r\n\r\n",
        body.len(),
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    request(server, bytes)
}

/// Returns the number of finished conversions that `/metrics` reports.
fn conversions(server: &ServerHandle) -> u64 {
    let reply = request(server, "GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n");
    reply
        .body()
        .lines()
        .find_map(|line| line.strip_prefix("weavon_conversions_total "))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn a_loopback_native_server_refuses_a_host_that_is_not_loopback() {
    let server = native_server();
    let port = server.local_addr().port();
    let rebound = convert_from(&server, &format!("rebind.example:{port}"), None);
    assert_eq!(rebound.status, 403, "{}", rebound.body());
    assert_eq!(conversions(&server), 0);
    for host in [
        "localhost".to_owned(),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
    ] {
        assert_eq!(convert_from(&server, &host, None).status, 200, "{host}");
    }

    let mut open = config(10).with_compat(CompatMode::Native);
    open.cors_allow_origins = vec!["*".into()];
    let open = bind_server(&open).unwrap();
    assert_eq!(convert_from(&open, "rebind.example", None).status, 200);
}

#[test]
fn a_native_server_refuses_a_disallowed_origin_before_the_conversion() {
    let mut config = config(10).with_compat(CompatMode::Native);
    config.cors_allow_origins = vec!["https://app.test".into()];
    let server = bind_server(&config).unwrap();
    let refused = convert_from(&server, "localhost", Some("https://other.test"));
    assert_eq!(refused.status, 403, "{}", refused.body());
    assert_eq!(refused.header("Access-Control-Allow-Origin"), None);
    assert_eq!(conversions(&server), 0);

    let allowed = convert_from(&server, "localhost", Some("https://app.test"));
    assert_eq!(allowed.status, 200, "{}", allowed.body());
    assert_eq!(conversions(&server), 1);
}

#[test]
fn an_exact_allowlist_varies_each_native_response_by_origin() {
    let mut config = config(10).with_compat(CompatMode::Native);
    config.cors_allow_origins = vec!["https://app.test".into()];
    let server = bind_server(&config).unwrap();
    let without = convert_from(&server, "localhost", None);
    assert_eq!(without.status, 200);
    assert_eq!(without.header("Vary"), Some("Origin"));
    let refused = convert_from(&server, "localhost", Some("https://other.test"));
    assert_eq!(refused.header("Vary"), Some("Origin"));
    let preflight = request(
        &server,
        "OPTIONS /v1/convert HTTP/1.1\r\nHost: localhost\r\nOrigin: https://other.test\r\nAccess-Control-Request-Method: POST\r\n\r\n",
    );
    assert_eq!(preflight.status, 403);
    assert_eq!(preflight.header("Vary"), Some("Origin"));

    let mut open = config.clone();
    open.cors_allow_origins = vec!["*".into()];
    let open = bind_server(&open).unwrap();
    assert_eq!(convert_from(&open, "localhost", None).header("Vary"), None);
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
fn v1_chunk_takes_an_overlap_below_the_token_limit() {
    let server = native_server();
    for target in [
        "/v1/chunk?from=markdown&max_tokens=10&overlap=9",
        "/v1/chunk?from=markdown&max_tokens=10",
    ] {
        let reply = raw_post(&server, target, b"Some text.\n");
        assert_eq!(reply.status, 200, "{target}: {}", reply.body());
    }
    let reply = raw_post(&server, "/v1/chunk?max_tokens=5&overlap=100", b"text");
    assert_eq!(
        reply.json()["error"],
        "The query parameter 'overlap' must be less than 'max_tokens'."
    );
}

#[test]
fn convert_refuses_missing_glyphs() {
    let reply = raw_post(
        &native_server(),
        "/v1/convert?from=markdown&to=pdf",
        "中文测试".as_bytes(),
    );
    assert_eq!(reply.status, 400);
    assert!(reply.json()["error"].as_str().unwrap().contains("U+4E2D"));
}

#[test]
fn diff_refuses_missing_glyphs() {
    let body = json!({"old":"Hello","new":"Hello 中文测试","to":"pdf"});
    let reply = raw_post(&native_server(), "/v1/diff", body.to_string().as_bytes());
    assert_eq!(reply.status, 400);
    assert!(reply.json()["error"].as_str().unwrap().contains("U+4E2D"));
}
