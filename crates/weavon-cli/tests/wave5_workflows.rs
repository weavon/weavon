//! Tests for the extract, redact, and Git setup commands.

#![allow(
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, from_slice};

#[cfg(unix)]
mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        // The test needs a file system that stores Unix permissions.
        #[cfg(target_os = "macos")]
        let temp = PathBuf::from("/tmp");
        #[cfg(not(target_os = "macos"))]
        let temp = std::env::temp_dir();
        let root = temp.join(format!(
            "weavon-wave5-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).expect("create test directory");
        Self(root)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), bytes).expect("write test input");
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).expect("read test file")
    }

    fn command(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .current_dir(&self.0)
            .env_remove("WEAVON_OFFLINE")
            .args(args)
            .output()
            .expect("run Weavon")
    }

    fn run(&self, args: &[&str]) -> Vec<u8> {
        let output = self.command(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn git(&self, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.join("git-test-config"))
            .args(args)
            .output()
            .expect("run Git")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn extract_markdown_docx_xlsx_and_pdf() {
    let w = Work::new();
    w.put("input.md", "# Signal heading\n\nText signal with [a link](https://example.org) and [@smith].\n\n```rust\nfn demo() {}\n```\n\n| Part | Count |\n|------|-------|\n| Bolt | 4 |\n");
    w.run(&["input.md", "-o", "input.docx"]);
    w.run(&["input.md", "-o", "input.pdf", "--pdf-engine=embedded"]);
    w.put(
        "input.xlsx",
        include_bytes!("../../../conformance/fixtures/reader-baseline/xlsx-inline-cells.xlsx"),
    );
    for (format, signal) in [
        ("md", "Signal heading"),
        ("docx", "Signal heading"),
        ("xlsx", "Washer"),
        ("pdf", "Signal heading"),
    ] {
        let path = format!("input.{format}");
        let expected = if format == "md" { "markdown" } else { format };
        let markdown = w.run(&["extract", &path, "--format", "markdown"]);
        assert!(
            String::from_utf8_lossy(&markdown).contains(signal),
            "{path}"
        );
        let data: Value =
            from_slice(&w.run(&["extract", "--format=json", &path])).expect("extraction JSON");
        assert_eq!(data["format"], expected);
        assert!(
            data["markdown"]
                .as_str()
                .is_some_and(|s| s.contains(signal))
        );
        for field in [
            "headings",
            "tables",
            "links",
            "code_blocks",
            "citations",
            "media",
            "diagnostics",
        ] {
            assert!(data[field].is_array(), "{path} {field} was {}", data[field]);
        }
        assert!(data["metadata"].is_object());
        if format == "md" {
            assert_eq!(data["headings"][0]["id"], "signal-heading");
            assert_eq!(data["headings"][0]["level"], 1);
            assert_eq!(data["headings"][0]["text"], "Signal heading");
            assert_eq!(data["links"][0]["url"], "https://example.org");
            assert_eq!(data["code_blocks"][0]["language"], "rust");
            assert_eq!(data["citations"][0], "smith");
            assert_eq!(data["tables"][0]["headers"][0][0], "Part");
            assert_eq!(data["tables"][0]["rows"][0][0], "Bolt");
        }
        let chunks = w.run(&[
            "extract",
            "--format=chunks",
            "--max-tokens=64",
            "--overlap=4",
            &path,
        ]);
        let chunks = String::from_utf8(chunks).expect("UTF-8 chunks");
        assert!(!chunks.is_empty());
        for line in chunks.lines() {
            let data: Value = serde_json::from_str(line).expect("JSONL chunk");
            assert!(data["markdown"].is_string());
        }
    }
}

#[cfg(unix)]
#[test]
fn extract_calls_ocr_for_scanned_pdf() {
    use std::os::unix::fs::PermissionsExt;

    let w = Work::new();
    w.put("scan.pdf", scanned_pdf());
    let data: Value =
        from_slice(&w.run(&["extract", "scan.pdf", "--format=json"])).expect("PDF diagnostics");
    assert_eq!(
        data["diagnostics"][0]["code"],
        "W_PDF_SCANNED_PAGE_NEEDS_OCR"
    );
    w.put(
        "mock ocr",
        tool_path::sh_script(
            r#"test "$1" = 'one argument' || exit 1
test "$WEAVON_OCR_PAGE" = 1 || exit 1
test "$WEAVON_OCR_WIDTH_PT" = 612 || exit 1
test "$WEAVON_OCR_HEIGHT_PT" = 792 || exit 1
test "$WEAVON_OCR_IMAGE_COUNT" = 1 || exit 1
IFS= read -r header
test "$header" = '%PDF-1.4' || exit 1
printf 'Recognized text from the scan.\n'
"#,
        ),
    );
    fs::set_permissions(w.0.join("mock ocr"), fs::Permissions::from_mode(0o755))
        .expect("make OCR script executable");
    for (cmd, detail) in [
        ("./missing-ocr", "OCR failed on page 1"),
        ("sh -c 'exit 7'", "exit code 7"),
    ] {
        let failed = w.command(&["extract", "scan.pdf", "--ocr", cmd]);
        assert!(String::from_utf8_lossy(&failed.stderr).contains(detail));
    }
    let result = w.run(&[
        "extract",
        "scan.pdf",
        "--ocr",
        "'./mock ocr' 'one argument'",
        "--format=json",
    ]);
    let data: Value = from_slice(&result).expect("OCR result");
    assert_eq!(data["diagnostics"], serde_json::json!([]));
    assert!(
        data["markdown"]
            .as_str()
            .is_some_and(|s| s.contains("Recognized text from the scan."))
    );
}

#[cfg(unix)]
fn scanned_pdf() -> Vec<u8> {
    use std::io::Write as _;

    let bodies: &[&[u8]] = &[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
        b"<< /Length 31 >>\nstream\nq 612 0 0 792 0 0 cm /Im1 Do Q\nendstream",
        b"<< /Length 1 /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>\nstream\n\x80\nendstream",
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in bodies.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj", index + 1).expect("write PDF object number");
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let start = pdf.len();
    pdf.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").expect("write PDF object offset");
    }
    writeln!(
        pdf,
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .expect("write PDF trailer");
    pdf
}

#[test]
fn redact_markdown_docx_pdf_and_dry_run() {
    let w = Work::new();
    let source = "---\nauthor: Person Name\ntitle: Private title\nprivate-id: abcdef\n---\n\nEmail private@example.com and call (415) 555-2671.\n\n![Staff image](image.jpg)\n";
    w.put("source.md", source);
    let image = include_bytes!("../../weavon-pdf/tests/fixtures/rgb.jpg");
    let jpeg = [&image[..2], b"\xff\xe1\x00\x0fExif\0\0private", &image[2..]].concat();
    w.put("image.jpg", jpeg);
    w.run(&["source.md", "-o", "source.docx"]);
    let result: Value = from_slice(&w.run(&[
        "redact",
        "source.md",
        "-o",
        "unused.md",
        "--dry-run",
        "--report=json",
    ]))
    .expect("dry-run report");
    assert!(!w.0.join("unused.md").exists());
    assert_eq!(result["counts"]["email"], 1);
    assert_eq!(result["counts"]["phone"], 1);
    assert_eq!(result["exif_images"], 1);
    assert_eq!(
        result["metadata_keys"],
        serde_json::json!(["author", "[custom]", "title"])
    );
    let output = w.run(&["redact", "source.md", "--typed-placeholders"]);
    let text = String::from_utf8(output).expect("UTF-8 Markdown");
    assert!(text.contains("REDACTED:EMAIL") && text.contains("REDACTED:PHONE"));
    assert!(!text.contains("private@example.com") && !text.contains("415"));
    let data: Value = from_slice(&w.run(&[
        "redact",
        "source.docx",
        "-o",
        "redacted.docx",
        "--report=json",
    ]))
    .expect("DOCX report");
    assert_eq!(data["counts"]["email"], 1);
    assert_eq!(data["exif_images"], 1);
    let recovered: Value =
        from_slice(&w.run(&["extract", "redacted.docx", "--format=json"])).expect("redacted DOCX");
    assert!(
        recovered["markdown"]
            .as_str()
            .is_some_and(|s| s.contains("REDACTED") && !s.contains("private@example.com"))
    );
    assert!(recovered["metadata"]["author"].is_null());
    assert_eq!(recovered["media"][0]["bytes"], image.len() - 78 - 58);
    w.run(&["redact", "source.md", "-o", "redacted.pdf"]);
    assert!(w.bytes("redacted.pdf").starts_with(b"%PDF-"));
    assert!(
        !String::from_utf8_lossy(&w.run(&["extract", "redacted.pdf"]))
            .contains("private@example.com")
    );
}

#[test]
fn git_setup_is_idempotent_and_preserves_existing_hook() {
    let w = Work::new();
    assert!(w.git(&["init", "--quiet"]).status.success());
    w.put(".gitattributes", "*.png binary\n*.xlsx diff=weavon\n");
    let hook = ".git/hooks/pre-commit";
    let body = "printf 'Original hook ran\\n'\nexit 0\n";
    #[cfg(unix)]
    let original = tool_path::sh_script(body);
    #[cfg(not(unix))]
    let original = body.to_owned();
    w.put(hook, &original);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(w.0.join(hook), fs::Permissions::from_mode(0o700))
            .expect("set the original hook mode");
    }
    let planned = w.run(&["git-setup", "--pre-commit", "--dry-run", "--dir", "."]);
    let planned = String::from_utf8_lossy(&planned);
    assert!(planned.contains("*.pdf diff=weavon") && !planned.contains("*.xlsx diff=weavon"));
    assert!(planned.contains("git config --local"));
    assert_eq!(w.bytes(hook), original.as_bytes());
    w.run(&["git-setup", "--pre-commit", "--dir", "."]);
    let attributes = w.bytes(".gitattributes");
    let hooks = w.bytes(hook);
    let config = w.bytes(".git/config");
    let attributes_text = String::from_utf8_lossy(&attributes);
    assert!(attributes_text.ends_with("*.png binary\n*.xlsx diff=weavon\n"));
    for ext in ["docx", "pptx", "xlsx", "pdf", "odt", "epub"] {
        assert_eq!(
            attributes_text
                .matches(&format!("*.{ext} diff=weavon"))
                .count(),
            1
        );
    }
    let textconv = String::from_utf8(
        w.git(&["config", "--local", "--get", "diff.weavon.textconv"])
            .stdout,
    )
    .expect("utf-8 textconv");
    assert!(
        textconv.ends_with(" extract --format markdown --\n")
            && (textconv.starts_with("weavon ") || textconv.contains(WEAVON)),
        "unexpected textconv: {textconv:?}"
    );
    assert_eq!(
        w.git(&["config", "--local", "--get", "diff.weavon.cachetextconv"])
            .stdout,
        b"true\n"
    );
    assert!(String::from_utf8_lossy(&hooks).contains("weavon fmt --check"));
    assert_eq!(
        w.bytes(".git/hooks/pre-commit.weavon-original"),
        original.as_bytes()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(w.0.join(hook))
                .expect("hook file")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let binary = std::path::Path::new(WEAVON);
        let mut paths = vec![
            binary
                .parent()
                .expect("Weavon binary directory")
                .to_path_buf(),
        ];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let path = std::env::join_paths(paths).expect("PATH with Weavon");
        let run_hook = || {
            Command::new(w.0.join(hook))
                .env("PATH", &path)
                .current_dir(&w.0)
                .output()
                .expect("run the hook")
        };
        w.put("staged file.md", "## Heading\n\nStable text.\n");
        assert!(w.git(&["add", "staged file.md"]).status.success());
        w.put("staged file.md", "##     Unformatted in worktree\n");
        let result = run_hook();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"Original hook ran\n");
        assert!(w.git(&["add", "staged file.md"]).status.success());
        w.put("staged file.md", "## Heading\n\nStable text.\n");
        let result = run_hook();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("staged file.md"));
    }
    w.run(&["git-setup", "--pre-commit", "--dir", "."]);
    assert_eq!(w.bytes(".gitattributes"), attributes);
    assert_eq!(w.bytes(hook), hooks);
    assert_eq!(w.bytes(".git/config"), config);

    w.put("text.md", "# Text conversion\n");
    w.run(&["text.md", "-o", "-o.docx"]);
    assert!(
        String::from_utf8_lossy(&w.run(&["extract", "--format", "markdown", "--", "-o.docx"]))
            .contains("Text conversion")
    );
}

