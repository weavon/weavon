//! End-to-end tests for the folder that a relative `pdf-css` path starts from.

#![allow(
    clippy::expect_used,
    reason = "integration test failures stop on unexpected I/O or process errors"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-pdf-css-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean old work dir");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("create work dir");
        Work(dir)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, contents).expect("write fixture file");
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: i32,
    stderr: String,
}

fn run_in(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(WEAVON)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.join(".home"))
        .env("XDG_STATE_HOME", dir.join(".state"))
        .env("LOCALAPPDATA", dir.join(".state"))
        .output()
        .expect("run weavon binary");
    Run {
        code: output.status.code().unwrap_or(-1),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
fn each_file_of_a_build_uses_the_style_sheet_in_its_own_folder() {
    let work = Work::new("pdf-css-folder");
    work.write("a.md", "# A\n");
    work.write("sub/b.md", "---\npdf-css: s.css\n---\n\n# B\n");
    work.write("sub/s.css", "@page { size: A5 }");
    let args = "build a.md sub/b.md --force --no-cache -t pdf";
    let run = run_in(&work.0, &args.split(' ').collect::<Vec<_>>());
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        !run.stderr.contains("W_PDF_CSS_UNAVAILABLE"),
        "{}",
        run.stderr
    );
    let is_a5 = |name: &str| {
        let pdf = std::fs::read(work.path(name)).expect("read the PDF");
        String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419.")
    };
    assert!(is_a5("dist/sub/b.pdf"));
    assert!(!is_a5("dist/a.pdf"));
}

#[test]
fn a_conversion_uses_the_style_sheet_beside_its_first_input() {
    let work = Work::new("pdf-css-first-input");
    work.write("inside.css", "@page { size: 310pt 400pt }");
    work.write("sub/inside.css", "@page { size: A5 }");
    work.write("a.md", "---\npdf-css: inside.css\n---\n\n# A\n");
    work.write("sub/in.md", "---\npdf-css: inside.css\n---\n\n# In\n");
    let convert = |args: &str| {
        let run = run_in(&work.0, &args.split(' ').collect::<Vec<_>>());
        assert_eq!(run.code, 0, "{args}: {}", run.stderr);
        let pdf = std::fs::read(work.path("out.pdf")).expect("read the PDF");
        let pdf = String::from_utf8_lossy(&pdf);
        let width = pdf.split("/MediaBox [0 0 ").nth(1).unwrap_or_default();
        (
            width.split(' ').next().unwrap_or_default().to_owned(),
            run.stderr,
        )
    };
    assert_eq!(convert("sub/in.md -o out.pdf").0, "419.53");
    std::fs::remove_file(work.path("inside.css")).expect("remove the style sheet");
    let (width, stderr) = convert("a.md sub/in.md -o out.pdf");
    assert_eq!(width, "612", "{stderr}");
    assert!(stderr.contains("W_PDF_CSS_UNAVAILABLE"), "{stderr}");
}
