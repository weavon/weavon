//! End-to-end tests ensuring binary inputs are rejected when read by text
//! readers in convert mode, compat mode, and native subcommands.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-bin-text-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let full = self.path(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(full, bytes).expect("write bytes");
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Output {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
}

fn run(dir: &Path, args: &[&str], stdin_bytes: Option<&[u8]>) -> Output {
    let mut cmd = Command::new(WEAVON);
    cmd.args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.join("home"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn weavon");
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(bytes).expect("write stdin");
    }
    let out = child.wait_with_output().expect("wait for weavon");
    Output {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn expected_binary_stderr(name: &str) -> String {
    format!("{}\n", weavon::input_not_text_error(name))
}

fn expected_native_binary_stderr(name: &str, format: &str) -> String {
    format!("{}\n", weavon::input_not_text_with_format(name, format))
}

fn generate_binary_doc(dir: &Path, fmt: &str, filename: &str) {
    let out = run(
        dir,
        &["-f", "markdown", "-t", fmt, "-o", filename],
        Some(b"# B\n\ntext b\n"),
    );
    assert_eq!(out.code, 0, "generate {filename}: {}", out.stderr);
}

#[test]
fn two_input_case_matches_pandoc_for_all_binary_formats() {
    let work = Work::new("two-input");
    work.write_bytes("a.md", b"# A\n\ntext a\n");
    for (fmt, name) in [
        ("docx", "b.docx"),
        ("odt", "b.odt"),
        ("epub", "b.epub"),
        ("pptx", "b.pptx"),
    ] {
        generate_binary_doc(&work.0, fmt, name);
    }
    work.write_bytes("b.xlsx", b"PK\x03\x04\x14\x00\x00\x00\x08\x00\xff\x00");
    work.write_bytes(
        "b.pdf",
        b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<<>>\nendobj\n%%EOF\n",
    );
    work.write_bytes("b.doc", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\x00\x00");
    work.write_bytes("b.djvu", b"AT&TFORM\x00\x00\x00\x10DJVU\xff\x00");

    for (name, native_fmt) in [
        ("b.docx", "DOCX document"),
        ("b.odt", "ODT document"),
        ("b.epub", "EPUB document"),
        ("b.pptx", "PPTX presentation"),
        ("b.xlsx", "ZIP archive"),
        ("b.pdf", "PDF document"),
        ("b.doc", "Microsoft Office (OLE2) document"),
        ("b.djvu", "DjVu document"),
    ] {
        let compat = run(
            &work.0,
            &["--compat=pandoc", "a.md", name, "-t", "markdown"],
            None,
        );
        assert_eq!(compat.code, 95, "compat {name}: {}", compat.stderr);
        assert!(compat.stdout.is_empty(), "compat {name}: non-empty stdout");
        assert_eq!(compat.stderr, expected_binary_stderr(name), "compat {name}");

        let native = run(&work.0, &["a.md", name, "-t", "markdown"], None);
        assert_eq!(native.code, 95, "native {name}: {}", native.stderr);
        assert!(native.stdout.is_empty(), "native {name}: non-empty stdout");
        assert_eq!(
            native.stderr,
            expected_native_binary_stderr(name, native_fmt),
            "native {name}"
        );
    }

    // Reversed order (DOCX first, Markdown second) keeps exit 63 unpack failure.
    let reversed = run(&work.0, &["b.docx", "a.md", "-t", "markdown"], None);
    assert_eq!(reversed.code, 63, "{}", reversed.stderr);
    assert!(reversed.stdout.is_empty());
    assert!(
        reversed.stderr.contains(
            "couldn't unpack docx container: Did not find end of central directory signature"
        ),
        "{}",
        reversed.stderr
    );
}

#[test]
fn text_readers_stdin_file_scope_and_defaults_reject_binary_data() {
    let work = Work::new("readers-flags");
    work.write_bytes("a.md", b"# A\n\ntext a\n");
    generate_binary_doc(&work.0, "docx", "b.docx");
    let docx_bytes = fs::read(work.path("b.docx")).expect("read b.docx");

    // All text readers reject binary input with exit 95 and empty stdout.
    for reader in [
        "markdown", "html", "latex", "rst", "org", "csv", "json", "native",
    ] {
        let compat = run(
            &work.0,
            &["--compat=pandoc", "-f", reader, "b.docx", "-t", "markdown"],
            None,
        );
        assert_eq!(compat.code, 95, "compat reader={reader}: {}", compat.stderr);
        assert!(compat.stdout.is_empty(), "compat reader={reader}");
        assert_eq!(compat.stderr, expected_binary_stderr("b.docx"));

        let native = run(&work.0, &["-f", reader, "b.docx", "-t", "markdown"], None);
        assert_eq!(native.code, 95, "native reader={reader}: {}", native.stderr);
        assert!(native.stdout.is_empty(), "native reader={reader}");
        assert_eq!(
            native.stderr,
            expected_native_binary_stderr("b.docx", "DOCX document")
        );
    }

    // Explicit -f markdown from stdin (native) and compat-mode stdin without -f.
    let native_stdin = run(
        &work.0,
        &["-f", "markdown", "-t", "markdown"],
        Some(&docx_bytes),
    );
    assert_eq!(native_stdin.code, 95, "{}", native_stdin.stderr);
    assert!(native_stdin.stdout.is_empty());
    assert_eq!(
        native_stdin.stderr,
        expected_native_binary_stderr("", "DOCX document")
    );

    let compat_stdin = run(
        &work.0,
        &["--compat=pandoc", "-t", "markdown"],
        Some(&docx_bytes),
    );
    assert_eq!(compat_stdin.code, 95, "{}", compat_stdin.stderr);
    assert!(compat_stdin.stdout.is_empty());
    assert_eq!(compat_stdin.stderr, expected_binary_stderr(""));

    // --file-scope
    let scoped = run(
        &work.0,
        &["--file-scope", "a.md", "b.docx", "-t", "markdown"],
        None,
    );
    assert_eq!(scoped.code, 95, "{}", scoped.stderr);
    assert!(scoped.stdout.is_empty());
    assert_eq!(
        scoped.stderr,
        expected_native_binary_stderr("b.docx", "DOCX document")
    );

    // -d defaults file with input-files
    work.write_bytes(
        "defaults.yaml",
        b"input-files:\n  - a.md\n  - b.docx\nto: markdown\n",
    );
    let defaults = run(&work.0, &["-d", "defaults.yaml"], None);
    assert_eq!(defaults.code, 95, "{}", defaults.stderr);
    assert!(defaults.stdout.is_empty());
    assert_eq!(
        defaults.stderr,
        expected_native_binary_stderr("b.docx", "DOCX document")
    );
}

#[test]
fn deprecated_format_and_option_warnings_precede_binary_input_error() {
    let work = Work::new("deprecated-order");
    work.write_bytes("z.dat", b"PK\x03\x04\xff\xfe binary\n");
    let bin_err = expected_binary_stderr("z.dat");

    // Deprecated input format (-f markdown_github) warns before exit 95.
    let in_dep = run(
        &work.0,
        &[
            "--compat=pandoc",
            "-f",
            "markdown_github",
            "z.dat",
            "-t",
            "markdown",
        ],
        None,
    );
    assert_eq!(in_dep.code, 95, "{}", in_dep.stderr);
    assert!(in_dep.stdout.is_empty());
    assert_eq!(
        in_dep.stderr,
        format!("[WARNING] Deprecated: markdown_github. Use gfm instead.\n{bin_err}")
    );

    // Deprecated output formats (-t markdown_github, -t asciidoctor) warn before exit 95.
    for (fmt, msg) in [
        ("markdown_github", "Use gfm instead."),
        ("asciidoctor", "use asciidoc instead"),
    ] {
        let out = run(
            &work.0,
            &["--compat=pandoc", "-f", "markdown", "-t", fmt, "z.dat"],
            None,
        );
        assert_eq!(out.code, 95, "{fmt}: {}", out.stderr);
        assert_eq!(
            out.stderr,
            format!("[WARNING] Deprecated: {fmt}. {msg}\n{bin_err}")
        );
    }

    // Both -f and -t markdown_github warn only once.
    let both_same = run(
        &work.0,
        &[
            "--compat=pandoc",
            "-f",
            "markdown_github",
            "-t",
            "markdown_github",
            "z.dat",
        ],
        None,
    );
    assert_eq!(both_same.code, 95);
    assert_eq!(
        both_same.stderr,
        format!("[WARNING] Deprecated: markdown_github. Use gfm instead.\n{bin_err}")
    );

    // Order matches Pandoc 3.14: deprecated CLI option, then writer, then reader, then error.
    let ordered = run(
        &work.0,
        &[
            "--compat=pandoc",
            "-f",
            "markdown_github",
            "--self-contained",
            "-t",
            "asciidoctor",
            "z.dat",
        ],
        None,
    );
    assert_eq!(ordered.code, 95);
    assert_eq!(
        ordered.stderr,
        format!(
            "[WARNING] Deprecated: --self-contained. Use --embed-resources --standalone instead.\n\
             [WARNING] Deprecated: asciidoctor. use asciidoc instead\n\
             [WARNING] Deprecated: markdown_github. Use gfm instead.\n\
             {bin_err}"
        )
    );
}

#[test]
fn native_mode_decodes_unicode_bom_keeps_legacy_text_and_rejects_binary_formats() {
    let work = Work::new("native-binary");
    work.write_bytes("a.md", b"# A\n\ntext a\n");
    let tail = b"\x00\xff\xfe\x80 binary tail\n";
    let with_tail = |head: &[u8]| [head, tail].concat();

    // Non-text binary formats rejected in native mode with exit 95 naming file and format.
    for (file, bytes, expected_format) in [
        (
            "p.png",
            with_tail(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"),
            "PNG image",
        ),
        (
            "a.gz",
            with_tail(b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03"),
            "gzip archive",
        ),
        (
            "bin.elf",
            with_tail(b"\x7fELF\x02\x01\x01\x00"),
            "ELF executable",
        ),
        (
            "empty.zip",
            with_tail(b"PK\x05\x06\x00\x00\x00\x00"),
            "ZIP archive",
        ),
        (
            "u16_nobom.txt",
            b"#\x00 \x00H\x00i\x00\n\x00".to_vec(),
            "UTF-16LE without BOM",
        ),
        (
            "nul.txt",
            b"hello\x00world\n".to_vec(),
            "binary data (contains NUL bytes)",
        ),
    ] {
        work.write_bytes(file, &bytes);
        let out = run(&work.0, &["a.md", file, "-t", "markdown"], None);
        assert_eq!(out.code, 95, "{file}: {}", out.stderr);
        assert!(out.stdout.is_empty(), "{file}: non-empty stdout");
        assert_eq!(
            out.stderr,
            expected_native_binary_stderr(file, expected_format),
            "{file}"
        );
    }

    // UTF-16 and UTF-32 with BOM decode cleanly to UTF-8 text without NUL bytes.
    for (file, bytes) in [
        ("u16le.md", b"\xFF\xFE#\x00 \x00H\x00i\x00\n\x00".as_slice()),
        ("u16be.md", b"\xFE\xFF\x00#\x00 \x00H\x00i\x00\n".as_slice()),
        (
            "u32le.md",
            b"\xFF\xFE\x00\x00#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i\x00\x00\x00\n\x00\x00\x00"
                .as_slice(),
        ),
        (
            "u32be.md",
            b"\x00\x00\xFE\xFF\x00\x00\x00#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i\x00\x00\x00\n"
                .as_slice(),
        ),
    ] {
        work.write_bytes(file, bytes);
        let out = run(&work.0, &["a.md", file, "-t", "markdown"], None);
        assert_eq!(out.code, 0, "{file}: {}", out.stderr);
        assert!(!out.stdout.contains(&0), "{file}: NUL in stdout");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("# Hi"), "{file}: stdout={text:?}");
    }

    // 8-bit legacy text encodings still convert cleanly.
    for (file, bytes) in [
        ("latin1.md", b"Caf\xe9 na\xefve\n".as_slice()),
        ("cp1252.md", b"\x93Smart\x94 \x97 \x80 5\n".as_slice()),
        ("sjis.md", b"\x93\xfa\x96{\x8c\xea\n".as_slice()),
        ("gb18030.md", b"\xd6\xd0\xce\xc4\n".as_slice()),
        ("euckr.md", b"\xc7\xd1\xb1\xb9\xbe\xee\n".as_slice()),
        ("koi8r.md", b"\xf2\xd5\xd3\xd3\xcb\xc9\xca\n".as_slice()),
        ("big5.md", b"\xc1c\xc5\xe9\xa4\xa4\xa4\xe5\n".as_slice()),
    ] {
        work.write_bytes(file, bytes);
        let out = run(&work.0, &["a.md", file, "-t", "markdown"], None);
        assert_eq!(out.code, 0, "{file}: {}", out.stderr);
        assert!(!out.stdout.contains(&0), "{file}: NUL in stdout");
    }
}

#[test]
fn native_subcommands_reject_binary_inputs_as_text() {
    let work = Work::new("subcommands");
    work.write_bytes("a.md", b"# A\n\ntext a\n");
    generate_binary_doc(&work.0, "docx", "b.docx");
    work.write_bytes(
        "b.pdf",
        b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<<>>\nendobj\n%%EOF\n",
    );
    work.write_bytes("plain.zip", b"PK\x03\x04\x14\x00\x00\x00\x08\x00\xff\x00");
    work.write_bytes("data.csv", b"name\nAlice\n");
    work.write_bytes(
        "weavon.yaml",
        b"output-dir: book_out\nchapters: [a.md, plain.zip]\n",
    );
    work.write_bytes("src_dir/fake.md", &fs::read(work.path("b.docx")).unwrap());
    work.write_bytes("inc.md", b"# Inc\n\n!include b.docx\n");

    for (label, args) in [
        ("inspect", &["inspect", "-f", "markdown", "b.docx"][..]),
        ("inspect zip", &["inspect", "plain.zip"][..]),
        ("lint", &["lint", "-f", "markdown", "b.docx"][..]),
        ("diff", &["diff", "-f", "markdown", "a.md", "b.docx"][..]),
        (
            "audit",
            &["audit", "-f", "markdown", "b.docx", "-t", "html"][..],
        ),
        ("extract", &["extract", "-f", "markdown", "b.docx"][..]),
        ("chunk", &["chunk", "-f", "markdown", "b.docx"][..]),
        ("redact", &["redact", "-f", "markdown", "b.docx"][..]),
        (
            "merge pdf tpl",
            &[
                "merge",
                "b.pdf",
                "--data",
                "data.csv",
                "--output-dir",
                "merge_out",
            ][..],
        ),
        ("build book", &["build", "--config", "weavon.yaml"][..]),
        (
            "x_include",
            &["-f", "markdown+x_include", "inc.md", "-t", "markdown"][..],
        ),
    ] {
        let out = run(&work.0, args, None);
        assert_eq!(out.code, 95, "{label}: stderr={}", out.stderr);
        assert!(out.stdout.is_empty(), "{label}: non-empty stdout");
        assert!(
            out.stderr.contains("received binary data from "),
            "{label}: stderr={}",
            out.stderr
        );
    }

    // Directory build fails instead of writing raw binary bytes into output HTML.
    let dir_build = run(
        &work.0,
        &["build", "src_dir", "--output-dir", "dir_out"],
        None,
    );
    assert_ne!(dir_build.code, 0, "dir build should fail on binary .md");
    assert!(
        !work.path("dir_out/fake.html").exists(),
        "binary bytes must not be written to fake.html"
    );
}