#[test]
fn compat_treats_wave5_command_names_as_input_files() {
    let w = Work::new();
    for name in ["extract", "redact", "git-setup"] {
        w.put(name, "Input document marker.\n");
        let output = w.run(&["--compat=pandoc-3.14", name]);
        assert!(String::from_utf8_lossy(&output).contains("Input document marker."));
    }
    assert!(!w.0.join(".gitattributes").exists());
}

#[test]
fn extract_requires_network_permission() {
    let w = Work::new();
    let output = w.command(&["extract", "http://127.0.0.1:1"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--allow-network"));
}

#[test]
fn extract_reads_a_url_with_permission() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let socket = TcpListener::bind("127.0.0.1:0").expect("local test server");
    socket.set_nonblocking(true).expect("nonblocking listener");
    let url = format!(
        "http://{}/articles/current",
        socket.local_addr().expect("server address")
    );
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut conn = loop {
            match socket.accept() {
                Ok((conn, _)) => break conn,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error),
            }
        };
        // On Windows, the accepted socket keeps the non-blocking mode of the listener.
        conn.set_nonblocking(false)?;
        conn.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = BufReader::new(&mut conn);
        let mut line = String::new();
        while reader.read_line(&mut line)? != 0 && line != "\r\n" {
            line.clear();
        }
        let html = r#"<html><head><title>Page title</title></head><body><main><h1>Web extraction</h1><p>Read the <a href="next">next chapter</a> for another example of this document.</p></main></body></html>"#;
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        )
    });
    let w = Work::new();
    let output = w.command(&[
        "extract",
        &url,
        "--allow-network",
        "--main-content",
        "--format=json",
        "--timeout=5",
    ]);
    server
        .join()
        .expect("local server thread")
        .expect("serve HTML");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let data: Value = from_slice(&output.stdout).expect("URL extraction JSON");
    assert_eq!(data["format"], "html");
    assert!(
        data["markdown"]
            .as_str()
            .is_some_and(|s| s.contains("next chapter"))
    );
    let next = url.replace("/current", "/next");
    assert_eq!(data["links"][0]["url"], next);
}

