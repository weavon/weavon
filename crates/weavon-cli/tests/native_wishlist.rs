//! End-to-end tests of native mode and of the compat-mode guarantees
//! (ADR 28 and ADR 34).

#![allow(
    clippy::expect_used,
    reason = "a failed program start or file write stops the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(unix)]
mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

/// A private work folder with a `.git` folder, so that the search for
/// `weavon.yaml` stops in it. `Drop` removes it.
struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Work {
        let dir = std::env::temp_dir().join(format!(
            "weavon-native-wishlist-{name}-{}",
            std::process::id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("the old work folder is removed");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("the work folder is made");
        Work(dir)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(path, text).expect("the file is written");
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).expect("the file is read")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn run(&self, args: &[&str], stdin: &str) -> Run {
        self.run_with(args, stdin, |_| {})
    }

    fn run_with(&self, args: &[&str], stdin: &str, setup: impl FnOnce(&mut Command)) -> Run {
        let mut command = Command::new(WEAVON);
        command
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join(".home"))
            .env("LOCALAPPDATA", self.0.join(".home"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        setup(&mut command);
        let mut child = command.spawn().expect("weavon starts");
        let mut pipe = child.stdin.take().expect("stdin");
        let input = stdin.as_bytes().to_vec();
        let writer = std::thread::spawn(move || {
            use std::io::Write;
            let _ = pipe.write_all(&input);
        });
        let output = child.wait_with_output().expect("weavon ends");
        writer.join().expect("the input is written");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            stderr: String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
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

const PANDOC_UNKNOWN_CLEAN: &str =
    "Unknown option --clean.\nTry pandoc --help for more information.\n";

/// The three ways to select compat mode.
fn compat_runs(work: &Work, args: &[&str], stdin: &str) -> Vec<Run> {
    let mut flagged = vec!["--compat=pandoc-3.14"];
    flagged.extend_from_slice(args);
    vec![
        work.run(&flagged, stdin),
        work.run_with(args, stdin, |command| {
            command.env("WEAVON_COMPAT", "pandoc-3.14");
        }),
        #[cfg(unix)]
        work.run_with(args, stdin, |command| {
            use std::os::unix::process::CommandExt;
            command.arg0("pandoc");
        }),
    ]
}

/// Checks the start and the end of a PDF 1.7 file.
fn assert_pdf(bytes: &[u8]) {
    assert!(bytes.starts_with(b"%PDF-1.7"), "no PDF 1.7 header");
    assert!(bytes.ends_with(b"%%EOF\n"), "no end marker");
    // The engine writes a tagged PDF (PDF/UA) with compressed page content.
    let text = String::from_utf8_lossy(bytes);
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

/// Returns the PDF as text, with each compressed stream that is not an image
/// in decompressed form, so a test can find the words of the page content.
fn pdf_extracted_text(pdf: &[u8]) -> String {
    let mut ctx = weavon::Context::pure();
    let doc = weavon_pdf::read_pdf(pdf, &weavon::ReaderOptions::default(), &mut ctx)
        .expect("read generated embedded PDF");
    weavon::shared::stringify_blocks(&doc.blocks).into_string()
}

/// Runs weavon with an empty `PATH`, so that no external program can run.
fn run_without_path(work: &Work, args: &[&str]) -> std::process::Output {
    Command::new(WEAVON)
        .args(args)
        .current_dir(&work.0)
        .env_clear()
        .env("PATH", "")
        .env("HOME", work.0.join(".home"))
        .stdin(Stdio::null())
        .output()
        .expect("weavon runs")
}

/// A 2 by 2 RGB PNG file.
const PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR42mP4zwAE/xkgFAAb8gP9PpddpAAAAABJRU5ErkJggg==";

const PANDOC_BAD_ENGINE: &str = concat!(
    "Argument of --pdf-engine must be one of\n",
    "\tweasyprint\n\twkhtmltopdf\n\tpagedjs-cli\n\tprince\n\tpdflatex\n",
    "\tlualatex\n\txelatex\n\tlatexmk\n\ttectonic\n\tpdflatex-dev\n",
    "\tlualatex-dev\n\tgroff\n\tpdfroff\n\ttypst\n\tcontext\n\n",
);

/// The error of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for PDF input.
const PANDOC_PDF_INPUT: &str =
    "Unknown input format 'pdf'\nPandoc can convert to PDF, but not from PDF.\n";

/// Writes an executable JSON filter that leaves a mark file when it runs.
#[cfg(unix)]
fn write_marking_filter(work: &Work, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    work.write(name, &tool_path::sh_script("touch PWNED\ncat\n"));
    std::fs::set_permissions(work.path(name), std::fs::Permissions::from_mode(0o755))
        .expect("the filter is executable");
}

/// Runs the program and stops it after `seconds`.
#[cfg(unix)]
fn run_with_timeout(work: &Work, args: &[&str], seconds: u64) -> Option<i32> {
    let mut child = Command::new(WEAVON)
        .args(args)
        .current_dir(&work.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", work.0.join(".home"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("weavon starts");
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(seconds) {
        if let Ok(Some(status)) = child.try_wait() {
            return status.code();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

const DIAGRAMS: &str = "```mermaid\nflowchart LR\n  A[Start] --> B{Ready?}\n  B -->|yes| C((Done))\n```\n\n\
```mermaid\nsequenceDiagram\n  Alice->>Bob: Hello\n  Bob-->>Alice: Hi\n```\n\n```mermaid\nmindmap\n  root((Plan))\n```\n";

const LOCKFILE: &str = r#"{
  "entries": {
    "doi:10.1000/test": {
      "DOI": "10.1000/test",
      "author": [{"family": "Lovelace", "given": "Ada"}],
      "container-title": "Journal of Engines",
      "id": "doi:10.1000/test",
      "issued": {"date-parts": [[1843]]},
      "title": "Notes on the analytical engine",
      "type": "article-journal"
    }
  },
  "version": 1
}
"#;

/// Starts `weavon watch` in the work folder with its output piped.
fn spawn_watch(work: &Work, args: &[&str]) -> std::process::Child {
    let mut command = Command::new(WEAVON);
    command
        .arg("watch")
        .args(args)
        .current_dir(&work.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", work.0.join(".home"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().expect("weavon watch starts")
}

/// Waits for the end of a watch run and returns its exit code and its
/// standard error. A run that does not end in 60 seconds is stopped.
fn finish_watch(mut child: std::process::Child) -> (Option<i32>, String) {
    let started = std::time::Instant::now();
    let mut code = None;
    while started.elapsed() < std::time::Duration::from_secs(60) {
        if let Ok(Some(status)) = child.try_wait() {
            code = status.code();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if code.is_none() {
        let _ = child.kill();
    }
    let output = child.wait_with_output().expect("weavon watch ends");
    (code, String::from_utf8_lossy(&output.stderr).into_owned())
}

/// Waits until a file holds `text`.
fn wait_for_text(path: &Path, text: &str) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(30) {
        if std::fs::read_to_string(path).is_ok_and(|found| found.contains(text)) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

#[path = "native_wishlist/diagrams_and_charts.rs"]
mod diagrams_and_charts;
#[path = "native_wishlist/modes_and_subcommands.rs"]
mod modes_and_subcommands;
#[path = "native_wishlist/pdf.rs"]
mod pdf;
#[path = "native_wishlist/project_files.rs"]
mod project_files;
#[path = "native_wishlist/roundtrip.rs"]
mod roundtrip;
#[path = "native_wishlist/watch.rs"]
mod watch;
