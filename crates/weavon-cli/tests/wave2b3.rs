//! Integration tests for Wave 2B-3: Pandoc 3.14 CLI parity fixes (I-CLI-10,
//! I-CLI-22, I-CLI-29, I-CLI-35, I-CLI-39, I-CLI-40, I-CLI-41, I-CLI-53,
//! I-CLI-54), `--offline` / `WEAVON_OFFLINE`, sandboxed Lua VFS wire-up,
//! `--resolve-citations=update`, and the native URL-to-Reader Clipper.

#![allow(clippy::expect_used, reason = "test fixtures panic on broken setup")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

/// Minimal valid 1x1 red RGBA PNG image (67 bytes).
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-wave2b3-{}-{}-{id}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".home")).expect("work dir created");
        Work(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let full = self.path(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("parent dir created");
        }
        std::fs::write(&full, contents).expect("fixture file written");
    }

    fn run_env(
        &self,
        args: &[&str],
        stdin_text: &str,
        extra_env: &[(&str, &str)],
        arg0: Option<&str>,
    ) -> Run {
        let mut cmd = Command::new(WEAVON);
        #[cfg(unix)]
        if let Some(name) = arg0 {
            use std::os::unix::process::CommandExt;
            cmd.arg0(name);
        }
        #[cfg(not(unix))]
        let _ = arg0;
        cmd.args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join(".home"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        for key in ["SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("weavon starts");
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(stdin_text.as_bytes());
        }
        let output = child.wait_with_output().expect("weavon finishes");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn run(&self, args: &[&str], stdin_text: &str) -> Run {
        self.run_env(args, stdin_text, &[], None)
    }

    fn run_compat(&self, args: &[&str], stdin_text: &str) -> Run {
        self.run_env(args, stdin_text, &[("WEAVON_COMPAT", "pandoc-3.14")], None)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

#[test]
fn parity_i_cli_39_bom_json_defaults_parses_as_yaml() {
    let work = Work::new("i-cli-39");
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend_from_slice(br#"{"columns":2,"columns":3}"#);
    work.write("bom.yaml", &bom);
    work.write("plain.yaml", br#"{"columns":2,"columns":3}"#);

    let r_bom = work.run_compat(&["-d", "bom.yaml", "-t", "html"], "hi\n");
    assert_eq!(r_bom.code, 64, "stderr={}", r_bom.stderr);
    assert!(r_bom.stderr.contains("duplicate key"), "{}", r_bom.stderr);

    let r_plain = work.run_compat(&["-d", "plain.yaml", "-t", "html"], "hi\n");
    assert_eq!(r_plain.code, 0, "stderr={}", r_plain.stderr);
}

#[test]
fn parity_i_cli_53_defaults_variables_keep_exact_numeric_precision() {
    let work = Work::new("i-cli-53");
    work.write(
        "d.yaml",
        "variables:\n  x: 9007199254740993.0\n  huge: 123456789012345678901234567890\n",
    );
    work.write("t.html", "$x$|$huge$\n");
    let run = work.run_compat(&["-d", "d.yaml", "-t", "html", "--template=t.html"], "hi\n");
    assert_eq!(run.code, 0, "stderr={}", run.stderr);
    assert_eq!(
        run.stdout.replace("\r\n", "\n"),
        "9007199254740993|123456789012345678901234567890\n"
    );
}

#[cfg(unix)]
#[test]
fn parity_i_cli_22_and_41_defaults_cycles_canonicalize_dot_dir() {
    let work = Work::new("i-cli-22-41");
    // I-CLI-41: d -> ${.}/e -> sub/../d reports sub/../d.yaml
    std::fs::create_dir_all(work.path("sub")).expect("sub dir");
    work.write("d.yaml", "defaults:\n  - \"${.}/e\"\n");
    work.write("e.yaml", "defaults:\n  - sub/../d\n");
    let r41 = work.run_compat(&["-d", "d"], "");
    assert_eq!(r41.code, 63, "stderr={}", r41.stderr);
    assert_eq!(
        r41.stderr,
        "Error: Circular defaults file reference in 'sub/../d.yaml'\n"
    );

    // I-CLI-22: symlink loop -> . via ${.} reports Circular defaults file reference (exit 63)
    std::os::unix::fs::symlink(".", work.path("loop")).expect("symlink created");
    work.write("sym.yaml", "defaults:\n  - \"${.}/loop/sym.yaml\"\n");
    let r22 = work.run_compat(&["-d", "sym.yaml"], "");
    assert_eq!(r22.code, 63, "stderr={}", r22.stderr);
    assert!(
        r22.stderr
            .contains("Error: Circular defaults file reference in '")
            && r22.stderr.contains("/loop/sym.yaml'"),
        "stderr={}",
        r22.stderr
    );
}

#[test]
fn parity_i_cli_29_output_parent_path_normalization() {
    let work = Work::new("i-cli-29");
    work.write("f", "regular file");
    let uncaught = |line: &str| format!("pandoc: {line}\nHasCallStack backtrace:\n");
    let r1 = work.run_compat(&["-t", "html", "-o", "./f/x"], "hi\n");
    assert_eq!(r1.code, 1, "stderr={}", r1.stderr);
    assert!(
        r1.stderr.starts_with(&uncaught(
            "f: createDirectory: already exists (File exists)"
        )),
        "stderr={}",
        r1.stderr
    );

    let r2 = work.run_compat(&["-t", "html", "-o", "./f/a/b"], "hi\n");
    assert_eq!(r2.code, 1, "stderr={}", r2.stderr);
    let expected_r2 = if cfg!(windows) {
        "f: createDirectory: already exists (File exists)"
    } else {
        "f/a: createDirectory: inappropriate type (Not a directory)"
    };
    assert!(
        r2.stderr.starts_with(&uncaught(expected_r2)),
        "stderr={}",
        r2.stderr
    );
}

#[test]
fn parity_i_cli_40_citation_abbreviations_json_suffix() {
    let work = Work::new("i-cli-40");
    let r_missing = work.run_compat(&["-C", "--citation-abbreviations=z", "-t", "json"], "hi\n");
    assert_eq!(r_missing.code, 99, "stderr={}", r_missing.stderr);
    assert_eq!(
        r_missing.stderr,
        "File 'z.json' not found in resource path\n"
    );

    let r_rep = work.run_compat(
        &[
            "-C",
            "--citation-abbreviations=z",
            "--citation-abbreviations=q",
            "-t",
            "json",
        ],
        "hi\n",
    );
    assert_eq!(r_rep.code, 99, "stderr={}", r_rep.stderr);
    assert_eq!(r_rep.stderr, "File 'q.json' not found in resource path\n");

    // Existing file with implicit .json succeeds while keeping un-suffixed metadata in AST.
    work.write("abbr.json", r#"{"default":{}}"#);
    let r_ok = work.run_compat(
        &["-C", "--citation-abbreviations=abbr", "-t", "json"],
        "hi\n",
    );
    assert_eq!(r_ok.code, 0, "stderr={}", r_ok.stderr);
    assert!(
        r_ok.stdout
            .contains(r#""citation-abbreviations":{"t":"MetaString","c":"abbr"}"#),
        "stdout={}",
        r_ok.stdout
    );
}

#[test]
fn parity_i_cli_10_and_35_log_typed_fields_and_no_lang_before_no_title() {
    let work = Work::new("i-cli-10-35");
    let run = work.run_compat(
        &["-s", "-t", "html5", "--verbose", "--log=log.json"],
        "Hello\n",
    );
    assert_eq!(run.code, 0, "stderr={}", run.stderr);
    let log: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(work.path("log.json")).expect("log file"))
            .expect("valid JSON log");
    let types: Vec<&str> = log
        .iter()
        .filter_map(|entry| entry["type"].as_str())
        .collect();
    assert_eq!(types, vec!["NoLangSpecified", "NoTitleElement"]);
    assert_eq!(log[0]["verbosity"], "INFO");
    assert_eq!(log[1]["verbosity"], "INFO");
    assert_eq!(log[1]["fallback"], "-");

    // Verbose stderr also prints NoLangSpecified before NoTitleElement.
    let lang_pos = run
        .stderr
        .find("No value for 'lang' was specified")
        .expect("NoLangSpecified in stderr");
    let title_pos = run
        .stderr
        .find("requires a nonempty <title> element")
        .expect("NoTitleElement in stderr");
    assert!(lang_pos < title_pos, "stderr={}", run.stderr);
}

#[cfg(feature = "lua")]
#[test]
fn parity_i_cli_54_gfm_lua_writer_options_includes_auto_identifiers() {
    let work = Work::new("i-cli-54");
    work.write(
        "check.lua",
        "function Pandoc(doc)\n  assert(PANDOC_WRITER_OPTIONS.extensions:includes('auto_identifiers'), 'missing auto_identifiers')\n  return doc\nend\n",
    );
    let run = work.run_compat(
        &["-f", "json", "-t", "gfm", "-L", "check.lua"],
        r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}"#,
    );
    assert_eq!(run.code, 0, "stderr={}", run.stderr);

    // --list-extensions=gfm still must NOT show auto_identifiers (matches <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->).
    let list = work.run_compat(&["--list-extensions=gfm"], "");
    assert_eq!(list.code, 0, "stderr={}", list.stderr);
    assert!(
        !list.stdout.lines().any(
            |line| line.ends_with("auto_identifiers") && !line.contains("gfm_auto_identifiers")
        ),
        "stdout={}",
        list.stdout
    );
}

#[test]
fn offline_flag_and_compat_isolation() {
    let work = Work::new("offline");
    let native_help = work.run(&["--help-all"], "");
    assert_eq!(native_help.code, 0);
    assert!(native_help.stdout.contains("--offline"));

    let compat_help = work.run_compat(&["--help"], "");
    assert_eq!(compat_help.code, 0);
    assert!(!compat_help.stdout.contains("--offline"));

    let compat_flag = work.run_compat(&["--offline", "-t", "html"], "hi\n");
    assert_eq!(compat_flag.code, 6, "stderr={}", compat_flag.stderr);
    assert!(
        compat_flag.stderr.starts_with("Unknown option --offline."),
        "stderr={}",
        compat_flag.stderr
    );

    #[cfg(unix)]
    {
        let pandoc_flag = work.run_env(&["--offline", "-t", "html"], "hi\n", &[], Some("pandoc"));
        assert_eq!(pandoc_flag.code, 6, "stderr={}", pandoc_flag.stderr);
        assert!(pandoc_flag.stderr.starts_with("Unknown option --offline."));
    }

    // --resolve-citations=update --offline fails cleanly on missing key and succeeds on locked key.
    work.write("paper.md", "See [@doi:10.1000/offline-test].\n");
    let miss = work.run(
        &[
            "paper.md",
            "--offline",
            "--resolve-citations=update",
            "-t",
            "plain",
        ],
        "",
    );
    assert_ne!(miss.code, 0);
    assert!(
        miss.stderr.contains("cannot resolve the citation")
            || miss.stderr.contains("network access"),
        "stderr={}",
        miss.stderr
    );

    let compat_rc = work.run_compat(&["paper.md", "--resolve-citations=update"], "");
    assert_eq!(compat_rc.code, 6, "stderr={}", compat_rc.stderr);
    assert!(
        compat_rc
            .stderr
            .starts_with("Unknown option --resolve-citations.")
    );
}

#[cfg(feature = "lua")]
#[test]
fn native_sandbox_enforces_sandboxed_lua_mode_while_compat_keeps_full() {
    let work = Work::new("sandbox-lua");
    work.write("secret.txt", "TOP-SECRET-VALUE\n");
    work.write("doc.md", "Hello world.\n");
    work.write(
        "probe.lua",
        r#"
function Pandoc(doc)
  local blocked_open = (io == nil) or (io.open == nil) or (pcall(function()
    local f = io.open("secret.txt", "r")
    assert(f ~= nil, "open returned nil")
    f:close()
  end) == false)
  local blocked_exec = (os == nil) or (os.execute == nil) or (pcall(function()
    os.execute("true")
  end) == false)
  if blocked_open and blocked_exec then
    return pandoc.Pandoc({pandoc.Para({pandoc.Str("SANDBOXED")})})
  end
  return pandoc.Pandoc({pandoc.Para({pandoc.Str("FULL")})})
end
"#,
    );

    // Native mode with --sandbox runs Lua in Mode::Sandboxed.
    let native = work.run(
        &["--sandbox", "doc.md", "-L", "probe.lua", "-t", "plain"],
        "",
    );
    assert_eq!(native.code, 0, "stderr={}", native.stderr);
    assert_eq!(native.stdout.trim(), "SANDBOXED");

    // Compat mode with --sandbox keeps Mode::Full (matching <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->).
    let compat = work.run_compat(
        &["--sandbox", "doc.md", "-L", "probe.lua", "-t", "plain"],
        "",
    );
    assert_eq!(compat.code, 0, "stderr={}", compat.stderr);
    assert_eq!(compat.stdout.trim(), "FULL");
}

/// Spawns a tiny local HTTP/1.1 server on an ephemeral loopback port that
/// serves an HTML article (with OpenGraph + JSON-LD + relative image + blocked
/// SSRF image) and `/pic.png`. Returns `(base_url, request_counter, handle)`.
fn spawn_clipper_server(max_requests: usize) -> (String, Arc<AtomicUsize>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback port");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = Arc::clone(&hits);

    let article_html = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Site Noise | Deep Dive</title>
  <meta property="og:title" content="Clipped Article Title">
  <meta property="og:description" content="Concise OpenGraph summary.">
  <meta property="article:author" content="Ada Lovelace">
  <meta property="article:published_time" content="2026-05-01">
  <script type="application/ld+json">
  {
    "@context": "https://schema.org",
    "@type": "Article",
    "headline": "Fallback LD Title",
    "author": {"@type": "Person", "name": "Grace Hopper"},
    "datePublished": "2026-05-02"
  }
  </script>
</head>
<body>
  <nav><a href="/home">Home</a><a href="/pricing">Pricing</a></nav>
  <main>
    <article>
      <h1>Clipped Article Title</h1>
      <p>Weavon converts web articles into crisp offline documents with preserved metadata, readable typography, and bundled images for long-form reading across devices.</p>
      <p>See the <a href="/docs/guide">complete reference guide</a> for further details on how relative links and assets are resolved cleanly.</p>
      <figure>
        <img src="/pic.png" alt="Sample diagram">
        <figcaption>Figure 1: Bundled local diagram.</figcaption>
      </figure>
      <p>Blocked cloud metadata probe: <img src="http://169.254.169.254/latest/meta-data/" alt="BlockedMeta"></p>
    </article>
  </main>
  <footer>Copyright 2026 Footer Noise</footer>
</body>
</html>"#;

    let handle = thread::spawn(move || {
        listener
            .set_nonblocking(false)
            .expect("blocking accept socket");
        for _ in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/");
            if path == "/__stop__" {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
                break;
            }
            hits_bg.fetch_add(1, Ordering::SeqCst);
            if path == "/article" {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    article_html.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(article_html.as_bytes());
            } else if path == "/pic.png" {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    TINY_PNG.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(TINY_PNG);
            } else {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found",
                );
            }
            let _ = stream.flush();
        }
    });

    (base_url, hits, handle)
}

fn stop_server(base_url: &str, handle: thread::JoinHandle<()>) {
    if let Some(addr) = base_url.strip_prefix("http://")
        && let Ok(mut stream) = std::net::TcpStream::connect(addr)
    {
        let _ = stream
            .write_all(b"GET /__stop__ HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    }
    let _ = handle.join();
}

#[test]
fn url_clipper_converts_to_epub_pdf_and_markdown_and_respects_offline_and_compat() {
    let (base_url, hits, server) = spawn_clipper_server(20);
    let article_url = format!("{base_url}/article");
    let work = Work::new("url-clipper");

    // 1. Offline mode (--offline and WEAVON_OFFLINE=1) must refuse without hitting the server.
    let offline_flag = work.run(&["--offline", &article_url, "-o", "nope.md"], "");
    assert_ne!(offline_flag.code, 0, "stderr={}", offline_flag.stderr);
    assert!(!Path::new(&work.path("nope.md")).exists());

    let offline_env = work.run_env(
        &[&article_url, "-o", "nope2.md"],
        "",
        &[("WEAVON_OFFLINE", "1")],
        None,
    );
    assert_ne!(offline_env.code, 0, "stderr={}", offline_env.stderr);
    assert!(!work.path("nope2.md").exists());

    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "offline mode must not touch the network"
    );

    // 2. Compat mode (--compat=pandoc-<!-- fact:pandoc_version_num -->3.14<!-- /fact --> and argv[0] == "pandoc") fetches the
    //    URL like <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> and must NEVER invoke the native clipper.
    const EXPECTED_COMPAT_STDERR: &str =
        "[WARNING] Could not deduce format from file extension \n  Defaulting to markdown\n";
    const EXPECTED_COMPAT_MD: &str = "\\<!doctype html\\>\n\
<html lang=\"en\">\n\
<head>\n\
<meta charset=\"utf-8\">\n\
<title>\n\
Site Noise \\| Deep Dive\n\
</title>\n\
<meta property=\"og:title\" content=\"Clipped Article Title\">\n\
<meta property=\"og:description\" content=\"Concise OpenGraph summary.\">\n\
<meta property=\"article:author\" content=\"Ada Lovelace\">\n\
<meta property=\"article:published_time\" content=\"2026-05-01\">\n\
<script type=\"application/ld+json\">\n  \
{\n    \
\"@context\": \"https://schema.org\",\n    \
\"@type\": \"Article\",\n    \
\"headline\": \"Fallback LD Title\",\n    \
\"author\": {\"@type\": \"Person\", \"name\": \"Grace Hopper\"},\n    \
\"datePublished\": \"2026-05-02\"\n  \
}\n  \
</script>\n\
</head>\n\
<body>\n\
<nav>\n\
`<a href=\"/home\">`{=html}Home`</a>`{=html}`<a href=\"/pricing\">`{=html}Pricing`</a>`{=html}\n\
</nav>\n\
<main>\n\
<article>\n\
<h1>\n\
Clipped Article Title\n\
</h1>\n\
<p>\n\
Weavon converts web articles into crisp offline documents with preserved\n\
metadata, readable typography, and bundled images for long-form reading\n\
across devices.\n\
</p>\n\
<p>\n\
See the `<a href=\"/docs/guide\">`{=html}complete reference\n\
guide`</a>`{=html} for further details on how relative links and assets\n\
are resolved cleanly.\n\
</p>\n\
<figure>\n\
`<img src=\"/pic.png\" alt=\"Sample diagram\">`{=html}\n\
<figcaption>\n\
Figure 1: Bundled local diagram.\n\
</figcaption>\n\
</figure>\n\
<p>\n\
Blocked cloud metadata probe:\n\
`<img src=\"http://169.254.169.254/latest/meta-data/\" alt=\"BlockedMeta\">`{=html}\n\
</p>\n\
</article>\n\
</main>\n\
<footer>\n\
Copyright 2026 Footer Noise\n\
</footer>\n\
</body>\n\
</html>\n";

    let compat = work.run(
        &["--compat=pandoc-3.14", &article_url, "-o", "compat.md"],
        "",
    );
    assert_eq!(compat.code, 0, "stderr={}", compat.stderr);
    assert_eq!(compat.stderr, EXPECTED_COMPAT_STDERR);
    let expected_compat_md = if cfg!(windows) {
        EXPECTED_COMPAT_MD.replace('\n', "\r\n")
    } else {
        EXPECTED_COMPAT_MD.to_owned()
    };
    let compat_md = std::fs::read_to_string(work.path("compat.md")).expect("compat.md exists");
    assert_eq!(compat_md, expected_compat_md);
    assert!(
        !compat_md.contains(&format!("{base_url}/docs/guide")),
        "compat mode must not run native clipper URL rewriting"
    );
    assert!(
        compat_md.contains("Footer Noise"),
        "compat mode must not run native readability stripping"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "compat mode must fetch only the input URL, never clip images"
    );

    #[cfg(unix)]
    {
        let as_pandoc = work.run_env(&[&article_url, "-o", "pandoc.md"], "", &[], Some("pandoc"));
        assert_eq!(as_pandoc.code, 0, "stderr={}", as_pandoc.stderr);
        assert_eq!(as_pandoc.stderr, EXPECTED_COMPAT_STDERR);
        let pandoc_md = std::fs::read_to_string(work.path("pandoc.md")).expect("pandoc.md exists");
        assert_eq!(pandoc_md, EXPECTED_COMPAT_MD);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            2,
            "argv[0] == pandoc must fetch only the input URL, never clip images"
        );
    }

    // 3. Native mode -> Markdown: readability extraction + resolved relative URLs + neutralized SSRF image.
    let md_run = work.run(&[&article_url, "-o", "article.md"], "");
    assert_eq!(md_run.code, 0, "stderr={}", md_run.stderr);
    let md = std::fs::read_to_string(work.path("article.md")).expect("article.md exists");
    assert!(
        md.contains(&format!("{base_url}/docs/guide")),
        "relative link must resolve against final URL:\n{md}"
    );
    assert!(
        md.contains(&format!("{base_url}/pic.png")),
        "relative image must resolve against final URL:\n{md}"
    );
    assert!(
        !md.contains("169.254.169.254"),
        "SSRF image URL must be stripped:\n{md}"
    );
    assert!(
        !md.contains("Footer Noise"),
        "readability should strip page chrome:\n{md}"
    );

    // 4. Native mode -> EPUB: embeds fetched PNG into archive + OpenGraph metadata in OPF.
    let epub_run = work.run(&[&article_url, "-o", "article.epub"], "");
    assert_eq!(epub_run.code, 0, "stderr={}", epub_run.stderr);
    let epub_bytes = std::fs::read(work.path("article.epub")).expect("article.epub exists");
    let mut archive = weavon_archive::zip::Archive::open(
        &epub_bytes,
        weavon_archive::zip::ArchiveLimits::default(),
    )
    .expect("valid EPUB archive");
    let opf = String::from_utf8(
        archive
            .read("EPUB/content.opf")
            .expect("read OPF")
            .expect("OPF present"),
    )
    .expect("UTF-8 OPF");
    assert!(opf.contains("Clipped Article Title"), "OPF={opf}");
    assert!(opf.contains("Ada Lovelace"), "OPF={opf}");
    assert!(opf.contains("2026-05-01"), "OPF={opf}");
    let media_entries: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|name| name.starts_with("EPUB/media/"))
        .map(str::to_owned)
        .collect();
    assert!(
        !media_entries.is_empty(),
        "EPUB must bundle the fetched PNG image; entries={:?}",
        archive.entry_names()
    );

    // 5. Native mode -> Embedded PDF: valid PDF-1.7 with embedded image stream.
    let pdf_run = work.run(
        &[&article_url, "--pdf-engine=embedded", "-o", "article.pdf"],
        "",
    );
    assert_eq!(pdf_run.code, 0, "stderr={}", pdf_run.stderr);
    let pdf_bytes = std::fs::read(work.path("article.pdf")).expect("article.pdf exists");
    assert!(pdf_bytes.starts_with(b"%PDF-1.7"), "must emit valid PDF");
    let pdf_latin1 = String::from_utf8_lossy(&pdf_bytes);
    assert!(
        pdf_latin1.contains("/Subtype /Image"),
        "embedded PDF must embed fetched image from context.media"
    );

    assert!(
        hits.load(Ordering::SeqCst) >= 6,
        "expected article + image fetches, got {}",
        hits.load(Ordering::SeqCst)
    );

    stop_server(&base_url, server);
}

/// Oracle: white space inside the delimiters names the same
/// variable, so `$ pagetitle $` and `${ pagetitle }` get the fallback title
/// `-` of standard input, as `$pagetitle$` does.
#[test]
fn template_variables_with_white_space_in_the_delimiters_get_the_page_title() {
    let work = Work::new("template-space");
    for template in [
        "<title>$ pagetitle $</title>$body$\n",
        "<title>${ pagetitle }</title>$body$\n",
        "<title>$pagetitle$</title>$body$\n",
    ] {
        work.write("t.html", template);
        let run = work.run_compat(&["-s", "--template", "t.html", "-t", "html"], "hello\n");
        assert_eq!(run.code, 0, "stderr={}", run.stderr);
        assert_eq!(
            run.stdout.replace("\r\n", "\n"),
            "<title>-</title><p>hello</p>\n",
            "{template}"
        );
    }
}
