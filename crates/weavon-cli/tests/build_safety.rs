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
#[cfg(unix)]
use std::time::Duration;
use std::time::Instant;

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

    fn files(&self, folder: &str) -> Vec<String> {
        fn walk(root: &Path, folder: &Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, found);
                } else {
                    let name = path.strip_prefix(root).unwrap();
                    found.push(name.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let root = self.0.join(folder);
        let mut found = Vec::new();
        walk(&root, &root, &mut found);
        found.sort_unstable();
        found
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
    assert!(has_date("sandbox/a.pdf"));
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

const BOOK_FILES: [&str; 7] = [
    ".weavon-generated",
    ".weavon-output",
    "book.docx",
    "book.epub",
    "book.pdf",
    "index.html",
    "search.json",
];

#[test]
fn a_build_that_is_killed_at_any_time_does_not_stop_the_next_build() {
    const STOPS: u32 = 24;
    std::thread::scope(|scope| {
        for lane in 0..3 {
            scope.spawn(move || {
                let work = Work::book("killed");
                let started = Instant::now();
                work.builds(&["build"]);
                let whole = started.elapsed();
                assert_eq!(work.files("dist"), BOOK_FILES);
                for stop in 0..STOPS {
                    work.write("c1.md", &format!("# C1\n\nedit {stop}\n"));
                    let mut build = work.command(&["build"]).spawn().unwrap();
                    std::thread::sleep(whole * (stop * 3 + lane) / (STOPS * 3));
                    build.kill().unwrap();
                    build.wait().unwrap();

                    work.builds(&["build"]);
                    let html = work.text("dist/index.html");
                    assert!(html.contains(&format!("edit {stop}<")));
                    assert_eq!(work.files("dist"), BOOK_FILES);
                }
            });
        }
    });
}

#[cfg(debug_assertions)]
#[test]
fn a_build_that_stops_before_or_after_a_rename_does_not_stop_the_next_build() {
    let work = Work::new("stopped");
    work.write("docs/sub/a.md", "# A\n");
    let build = ["build", "docs", "--no-cache"];
    work.builds(&build);
    for (edit, point) in [
        "WEAVON_TEST_STOP_BEFORE_RENAME",
        "WEAVON_TEST_STOP_BEFORE_HASH_LINE",
    ]
    .into_iter()
    .enumerate()
    {
        for output in ["dist/sub/a.html", "first/sub/a.html"] {
            let folder = output.split_once('/').unwrap().0;
            work.write("docs/sub/a.md", &format!("# A\n\nedit {edit}\n"));
            let args = [&build[..], &["--output-dir", folder]].concat();
            let stopped = work.command(&args).env(point, "1").output().unwrap();
            assert_eq!(stopped.status.code(), Some(70), "{}", stderr(&stopped));

            work.builds(&args);
            assert!(work.text(output).contains(&format!("edit {edit}<")));
            assert_eq!(
                work.files(folder),
                [".weavon-generated", ".weavon-output", "sub/a.html"]
            );
        }
        fs::remove_dir_all(work.0.join("first")).unwrap();
    }
}

#[test]
fn a_build_after_a_stopped_build_removes_the_temporary_files_and_no_other_file() {
    let work = Work::new("leaked");
    work.write("docs/a.md", "# A\n");
    work.write("docs/sub/b.md", "# B\n");
    work.builds(&["build", "docs"]);
    work.write("dist/.weavon-generated.pending", "a.html\nsub/b.html\n");
    work.write("dist/sub/.b.html.weavon-tmp-4711-0", "<h1");
    work.write("dist/images/.i.png.weavon-tmp-4711-12", "PNG");
    let kept = [
        "dist/.notes.tmp",
        "dist/sub/.b.html.weavon-tmp-mine",
        "dist/sub/b.weavon-tmp-4711-0",
        "dist/.git/.b.html.weavon-tmp-4711-0",
    ];
    for name in kept {
        work.write(name, "mine");
    }
    work.builds(&["build", "docs"]);
    assert_eq!(
        work.files("dist"),
        [
            ".git/.b.html.weavon-tmp-4711-0",
            ".notes.tmp",
            ".weavon-generated",
            ".weavon-output",
            "a.html",
            "sub/.b.html.weavon-tmp-mine",
            "sub/b.html",
            "sub/b.weavon-tmp-4711-0",
        ]
    );
}

#[test]
fn builds_of_one_output_folder_at_the_same_time_run_one_after_the_other() {
    let book = Work::book("parallel-book");
    let folder = Work::new("parallel-folder");
    for name in ["c1", "c2", "c3"] {
        folder.write(&format!("docs/{name}.md"), &format!("# {name}\n"));
    }
    for (work, source, output, args) in [
        (&book, "c1.md", "dist/index.html", &["build"][..]),
        (&folder, "docs/c1.md", "dist/c1.html", &["build", "docs"]),
    ] {
        for round in 0..6 {
            let builds: Vec<_> = (0..4)
                .map(|edit| {
                    work.write(source, &format!("# C1\n\nedit {round}-{edit}\n"));
                    work.command(args).spawn().unwrap()
                })
                .collect();
            for build in builds {
                let run = build.wait_with_output().unwrap();
                assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
            }
            assert!(work.text(output).contains(&format!("edit {round}-3<")));
            work.builds(args);
        }
    }
}

#[cfg(unix)]
#[test]
fn a_build_waits_for_a_running_build_and_says_so() {
    use std::io::{BufRead, BufReader, Write};

    let work = Work::new("waits");
    work.write("docs/a.md", "# A\n");
    work.write(
        "wait.lua",
        "function Pandoc(doc)
  io.open('started', 'w'):close()
  assert(io.read(1) == 'g')
end
",
    );
    let mut first = work
        .command(&["build", "docs", "--lua-filter", "wait.lua"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for(&work.0.join("started"));
    let temporary = "dist/.weavon-build-0123456789abcdef0123456789abcdef.tmp";
    work.write(temporary, "in progress");
    let mut second = work.command(&["build", "docs"]).spawn().unwrap();
    let stderr_pipe = second.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut message = String::new();
        BufReader::new(stderr_pipe).read_line(&mut message).unwrap();
        let _ = sender.send(message);
    });
    let message = receiver.recv_timeout(Duration::from_secs(60));
    let ended = second.try_wait().unwrap();
    let while_locked = fs::read(work.0.join(temporary));
    work.write("docs/a.md", "# A\n\nnewest\n");
    first.stdin.take().unwrap().write_all(b"g").unwrap();
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    reader.join().unwrap();
    let message = message.unwrap();
    assert!(ended.is_none(), "{message}");
    assert_eq!(while_locked.unwrap(), b"in progress");
    assert!(!work.0.join(temporary).exists());
    for run in [&first, &second] {
        assert_eq!(run.status.code(), Some(0), "{}", stderr(run));
    }
    assert!(
        message.contains("another build writes to 'dist'"),
        "{message}"
    );
    assert!(work.text("dist/a.html").contains("newest"));
}

/// The planner compares the identities of the output files. While a build
/// replaces them, two outputs can have the same identity for a moment.
#[cfg(unix)]
#[test]
fn a_book_build_reads_the_old_outputs_only_after_the_running_build() {
    use std::io::{BufRead, BufReader, Write};

    let work = Work::book("waits-book");
    work.write(
        "wait.lua",
        "function Pandoc(doc)
  io.open('started', 'w'):close()
  assert(io.read(1) == 'g')
end
",
    );
    work.builds(&["build"]);
    let mut first = work
        .command(&["build", "--no-cache", "--lua-filter", "wait.lua"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for(&work.0.join("started"));
    let epub = work.0.join("dist/book.epub");
    fs::remove_file(&epub).unwrap();
    fs::hard_link(work.0.join("dist/index.html"), &epub).unwrap();
    let mut second = work.command(&["build"]).spawn().unwrap();
    let mut second_stderr = BufReader::new(second.stderr.take().unwrap());
    let mut message = String::new();
    second_stderr.read_line(&mut message).unwrap();
    fs::remove_file(&epub).unwrap();
    first.stdin.take().unwrap().write_all(&[b'g'; 64]).unwrap();
    let first = first.wait_with_output().unwrap();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let status = second.wait().unwrap();
    assert!(message.contains("another build writes to '"), "{message}");
    assert_eq!(status.code(), Some(0), "{message}");
}

#[cfg(unix)]
fn wait_for(path: &Path) {
    let appeared = (0..12_000).any(|_| {
        std::thread::sleep(Duration::from_millis(5));
        path.exists()
    });
    assert!(appeared, "{} did not appear", path.display());
}

#[test]
fn a_build_that_fails_leaves_no_new_folder() {
    let work = Work::new("no-folder");
    work.write("weavon.yaml", "chapters: [a.md]\ntargets: [html]\n");
    let missing = work.run(&["build", "missing.md", "--output-dir", "new/deep"]);
    assert_eq!(missing.status.code(), Some(6), "{}", stderr(&missing));
    let book = work.run(&["build", "--output-dir", "new/deep"]);
    assert_ne!(book.status.code(), Some(0), "{}", stderr(&book));
    assert!(!work.0.join("new").exists());
}
