//! End-to-end integration tests for Feature 9:
//! 1. Content-addressed persistent incremental build cache (`.weavon-cache/`) in `weavon build`
//! 2. Bidirectional editor <-> preview scroll sync in `weavon preview` via `SourceMap`

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests abort cleanly on unexpected I/O or assertion failures"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

static WORK_SEQ: AtomicU64 = AtomicU64::new(0);

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let seq = WORK_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("weavon-f9-{name}-{}-{seq}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old work dir");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("create work dir");
        Self(dir)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        self.write_bytes(rel, text.as_bytes())
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&path, bytes).expect("write file");
        path
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.0.join(rel)).expect("read output")
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn run(&self, args: &[&str]) -> Run {
        let output = Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join(".home"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("run weavon");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn count_wvc_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "wvc"))
        .count()
}

#[test]
fn batch_build_caches_ast_diagrams_and_crossrefs_and_invalidates_cleanly() {
    let work = Work::new("batch-cache");
    work.write("docs/snippet.md", "Snippet alpha.\n");
    work.write(
        "docs/page.md",
        "# Guide {#sec:guide}\n\n\
         !include snippet.md\n\n\
         See @sec:guide and @fig:flow.\n\n\
         ``` {.mermaid #fig:flow}\n\
         flowchart LR\n\
           A[Start] --> B[Done]\n\
         ```\n",
    );
    work.write("style.css", "body { color: navy; }\n");
    work.write(
        "tpl.html",
        "<!DOCTYPE html><html><head><title>$title$</title>$for(css)$<link rel=\"stylesheet\" href=\"$css$\">$endfor$</head><body><!--TPL1-->$body$</body></html>\n",
    );

    let base_args = [
        "build",
        "docs/page.md",
        "-f",
        "markdown+x_include+x_diagrams+x_crossref",
        "-t",
        "html5",
        "-s",
        "--css",
        "style.css",
        "--template",
        "tpl.html",
        "--output-dir",
        "dist",
        "--verbose",
        "--diagnostics=json",
    ];

    // 1. Cold build populates `.weavon-cache/` (ast + diagrams + crossref).
    let cold = work.run(&base_args);
    assert_eq!(cold.code, 0, "cold stderr: {}", cold.stderr);
    assert!(cold.stderr.contains("Cache: 0 hits / "), "{}", cold.stderr);
    let cold_json: Value = serde_json::from_str(cold.stdout.trim()).expect("cold JSON summary");
    assert_eq!(cold_json["cache_enabled"], true);
    assert_eq!(cold_json["cache"]["hits"], 0);
    assert!(cold_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    assert!(cold_json["cache"]["diagrams"]["misses"].as_u64().unwrap() >= 1);
    assert!(cold_json["cache"]["crossref"]["misses"].as_u64().unwrap() >= 1);

    assert!(count_wvc_files(&work.path(".weavon-cache/ast")) >= 1);
    assert!(count_wvc_files(&work.path(".weavon-cache/diagrams")) >= 1);
    assert!(count_wvc_files(&work.path(".weavon-cache/crossref")) >= 1);
    let cold_html = work.read("dist/page.html");
    let cold_html_str = String::from_utf8_lossy(&cold_html);
    assert!(cold_html_str.contains("Snippet alpha."));
    assert!(cold_html_str.contains("<!--TPL1-->"));
    assert!(cold_html_str.contains("<svg "));

    // 2. Warm second build hits persistent cache with byte-identical output.
    let warm = work.run(&base_args);
    assert_eq!(warm.code, 0, "warm stderr: {}", warm.stderr);
    let warm_json: Value = serde_json::from_str(warm.stdout.trim()).expect("warm JSON summary");
    assert!(
        warm_json["cache"]["ast"]["hits"].as_u64().unwrap() >= 1,
        "{warm_json}"
    );
    assert!(
        warm_json["cache"]["diagrams"]["hits"].as_u64().unwrap() >= 1,
        "{warm_json}"
    );
    assert!(
        warm_json["cache"]["crossref"]["hits"].as_u64().unwrap() >= 1,
        "{warm_json}"
    );
    assert_eq!(warm_json["cache"]["misses"], 0, "{warm_json}");
    assert_eq!(work.read("dist/page.html"), cold_html);

    // 3. Mutating `x_include` file invalidates cleanly and rebuilds accurately.
    work.write("docs/snippet.md", "Snippet beta updated!\n");
    let inc_run = work.run(&base_args);
    assert_eq!(inc_run.code, 0, "{}", inc_run.stderr);
    let inc_json: Value = serde_json::from_str(inc_run.stdout.trim()).unwrap();
    assert!(inc_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    let after_inc = String::from_utf8(work.read("dist/page.html")).unwrap();
    assert!(after_inc.contains("Snippet beta updated!"), "{after_inc}");
    assert!(!after_inc.contains("Snippet alpha."), "{after_inc}");

    // 4. Mutating CSS file produces a different content hash (miss) and rebuilds.
    work.write("style.css", "body { color: crimson; }\n");
    let css_run = work.run(&base_args);
    assert_eq!(css_run.code, 0, "{}", css_run.stderr);
    let css_json: Value = serde_json::from_str(css_run.stdout.trim()).unwrap();
    assert!(css_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);

    // 5. Mutating template file invalidates and reflects the new template.
    work.write(
        "tpl.html",
        "<!DOCTYPE html><html><head><title>$title$</title></head><body><!--TPL2-->$body$</body></html>\n",
    );
    let tpl_run = work.run(&base_args);
    assert_eq!(tpl_run.code, 0, "{}", tpl_run.stderr);
    let tpl_json: Value = serde_json::from_str(tpl_run.stdout.trim()).unwrap();
    assert!(tpl_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    let after_tpl = String::from_utf8(work.read("dist/page.html")).unwrap();
    assert!(after_tpl.contains("<!--TPL2-->"), "{after_tpl}");

    // 6. Mutating source file invalidates and updates output.
    work.write(
        "docs/page.md",
        "# Updated Guide {#sec:guide}\n\n!include snippet.md\n\nSee @sec:guide.\n",
    );
    let src_run = work.run(&base_args);
    assert_eq!(src_run.code, 0, "{}", src_run.stderr);
    let src_json: Value = serde_json::from_str(src_run.stdout.trim()).unwrap();
    assert!(src_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    let after_src = String::from_utf8(work.read("dist/page.html")).unwrap();
    assert!(after_src.contains("Updated Guide"), "{after_src}");

    // 7. Corrupting every file in `.weavon-cache/` recovers gracefully without crashing.
    for sub in ["ast", "diagrams", "crossref"] {
        let dir = work.path(&format!(".weavon-cache/{sub}"));
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.path().extension().is_some_and(|e| e == "wvc") {
                    std::fs::write(entry.path(), b"CORRUPTED_GARBAGE_BYTES").unwrap();
                }
            }
        }
    }
    let recover = work.run(&base_args);
    assert_eq!(recover.code, 0, "recover stderr: {}", recover.stderr);
    assert_eq!(
        String::from_utf8(work.read("dist/page.html")).unwrap(),
        after_src
    );
    // Warm build after recovery hits again!
    let post_recover = work.run(&base_args);
    assert_eq!(post_recover.code, 0);
    let post_json: Value = serde_json::from_str(post_recover.stdout.trim()).unwrap();
    assert!(post_json["cache"]["ast"]["hits"].as_u64().unwrap() >= 1);
}

#[test]
fn no_cache_custom_cache_dir_and_sandbox_are_respected() {
    // `--no-cache` creates no `.weavon-cache/`.
    let work_no = Work::new("no-cache");
    work_no.write("a.md", "# Hello\n");
    let res = work_no.run(&["build", "a.md", "--output-dir", "out", "--no-cache"]);
    assert_eq!(res.code, 0, "{}", res.stderr);
    assert!(!work_no.path(".weavon-cache").exists());

    // `--cache-dir custom-cache` writes there and NOT `.weavon-cache/`.
    let work_custom = Work::new("custom-cache");
    work_custom.write("a.md", "# Custom\n");
    let res = work_custom.run(&[
        "build",
        "a.md",
        "--output-dir",
        "out",
        "--cache-dir",
        "my-cache",
    ]);
    assert_eq!(res.code, 0, "{}", res.stderr);
    assert!(!work_custom.path(".weavon-cache").exists());
    assert!(count_wvc_files(&work_custom.path("my-cache/ast")) >= 1);

    // `--sandbox` MUST NOT write `.weavon-cache/`.
    let work_sb = Work::new("sandbox-cache");
    work_sb.write("a.md", "# Sandboxed\n");
    let res = work_sb.run(&["build", "a.md", "--output-dir", "out", "--sandbox"]);
    assert_eq!(res.code, 0, "{}", res.stderr);
    assert!(
        !work_sb.path(".weavon-cache").exists(),
        "sandbox build must not create .weavon-cache"
    );
}

#[test]
fn book_build_caches_chapters_and_invalidates_on_weavon_yaml_change() {
    let work = Work::new("book-cache");
    work.write("part.md", "Included book note.\n");
    work.write(
        "ch1.md",
        "# Chapter One {#sec:one}\n\n!include part.md\n\nSee @sec:one.\n\n```mermaid\nflowchart LR\n  X --> Y\n```\n",
    );
    work.write(
        "weavon.yaml",
        "title: Book V1\nchapters:\n  - ch1.md\ntargets:\n  - html\n",
    );

    let cold = work.run(&[
        "build",
        "--config",
        "weavon.yaml",
        "--verbose",
        "--diagnostics=json",
    ]);
    assert_eq!(cold.code, 0, "{}", cold.stderr);
    let cold_json: Value = serde_json::from_str(cold.stdout.trim()).unwrap();
    assert_eq!(cold_json["mode"], "book");
    assert_eq!(cold_json["cache"]["hits"], 0);
    assert!(cold_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    assert!(cold_json["cache"]["diagrams"]["misses"].as_u64().unwrap() >= 1);
    assert!(cold_json["cache"]["crossref"]["misses"].as_u64().unwrap() >= 1);
    let cold_html = work.read("dist/index.html");
    assert!(String::from_utf8_lossy(&cold_html).contains("Book V1"));

    // Warm book build hits cache and produces byte-identical HTML.
    let warm = work.run(&[
        "build",
        "--config",
        "weavon.yaml",
        "--verbose",
        "--diagnostics=json",
    ]);
    assert_eq!(warm.code, 0, "{}", warm.stderr);
    let warm_json: Value = serde_json::from_str(warm.stdout.trim()).unwrap();
    assert!(warm_json["cache"]["ast"]["hits"].as_u64().unwrap() >= 1);
    assert!(warm_json["cache"]["diagrams"]["hits"].as_u64().unwrap() >= 1);
    assert!(warm_json["cache"]["crossref"]["hits"].as_u64().unwrap() >= 1);
    assert_eq!(warm_json["cache"]["misses"], 0);
    assert_eq!(work.read("dist/index.html"), cold_html);

    // Mutating `weavon.yaml` invalidates book cache and updates output.
    work.write(
        "weavon.yaml",
        "title: Book V2\nchapters:\n  - ch1.md\ntargets:\n  - html\n",
    );
    let updated = work.run(&[
        "build",
        "--config",
        "weavon.yaml",
        "--verbose",
        "--diagnostics=json",
    ]);
    assert_eq!(updated.code, 0, "{}", updated.stderr);
    let updated_json: Value = serde_json::from_str(updated.stdout.trim()).unwrap();
    assert!(updated_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1);
    let updated_html = String::from_utf8(work.read("dist/index.html")).unwrap();
    assert!(updated_html.contains("Book V2"), "{updated_html}");
}

struct RunningServer(Child);

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_preview_cli(work: &Work, args: &[&str]) -> (RunningServer, String) {
    let mut cmd = Command::new(WEAVON);
    cmd.args(args)
        .current_dir(&work.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", work.0.join(".home"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    for key in ["SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP"] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    let mut child = cmd.spawn().expect("spawn weavon preview");
    let stderr = child.stderr.take().expect("stderr");
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read preview url line");
    let url = line.trim().rsplit(' ').next().expect("url").to_owned();
    let addr = url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    (RunningServer(child), addr)
}

fn http_req_full(addr: &str, method: &str, path: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).expect("connect preview");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if !body.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let (resp_head, resp_body) = text.split_once("\r\n\r\n").map_or_else(
        || (String::new(), String::new()),
        |(h, b)| (h.to_owned(), b.to_owned()),
    );
    (status, resp_head, resp_body)
}

fn http_req(addr: &str, method: &str, path: &str, body: &str) -> (u16, String) {
    let (status, _, body) = http_req_full(addr, method, path, body);
    (status, body)
}

#[test]
fn preview_cli_bidirectional_scroll_sync_and_normal_html_isolation() {
    let work = Work::new("preview-sync");
    work.write(
        "doc.md",
        "# Heading One\n\nParagraph across\ntwo lines.\n\n- Alpha\n- Beta\n\n```rust\nfn hi() {}\n```\n",
    );

    // Normal `weavon doc.md -t html` MUST have zero `data-source-line` attributes!
    let normal = work.run(&["doc.md", "-t", "html"]);
    assert_eq!(normal.code, 0, "{}", normal.stderr);
    assert!(
        !normal.stdout.contains("data-source-line"),
        "normal HTML must not include preview source-line attrs: {}",
        normal.stdout
    );

    // Live `weavon preview` emits exact `data-source-line` / `data-source-line-end` and sync endpoints.
    let (_server, addr) = start_preview_cli(&work, &["preview", "doc.md", "--port", "0"]);

    let (st, shell_html) = http_req(&addr, "GET", "/", "");
    assert_eq!(st, 200);
    assert!(
        shell_html
            .contains(r#"<iframe id="preview-frame" sandbox="allow-same-origin" src="/content">"#),
        "{shell_html}"
    );
    assert!(!shell_html.contains("allow-scripts"), "{shell_html}");

    let (st, content_head, content) = http_req_full(&addr, "GET", "/content", "");
    assert_eq!(st, 200);
    assert!(
        content_head.contains("script-src 'none'")
            && content_head.contains("object-src 'none'")
            && content_head.contains("base-uri 'none'")
            && content_head.contains("sandbox allow-same-origin")
            && !content_head.contains("allow-scripts"),
        "{content_head}"
    );
    assert!(
        content.contains(r#"<h1 data-source-line="1" data-source-line-end="1""#),
        "{content}"
    );
    assert!(
        content.contains(r#"<p data-source-line="3" data-source-line-end="4">"#),
        "{content}"
    );
    assert!(
        content.contains(r#"<li data-source-line="6" data-source-line-end="6">"#),
        "{content}"
    );
    assert!(
        content.contains(r#"<pre data-source-line="9" data-source-line-end="11""#),
        "{content}"
    );

    let (st, sm_body) = http_req(&addr, "GET", "/sourcemap", "");
    assert_eq!(st, 200);
    let sm: Value = serde_json::from_str(&sm_body).expect("sourcemap json");
    assert_eq!(sm["file"], "doc.md");
    let blocks = sm["blocks"].as_array().expect("blocks array");
    assert!(blocks.len() >= 5, "{sm}");

    // Subscribe to `/events` SSE stream and verify `POST /sync` and `POST /cursor` delivery.
    let mut sse = TcpStream::connect(&addr).expect("connect sse");
    sse.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        sse,
        "GET /events HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n\r\n"
    )
    .unwrap();
    let read_until = |stream: &mut TcpStream, needle: &str| -> String {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 256];
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(n) = stream.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf);
                if text.contains(needle) {
                    return text.into_owned();
                }
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    };
    let hello = read_until(&mut sse, "event: connected");
    assert!(hello.contains("event: connected"), "{hello}");

    let (st, _) = http_req(&addr, "POST", "/sync", r#"{"line":9,"file":"doc.md"}"#);
    assert_eq!(st, 200);
    let scroll_ev = read_until(&mut sse, "event: scroll");
    assert!(scroll_ev.contains(r#""line":9"#), "{scroll_ev}");

    let (st, _) = http_req(
        &addr,
        "POST",
        "/cursor",
        r#"{"line":3,"endLine":4,"source":"preview"}"#,
    );
    assert_eq!(st, 200);
    let cursor_ev = read_until(&mut sse, "event: cursor");
    assert!(
        cursor_ev.contains(r#""line":3"#) && cursor_ev.contains(r#""endLine":4"#),
        "{cursor_ev}"
    );

    let (st, cur_body) = http_req(&addr, "GET", "/cursor", "");
    assert_eq!(st, 200);
    let cur: Value = serde_json::from_str(&cur_body).unwrap();
    assert_eq!(cur["line"], 3);
    assert_eq!(cur["endLine"], 4);

    let (st, _) = http_req(&addr, "POST", "/sync", "{bad json");
    assert_eq!(st, 400);

    let mut patches = TcpStream::connect(&addr).expect("connect patches");
    patches
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        patches,
        "GET /events?patch HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n\r\n"
    )
    .unwrap();
    read_until(&mut patches, "event: connected");
    work.write(
        "doc.md",
        "# Heading One\n\nAn edited paragraph.\n\n- Alpha\n- Beta\n\n```rust\nfn hi() {}\n```\n",
    );
    let patch = read_until(&mut patches, "</p>");
    assert!(
        patch.contains("event: patch") && patch.contains("An edited paragraph."),
        "{patch}"
    );
}

#[test]
fn ipynb_output_flag_invalidates_ast_cache() {
    let work = Work::new("ipynb-key");
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 2,
        "metadata": {},
        "cells": [
            {
                "cell_type": "code",
                "execution_count": 7,
                "metadata": {},
                "source": ["x = 42\n"],
                "outputs": [
                    {
                        "output_type": "stream",
                        "name": "stdout",
                        "text": ["hello-from-notebook-output\n"]
                    }
                ]
            }
        ]
    });
    work.write("nb.ipynb", &nb.to_string());

    let all_run = work.run(&[
        "build",
        "nb.ipynb",
        "-f",
        "ipynb",
        "-t",
        "html",
        "--ipynb-output=all",
        "--output-dir",
        "dist",
        "--diagnostics=json",
    ]);
    assert_eq!(all_run.code, 0, "{}", all_run.stderr);
    let html_all = String::from_utf8(work.read("dist/nb.html")).unwrap();
    assert!(
        html_all.contains("hello-from-notebook-output"),
        "{html_all}"
    );

    let none_run = work.run(&[
        "build",
        "nb.ipynb",
        "-f",
        "ipynb",
        "-t",
        "html",
        "--ipynb-output=none",
        "--output-dir",
        "dist",
        "--diagnostics=json",
    ]);
    assert_eq!(none_run.code, 0, "{}", none_run.stderr);
    let none_json: Value = serde_json::from_str(none_run.stdout.trim()).unwrap();
    assert!(
        none_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1,
        "{none_json}"
    );
    let html_none = String::from_utf8(work.read("dist/nb.html")).unwrap();
    assert!(
        !html_none.contains("hello-from-notebook-output"),
        "{html_none}"
    );
}

#[test]
fn asciidoc_reader_include_invalidates_ast_cache() {
    let work = Work::new("adoc-include");
    work.write("docs/part.adoc", "Initial AsciiDoc included paragraph.\n");
    work.write("docs/main.adoc", "= Guide\n\ninclude::part.adoc[]\n");

    let args = [
        "build",
        "docs/main.adoc",
        "-f",
        "asciidoc",
        "-t",
        "html",
        "--output-dir",
        "dist",
        "--diagnostics=json",
    ];
    let cold = work.run(&args);
    assert_eq!(cold.code, 0, "{}", cold.stderr);
    let cold_html = String::from_utf8(work.read("dist/main.html")).unwrap();
    assert!(
        cold_html.contains("Initial AsciiDoc included paragraph."),
        "{cold_html}"
    );

    let warm = work.run(&args);
    assert_eq!(warm.code, 0, "{}", warm.stderr);
    let warm_json: Value = serde_json::from_str(warm.stdout.trim()).unwrap();
    assert!(
        warm_json["cache"]["ast"]["hits"].as_u64().unwrap() >= 1,
        "{warm_json}"
    );

    work.write("docs/part.adoc", "Updated AsciiDoc included paragraph!\n");
    let after = work.run(&args);
    assert_eq!(after.code, 0, "{}", after.stderr);
    let after_json: Value = serde_json::from_str(after.stdout.trim()).unwrap();
    assert!(
        after_json["cache"]["ast"]["misses"].as_u64().unwrap() >= 1,
        "{after_json}"
    );
    let after_html = String::from_utf8(work.read("dist/main.html")).unwrap();
    assert!(
        after_html.contains("Updated AsciiDoc included paragraph!"),
        "{after_html}"
    );
    assert!(
        !after_html.contains("Initial AsciiDoc included paragraph."),
        "{after_html}"
    );
}

#[test]
fn docx_embedded_media_is_preserved_across_warm_builds() {
    let work = Work::new("docx-media");
    // Minimal valid 1x1 red PNG.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    work.write_bytes("dot.png", PNG_1X1);
    work.write("src.md", "# Photo Doc\n\n![Red dot](dot.png)\n");

    let mk = work.run(&["src.md", "-o", "sample.docx"]);
    assert_eq!(mk.code, 0, "{}", mk.stderr);

    let count_pngs = |root: &Path| -> usize {
        fn walk(dir: &Path, count: &mut usize) {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        walk(&p, count);
                    } else if p.extension().is_some_and(|e| e == "png") {
                        *count += 1;
                    }
                }
            }
        }
        let mut count = 0;
        walk(root, &mut count);
        count
    };

    let cold = work.run(&[
        "build",
        "sample.docx",
        "-f",
        "docx",
        "-t",
        "html",
        "--extract-media=media1",
        "--output-dir",
        "out1",
    ]);
    assert_eq!(cold.code, 0, "{}", cold.stderr);
    assert!(
        count_pngs(&work.path("media1")) >= 1,
        "cold build must extract embedded DOCX image"
    );

    // Warm second build MUST NOT lose embedded media!
    let warm = work.run(&[
        "build",
        "sample.docx",
        "-f",
        "docx",
        "-t",
        "html",
        "--extract-media=media2",
        "--output-dir",
        "out2",
    ]);
    assert_eq!(warm.code, 0, "{}", warm.stderr);
    assert!(
        count_pngs(&work.path("media2")) >= 1,
        "warm build must not lose embedded DOCX image"
    );
    assert_eq!(
        count_wvc_files(&work.path(".weavon-cache/ast")),
        0,
        "AST entry with embedded media must not be cached"
    );
}

#[test]
fn metadata_file_precedence_over_x_include_matches_no_cache() {
    let work = Work::new("meta-precedence");
    work.write(
        "inc.md",
        "---\ntitle: From Include\n---\n\nIncluded text.\n",
    );
    work.write("main.md", "!include inc.md\n\nMain text.\n");
    work.write("meta.yaml", "title: From Metadata File\n");

    let no_cache = work.run(&[
        "build",
        "main.md",
        "-f",
        "markdown+x_include",
        "-t",
        "html5",
        "-s",
        "--metadata-file=meta.yaml",
        "--output-dir",
        "out-nocache",
        "--no-cache",
    ]);
    assert_eq!(no_cache.code, 0, "{}", no_cache.stderr);
    let expected_html = String::from_utf8(work.read("out-nocache/main.html")).unwrap();
    assert!(
        expected_html.contains("<title>From Metadata File</title>"),
        "{expected_html}"
    );

    let cached_args = [
        "build",
        "main.md",
        "-f",
        "markdown+x_include",
        "-t",
        "html5",
        "-s",
        "--metadata-file=meta.yaml",
        "--output-dir",
        "out-cached",
        "--diagnostics=json",
    ];
    let cold = work.run(&cached_args);
    assert_eq!(cold.code, 0, "{}", cold.stderr);
    let cold_html = String::from_utf8(work.read("out-cached/main.html")).unwrap();
    assert_eq!(cold_html, expected_html);

    let warm = work.run(&cached_args);
    assert_eq!(warm.code, 0, "{}", warm.stderr);
    let warm_json: Value = serde_json::from_str(warm.stdout.trim()).unwrap();
    assert!(
        warm_json["cache"]["ast"]["hits"].as_u64().unwrap() >= 1,
        "{warm_json}"
    );
    let warm_html = String::from_utf8(work.read("out-cached/main.html")).unwrap();
    assert_eq!(warm_html, expected_html);
}

#[test]
fn fail_if_warnings_matches_between_cold_and_warm_builds() {
    let work = Work::new("warn-cache");
    // Invalid UTF-8 byte triggers a `NotUtf8Encoded` parse warning.
    work.write_bytes("warn.md", b"# Hello\n\nBad byte: \xff\n");

    // Even if a prior build ran without `--fail-if-warnings`, parsing emitted
    // a warning so the AST must NOT be stored in `.weavon-cache/`.
    let first = work.run(&["build", "warn.md", "-t", "html", "--output-dir", "out1"]);
    assert_eq!(first.code, 0, "{}", first.stderr);
    assert_eq!(
        count_wvc_files(&work.path(".weavon-cache/ast")),
        0,
        "AST with parse warnings must not be cached"
    );

    // Subsequent build with `--fail-if-warnings` MUST fail identically.
    let second = work.run(&[
        "build",
        "warn.md",
        "-t",
        "html",
        "--fail-if-warnings",
        "--output-dir",
        "out2",
    ]);
    assert_ne!(
        second.code, 0,
        "build with --fail-if-warnings must fail even after prior cached build"
    );
    let third = work.run(&[
        "build",
        "warn.md",
        "-t",
        "html",
        "--fail-if-warnings",
        "--output-dir",
        "out3",
    ]);
    assert_eq!(third.code, second.code);
}

#[test]
fn duplicate_crossref_labels_preserve_distinct_numbering_on_warm_build() {
    let work = Work::new("dup-crossref");
    work.write(
        "dup.md",
        "![First](a.png){#fig:dup}\n\n![Second](b.png){#fig:dup}\n\nSee @fig:dup.\n",
    );

    let args = [
        "build",
        "dup.md",
        "-f",
        "markdown+x_crossref",
        "-t",
        "html",
        "--output-dir",
        "dist",
    ];
    let cold = work.run(&args);
    assert_eq!(cold.code, 0, "{}", cold.stderr);
    let cold_html = String::from_utf8(work.read("dist/dup.html")).unwrap();
    assert!(
        cold_html.contains("Figure\u{a0}1:") || cold_html.contains("Figure 1:"),
        "{cold_html}"
    );
    assert!(
        cold_html.contains("Figure\u{a0}2:") || cold_html.contains("Figure 2:"),
        "{cold_html}"
    );

    let warm = work.run(&args);
    assert_eq!(warm.code, 0, "{}", warm.stderr);
    let warm_html = String::from_utf8(work.read("dist/dup.html")).unwrap();
    assert!(
        warm_html.contains("Figure\u{a0}1:") || warm_html.contains("Figure 1:"),
        "{warm_html}"
    );
    assert!(
        warm_html.contains("Figure\u{a0}2:") || warm_html.contains("Figure 2:"),
        "{warm_html}"
    );
    assert_eq!(warm_html, cold_html);
}

/// A ZIP archive that stores `entries` with no compression.
fn stored_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        !crc
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let crc = crc32(data.as_bytes()).to_le_bytes();
        let len = u32::try_from(data.len()).unwrap().to_le_bytes();
        let name_len = u16::try_from(name.len()).unwrap().to_le_bytes();
        let offset = u32::try_from(out.len()).unwrap().to_le_bytes();
        // The extract version, then no flags, no compression, no time and
        // no date.
        let common = [
            &[20, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
            &crc[..],
            &len[..],
            &len[..],
            &name_len[..],
        ]
        .concat();
        out.extend(
            [
                &b"PK\x03\x04"[..],
                &common[..],
                &[0, 0][..],
                name.as_bytes(),
                data.as_bytes(),
            ]
            .concat(),
        );
        central.extend(
            [
                &b"PK\x01\x02"[..],
                &[20, 0][..],
                &common[..],
                &[0; 12][..],
                &offset[..],
                name.as_bytes(),
            ]
            .concat(),
        );
    }
    let count = u16::try_from(entries.len()).unwrap().to_le_bytes();
    let size = u32::try_from(central.len()).unwrap().to_le_bytes();
    let start = u32::try_from(out.len()).unwrap().to_le_bytes();
    out.extend(central);
    out.extend(
        [
            &b"PK\x05\x06"[..],
            &[0; 4][..],
            &count[..],
            &count[..],
            &size[..],
            &start[..],
            &[0, 0][..],
        ]
        .concat(),
    );
    out
}

/// A Word document with one paragraph on an A4 page with half-inch margins.
fn a4_docx() -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root = format!(
        r#"<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let rels = format!(r#"<Relationships xmlns="{REL}"/>"#);
    let document = format!(
        r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>A page of Word</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    stored_zip(&[
        ("[Content_Types].xml", types),
        ("_rels/.rels", &root),
        ("word/_rels/document.xml.rels", &rels),
        ("word/document.xml", &document),
    ])
}

/// The PDF with its dates and its file identifier hidden, because they
/// change with the time of the run.
fn without_dates(pdf: &[u8]) -> Vec<u8> {
    let mut out = pdf.to_vec();
    let keys: [(&str, u8); 6] = [
        ("/CreationDate (", b')'),
        ("/ModDate (", b')'),
        ("/ID [", b']'),
        ("<xmp:CreateDate>", b'<'),
        ("<xmp:ModifyDate>", b'<'),
        ("<xmp:MetadataDate>", b'<'),
    ];
    for (key, end) in keys {
        let key = key.as_bytes();
        let mut from = 0;
        while let Some(found) = out[from..].windows(key.len()).position(|w| w == key) {
            let mut index = from + found + key.len();
            while index < out.len() && out[index] != end {
                out[index] = b'x';
                index += 1;
            }
            from = index;
        }
    }
    out
}

fn media_box(pdf: &[u8]) -> (f64, f64) {
    let text = String::from_utf8_lossy(pdf);
    let start = text.find("/MediaBox [0 0 ").unwrap() + "/MediaBox [0 0 ".len();
    let mut numbers = text[start..]
        .split([' ', ']'])
        .map(|number| number.parse::<f64>().unwrap());
    (numbers.next().unwrap(), numbers.next().unwrap())
}

#[test]
fn a_word_page_setup_reaches_the_pdf_with_and_without_the_ast_cache() {
    let work = Work::new("docx-page");
    work.write_bytes("page.docx", &a4_docx());
    let pdf = |dir: &str, extra: &[&str]| {
        let mut args = vec![
            "build",
            "page.docx",
            "-f",
            "docx",
            "-t",
            "pdf",
            "--output-dir",
            dir,
        ];
        args.extend_from_slice(extra);
        let run = work.run(&args);
        assert_eq!(run.code, 0, "{}", run.stderr);
        work.read(&format!("{dir}/page.pdf"))
    };
    let ast_entries = || count_wvc_files(&work.path(".weavon-cache/ast"));

    let cold = pdf("cold", &[]);
    let warm = pdf("warm", &[]);
    assert_eq!(
        ast_entries(),
        0,
        "a conversion that needs the Word layout does not use the AST cache"
    );
    let html = work.run(&[
        "build",
        "page.docx",
        "-f",
        "docx",
        "-t",
        "html",
        "--output-dir",
        "html",
    ]);
    assert_eq!(html.code, 0, "{}", html.stderr);
    assert_eq!(ast_entries(), 1, "other targets keep the AST cache");
    let after_html = pdf("after-html", &[]);
    let uncached = pdf("uncached", &["--no-cache"]);

    let (width, height) = media_box(&cold);
    assert!(
        (width - 595.3).abs() < 0.1 && (height - 841.9).abs() < 0.1,
        "{width} x {height}"
    );
    let cold = without_dates(&cold);
    assert!(
        cold == without_dates(&warm),
        "the warm build differs from the cold build"
    );
    assert!(
        cold == without_dates(&after_html),
        "the build after an HTML build differs"
    );
    assert!(
        cold == without_dates(&uncached),
        "the build with no cache differs"
    );
}
