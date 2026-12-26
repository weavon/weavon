//! `weavon build` keeps the output folder safe: fixed dates in a project with
//! no trust record, the access modes of old outputs, builds that stop, and
//! builds that run at the same time.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start or file read stops the test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-build-safety-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .current_dir(&self.0)
            .args(args)
            .env("HOME", self.0.join(".home"))
            .env("XDG_STATE_HOME", self.0.join(".state"))
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn builds(&self, args: &[&str]) {
        let run = self.run(args);
        assert_eq!(run.status.code(), Some(0), "{args:?}: {}", stderr(&run));
    }

    fn text(&self, name: &str) -> String {
        String::from_utf8(self.read(name)).unwrap()
    }

    /// Writes a book with four chapters and an HTML, EPUB, PDF and DOCX target.
    fn book(label: &str) -> Self {
        let work = Self::new(label);
        for chapter in 1..=4 {
            let text = "Lorem *ipsum* dolor.\n\n".repeat(40);
            work.write(
                &format!("c{chapter}.md"),
                &format!("# C{chapter}\n\n{text}"),
            );
        }
        work.write(
            "weavon.yaml",
            "title: B\nchapters: [c1.md, c2.md, c3.md, c4.md]\ntargets: [html, epub, pdf, docx]\n",
        );
        work
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn source_date_epoch_fixes_the_bytes_of_a_build_with_no_trust_record() {
    const DATE: &[u8] = b"/CreationDate (D:20231114221320Z)";
    let work = Work::new("epoch");
    work.write("a.md", "# A\n\ntext\n");
    work.write(
        "weavon.yaml",
        "title: B\nchapters: [a.md]\ntargets: [pdf, docx, epub, html]\n",
    );
    let has_date = |name: &str| {
        let pdf = work.read(name);
        pdf.windows(DATE.len()).any(|bytes| bytes == DATE)
    };
    work.builds(&["build", "--no-cache", "--output-dir", "one"]);
    work.builds(&["build", "--no-cache", "--output-dir", "two"]);
    assert!(has_date("one/a.pdf"));
    for name in ["a.pdf", "a.docx", "a.epub", "index.html"] {
        let one = work.read(&format!("one/{name}"));
        assert!(one == work.read(&format!("two/{name}")), "{name}");
    }

    let sandbox = [
        "build",
        "a.md",
        "--sandbox",
        "--target",
        "pdf",
        "--output-dir",
        "sandbox",
    ];
    work.builds(&sandbox);
    assert!(!has_date("sandbox/a.pdf"));
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_build_keeps_the_access_mode_of_an_output_and_refuses_a_read_only_output() {
    let book = Work::book("modes-book");
    let folder = Work::new("modes-folder");
    folder.write("docs/c1.md", "# C1\n");
    for (work, source, output, args) in [
        (&book, "c1.md", "dist/index.html", &["build"][..]),
        (&folder, "docs/c1.md", "dist/c1.html", &["build", "docs"]),
    ] {
        work.builds(args);
        let path = work.0.join(output);
        set_mode(&path, 0o600);
        work.write(source, "# C1\n\nsecond\n");
        work.builds(args);
        assert_eq!(mode(&path), 0o600, "{output}");
        assert!(work.text(output).contains("second"), "{output}");

        set_mode(&path, 0o400);
        work.write(source, "# C1\n\nthird\n");
        let refused = work.run(args);
        assert_eq!(refused.status.code(), Some(1), "{output}");
        let message = stderr(&refused);
        assert!(
            message.contains(output) && message.contains("ermission denied"),
            "{message}"
        );
        assert_eq!(mode(&path), 0o400, "{output}");
        assert!(work.text(output).contains("second"), "{output}");

        set_mode(&path, 0o600);
        work.builds(args);
        assert!(work.text(output).contains("third"), "{output}");
    }
}

#[test]
fn a_build_writes_an_output_with_a_name_near_the_limit_of_the_file_system() {
    let work = Work::new("long-name");
    let stem = "n".repeat(235);
    work.write(&format!("docs/{stem}.md"), "# A\n");
    for _ in 0..2 {
        work.builds(&["build", "docs"]);
    }
    assert!(work.text(&format!("dist/{stem}.html")).contains("A</h1>"));
}