#[test]
fn git_setup_global_uses_the_configured_attributes_file() {
    let w = Work::new();
    let attributes = w.0.join("global attrs");
    let attr = attributes.to_str().expect("UTF-8 path");
    assert!(
        w.git(&["config", "--global", "core.attributesFile", attr])
            .status
            .success()
    );
    let run_setup = |dry| {
        let mut command = Command::new(WEAVON);
        command
            .current_dir(&w.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", w.0.join("git-test-config"))
            .args(["git-setup", "--global"]);
        if dry {
            command.arg("--dry-run");
        }
        let output = command.output().expect("run global setup");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let config = w.bytes("git-test-config");
    let planned = run_setup(true);
    assert!(String::from_utf8_lossy(&planned).contains(attr));
    assert!(!attributes.exists());
    assert_eq!(w.bytes("git-test-config"), config);
    run_setup(false);
    let installed = w.bytes("global attrs");
    let config = w.bytes("git-test-config");
    assert!(String::from_utf8_lossy(&installed).contains("*.docx diff=weavon"));
    let config_text = String::from_utf8_lossy(&config);
    assert!(
        config_text.contains("extract --format markdown --")
            && (config_text.contains("weavon extract --format markdown")
                || config_text.contains(WEAVON)),
        "unexpected git config: {config_text}"
    );
    run_setup(false);
    assert_eq!(w.bytes("global attrs"), installed);
    assert_eq!(w.bytes("git-test-config"), config);
}

#[test]
fn redact_updates_anchors_and_preserves_narrow_profile_metadata() {
    let w = Work::new();
    w.put(
        "staff.md",
        "[First](#contact-aliceexample.com) [Second](#contact-bobexample.com) \
         [Third](#ssn-123-45-6789-and-card-4111-1111-1111-1111) \
         [Span](#carolexample.com) [Other](#person-aliceexample.com)\n\n\
         # Contact alice@example.com\n\n# Contact bob@example.com {#contact-bobexample.com}\n\n\
         # SSN 123-45-6789 and Card 4111 1111 1111 1111\n\n\
         # Kept {#contact-redacted}\n\n\
         [carol@example.com]{#carolexample.com .ghp_abcdefghijklmnopqrstuvwxyz0123456789 author=\"dan@example.com\" data-key=\"sk_live_abcdefgh12345678\"}\n\n\
         [Other anchor]{#person-aliceexample.com}\n\n\
         <a href=\"#contact-aliceexample.com\">Raw link</a>\n",
    );
    let result = String::from_utf8(w.run(&["redact", "staff.md", "-t", "html"])).expect("HTML");
    for id in [
        "contact-redacted-1",
        "contact-redacted-2",
        "ssn-redacted-and-card-redacted",
        "redacted",
        "redacted-1",
    ] {
        assert!(result.contains(&format!("id=\"{id}\"")), "{result}");
        assert!(result.contains(&format!("href=\"#{id}\"")), "{result}");
    }
    assert!(
        result.contains(r##"<a href="#contact-redacted-1">Raw link</a>"##),
        "{result}"
    );
    for hidden in ["example.com", "123-45-6789", "4111", "ghp_", "sk_live_"] {
        assert!(!result.contains(hidden), "{result}");
    }

    w.put("metadata.md", "---\ntitle: Quarterly report\ndate: 2026-12-04\nauthor: alice@example.com\ncredential: sk_live_abcdefgh12345678\n---\n\nReport.\n");
    for (profile, hidden, visible) in [
        ("pii", "alice@example.com", "sk_live_abcdefgh12345678"),
        ("secrets", "sk_live_abcdefgh12345678", "alice@example.com"),
    ] {
        let data: Value =
            from_slice(&w.run(&["redact", "metadata.md", "--profile", profile, "-t", "json"]))
                .expect("redacted AST");
        let meta = data["meta"].to_string();
        for value in [
            "title",
            "Quarterly",
            "date",
            "2026-12-04",
            "author",
            "credential",
            "REDACTED",
            visible,
        ] {
            assert!(meta.contains(value), "{meta}");
        }
        assert!(!meta.contains(hidden), "{meta}");
        w.run(&[
            "redact",
            "metadata.md",
            "--profile",
            profile,
            "-o",
            "roundtrip.md",
        ]);
        let roundtrip: Value =
            from_slice(&w.run(&["roundtrip.md", "-t", "json"])).expect("Markdown AST");
        assert!(roundtrip["meta"].get("title").is_some());
        assert!(roundtrip["meta"].get("date").is_some());
        assert!(roundtrip["meta"].get("author").is_some());
        let markdown = String::from_utf8(w.bytes("roundtrip.md")).expect("Markdown");
        assert!(
            markdown.contains("Report.")
                && markdown.contains(visible)
                && !markdown.contains(hidden)
        );
        let cleared: Value = from_slice(&w.run(&[
            "redact",
            "metadata.md",
            "--profile",
            profile,
            "--scrub-metadata",
            "-t",
            "json",
        ]))
        .expect("redacted AST");
        assert_eq!(cleared["meta"], serde_json::json!({}));
    }
}

#[test]
fn redact_strips_embedded_image_metadata_and_omits_malformed_images() {
    use weavon_archive::media::decode_data_uri;

    let w = Work::new();
    let (mime, png) = decode_data_uri("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNoAAAAggCBd81ytgAAAABJRU5ErkJggg==", 256).expect("PNG fixture");
    assert_eq!(mime, "image/png");
    let gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3b";
    let jpeg = include_bytes!("../../weavon-pdf/tests/fixtures/rgb.jpg");
    let private_png = b"\0\0\0\x0btEXtKey\0private\x3b\xe1\x41\x9d";
    let private_gif = b"\x21\xfe\x07private\0";
    let private_jpeg = b"\xff\xed\x00\x09private";
    w.put("image.png", [&png[..33], private_png, &png[33..]].concat());
    w.put("image.gif", [&gif[..19], private_gif, &gif[19..]].concat());
    w.put(
        "image.jpg",
        [&jpeg[..2], private_jpeg, &jpeg[2..], b"private tail"].concat(),
    );
    w.put("broken.jpg", b"\xff\xd8unscrubbed");
    w.put(
        "images.md",
        "![PNG](image.png)\n\n![GIF](image.gif)\n\n![JPEG](image.jpg)\n",
    );
    w.run(&["images.md", "-t", "docx", "-o", "images.docx"]);
    for source in ["images.md", "images.docx"] {
        let result = w.command(&["redact", source, "--report=json"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let report: Value = from_slice(&result.stderr).expect("redaction report");
        assert_eq!(report["exif_images"], 1);
        assert_eq!(report["other_scrubbed_images"], 2);
        let output = String::from_utf8_lossy(&result.stdout);
        let images = output
            .split('(')
            .filter_map(|part| {
                let (uri, _) = part.split_once(')')?;
                decode_data_uri(uri, 4096)
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            images.get("image/png").map(Vec::as_slice),
            Some(png.as_slice())
        );
        assert_eq!(
            images.get("image/gif").map(Vec::as_slice),
            Some(gif.as_slice())
        );
        let clean_jpeg = &images["image/jpeg"];
        assert!(clean_jpeg.ends_with(b"\xff\xd9"));
        assert!(!clean_jpeg.windows(7).any(|window| window == b"private"));
    }
    w.put("broken.md", "![Malformed image](broken.jpg)\n");
    let result = w.command(&["redact", "broken.md"]);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Omitted 1 malformed images"));
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(output.contains("Malformed image"));
    assert!(!output.contains("data:") && !output.contains("broken.jpg"));
}

#[cfg(unix)]
#[test]
fn redact_loads_only_regular_images_inside_the_input_directory() {
    use std::os::unix::fs::symlink;

    let w = Work::new();
    fs::create_dir(w.0.join("docs")).expect("input directory");
    fs::create_dir(w.0.join("docs/directory.jpg")).expect("directory with image suffix");
    let image = include_bytes!("../../weavon-pdf/tests/fixtures/rgb.jpg");
    w.put("outside.jpg", image);
    w.put("docs/inside image.jpg", image);
    symlink("../outside.jpg", w.0.join("docs/link.jpg")).expect("make escape symlink");
    symlink("inside image.jpg", w.0.join("docs/inside-link.jpg")).expect("make contained symlink");
    let absolute = w.0.join("outside.jpg");
    let source = format!(
        "![Safe](inside%20image.jpg)\n\n![Safe link](inside-link.jpg)\n\n![Absolute]({})\n\n\
         ![Parent](../outside.jpg)\n\n![Encoded](%2e%2e/outside.jpg)\n\n\
         ![External link](link.jpg)\n\n![Directory](directory.jpg)\n",
        absolute.display()
    );
    w.put("docs/source.md", &source);
    w.put(
        "docs/source.html",
        format!("<p><img alt='Safe' src='inside%20image.jpg'><img alt='Outside' src='{}'><img alt='External link' src='link.jpg'></p>", absolute.display()),
    );
    for (path, count) in [("docs/source.md", 2), ("docs/source.html", 1)] {
        let result = w.run(&["redact", path, "-t", "html"]);
        let output = String::from_utf8_lossy(&result);
        assert_eq!(
            output.matches("data:image/jpeg;base64,").count(),
            count,
            "{output}"
        );
        assert!(!output.contains("outside.jpg") && !output.contains("src=\"link.jpg\""));
    }
}

#[cfg(unix)]
#[test]
fn git_setup_preserves_symlinked_hooks_and_diff_overrides() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let outside = Work::new();
    let w = Work::new();
    assert!(w.git(&["init", "--quiet"]).status.success());
    w.put(
        ".gitattributes",
        "/private/*.epub -diff\n\"*.docx\" diff=custom\n*.pdf -diff\n*.xlsx !diff\n*.pptx diff\n",
    );
    let original = tool_path::sh_script("printf 'Shared hook ran\\n'\n");
    outside.put("hook", &original);
    let external = outside.0.join("hook");
    fs::set_permissions(&external, fs::Permissions::from_mode(0o700))
        .expect("set shared hook mode");
    assert!(
        w.git(&["config", "core.hooksPath", ".custom-hooks"])
            .status
            .success()
    );
    fs::create_dir(w.0.join(".custom-hooks")).expect("make hooks directory");
    let hook = w.0.join(".custom-hooks/pre-commit");
    symlink(&external, &hook).expect("link to shared hook");
    w.run(&["git-setup", "--pre-commit"]);
    let installed = fs::symlink_metadata(&hook).expect("installed wrapper");
    assert!(installed.is_file());
    assert_eq!(installed.permissions().mode() & 0o777, 0o700);
    assert_eq!(
        fs::read_link(hook.with_extension("weavon-original")).expect("preserved symlink"),
        external
    );
    assert_eq!(outside.bytes("hook"), original.as_bytes());
    assert_eq!(
        fs::metadata(&external)
            .expect("shared hook")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    w.run(&["git-setup", "--pre-commit"]);

    assert_eq!(w.git(&["check-attr", "diff", "--", "x.docx", "x.pdf", "x.xlsx", "x.pptx", "private/x.epub", "x.epub"]).stdout,
        b"x.docx: diff: custom\nx.pdf: diff: unset\nx.xlsx: diff: unspecified\nx.pptx: diff: set\nprivate/x.epub: diff: unset\nx.epub: diff: weavon\n");
    let git_bin = std::env::var_os("PATH")
        .and_then(|existing| {
            std::env::split_paths(&existing)
                .map(|dir| dir.join("git"))
                .find(|candidate| candidate.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("git"));
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let path_without_weavon = std::env::join_paths(
        std::env::split_paths(&existing)
            .filter(|dir| !dir.join("weavon").exists() && !dir.join("weavon.exe").exists()),
    )
    .expect("filtered PATH");
    let commit = Command::new(&git_bin)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "Verify hook",
        ])
        .env("PATH", &path_without_weavon)
        .current_dir(&w.0)
        .output()
        .expect("commit with no Weavon on PATH");
    assert!(
        commit.status.success(),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );
    let stderr = String::from_utf8_lossy(&commit.stderr);
    assert!(
        stderr.contains("weavon not found on PATH") && stderr.contains("Shared hook ran"),
        "{stderr}"
    );
}

#[test]
fn redact_private_key_continuations_across_markdown_paragraphs() {
    let w = Work::new();
    for ending in ["\n-----END PGP PRIVATE KEY BLOCK-----", ""] {
        w.put(
            "private.md",
            format!(
                "Public text.\n\n-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: test\n\n\
                 YWJjZGFzZGFzZGFzZGFzZGZzZGZhc2Zhc2Zhc2Y=\n=abcd{ending}\n\nAfter the key.\n"
            ),
        );
        let result = w.run(&[
            "redact",
            "private.md",
            "--profile",
            "secrets",
            "--typed-placeholders",
        ]);
        let text = String::from_utf8_lossy(&result);
        assert!(
            text.contains("Public text.") && text.contains("After the key."),
            "{text}"
        );
        assert_eq!(text.matches("REDACTED:SECRET").count(), 1, "{text}");
        assert!(
            !text.contains("PRIVATE KEY") && !text.contains("YWJj") && !text.contains("abcd"),
            "{text}"
        );
    }
}

#[test]
fn redact_detects_sensitive_text_at_unicode_boundaries() {
    let w = Work::new();
    let addresses = "main :: IO (); use a::b; Abc::Def; std::fmt; Release 1.2.3.4; v1.2.3.4";
    w.put(
        "detectors.md",
        format!(
            "SSN:\u{a0}123-45-6789\n\nCard\u{a0}4111 1111 1111 1111\n\n\
             “AKIAABCDEFGHIJKLMNOP”\n\nTel：+44 20 7946 0958\n\nIP—192.168.1.10\n\n\
             IBAN\u{a0}DE89370400440532013000\n\n\
             eyJxxxxxxxx.eyJyyyyyyyy.zzzzzzzz\n\npassword=“two words”\n\n\
             The bearer of bad news.\n\n{addresses}\n"
        ),
    );
    let result = w.run(&["redact", "detectors.md", "--typed-placeholders"]);
    let text = String::from_utf8_lossy(&result);
    for kind in ["SSN", "CARD", "SECRET", "PHONE", "IP", "IBAN"] {
        assert!(text.contains(&format!("REDACTED:{kind}")), "{text}");
    }
    for hidden in [
        "123-45-6789",
        "4111",
        "AKIA",
        "7946",
        "192.168.1.10",
        "DE89",
        "eyJ",
        "two words",
    ] {
        assert!(!text.contains(hidden), "{text}");
    }
    assert!(
        text.contains("The bearer of bad news.") && text.contains(addresses),
        "{text}"
    );
}
