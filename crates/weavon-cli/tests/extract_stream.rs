//! `weavon extract --stream` writes the blocks of each PDF page as JSON
//! lines, and `--overlay` draws the same blocks as boxes on an SVG page.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "pdf-edit")]
#[path = "extract_stream/book.rs"]
mod book;
#[cfg(feature = "pdf-edit")]
#[path = "extract_stream/outputs.rs"]
mod outputs;
#[cfg(feature = "pdf-edit")]
#[path = "extract_stream/pages.rs"]
mod pages;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "weavon-extract-stream-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&root).expect("make the test folder");
        Self(root)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .arg("extract")
            .args(args);
        command
    }

    fn extract(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run weavon")
    }

    #[cfg(unix)]
    fn extract_in_time(&self, args: &[&str]) -> Output {
        let mut child = self
            .command(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("start weavon");
        let start = std::time::Instant::now();
        while child.try_wait().expect("wait for weavon").is_none() {
            if start.elapsed().as_secs() > 20 {
                child.kill().expect("stop weavon");
                child.wait().expect("wait for weavon");
                panic!("{args:?} does not end");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.wait_with_output().expect("read the output")
    }

    #[cfg(unix)]
    fn refused_in_time(&self, args: &[&str]) -> String {
        Self::refusal(args, self.extract_in_time(args))
    }

    fn refused(&self, args: &[&str]) -> String {
        Self::refusal(args, self.extract(args))
    }

    fn refusal(args: &[&str], output: Output) -> String {
        let message = String::from_utf8(output.stderr).expect("UTF-8 message");
        assert_eq!(output.status.code(), Some(6), "{args:?}: {message}");
        assert!(output.stdout.is_empty(), "{args:?} writes no record");
        message
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(not(feature = "pdf-edit"))]
#[test]
fn a_program_without_pdf_edit_names_the_feature() {
    let work = Work::new();
    for args in [
        &["book.pdf", "--stream"][..],
        &["book.pdf", "--pages", "1"],
        &["book.pdf", "--pages=1"],
        &["book.pdf", "--overlay", "boxes"],
        &["--overlay=boxes", "book.pdf"],
    ] {
        let message = work.refused(args);
        assert!(message.contains("The default build has it"), "{message}");
        assert!(message.contains("cargo install weavon-cli`"), "{message}");
        assert!(message.contains("--features pdf-edit"), "{message}");
        assert!(!work.0.join("boxes").exists());
    }
}

#[cfg(unix)]
#[test]
fn a_text_output_that_is_not_a_regular_file_is_refused_at_once() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    let work = Work::new();
    let names = || {
        let mut names: Vec<String> = fs::read_dir(&work.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    fs::write(work.0.join("doc.md"), "Text.\n").unwrap();
    nix::unistd::mkfifo(&work.0.join("fifo.md"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    fs::write(work.0.join("target"), "kept").unwrap();
    symlink("target", work.0.join("live.md")).unwrap();
    symlink("elsewhere", work.0.join("dangling.md")).unwrap();
    fs::create_dir(work.0.join("folder")).unwrap();
    let before = names();
    for output in [
        "fifo.md",
        "live.md",
        "dangling.md",
        "folder",
        "folder/",
        "new/",
    ] {
        let message = work.refused_in_time(&["doc.md", "-o", output]);
        assert!(message.contains(output), "{message}");
        assert_eq!(names(), before, "{output}");
    }
    assert_eq!(fs::read(work.0.join("target")).unwrap(), b"kept");
    assert!(
        fs::read_dir(work.0.join("folder"))
            .unwrap()
            .next()
            .is_none()
    );

    let saved = work.0.join("out.md");
    fs::write(&saved, "old").unwrap();
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o640)).unwrap();
    for output in ["out.md", "new/out.md"] {
        let written = work.extract(&["doc.md", "-o", output]);
        assert!(written.status.success(), "{written:?}");
        assert_eq!(fs::read(work.0.join(output)).unwrap(), b"Text.\n");
    }
    let mode = fs::metadata(&saved).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    let mut after = before;
    after.extend(["new".to_owned(), "out.md".to_owned()]);
    after.sort();
    assert_eq!(names(), after);
}

#[cfg(unix)]
#[test]
fn a_text_output_below_a_linked_folder_or_named_dot_is_refused() {
    use std::fs;
    use std::os::unix::fs::symlink;

    let work = Work::new();
    let names = |folder: &str| {
        let mut names: Vec<String> = fs::read_dir(work.0.join(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    fs::write(work.0.join("doc.md"), "Text.\n").unwrap();
    fs::create_dir(work.0.join("real")).unwrap();
    symlink("real", work.0.join("linkdir")).unwrap();
    symlink("../real", work.0.join("real/up")).unwrap();
    let before = names("");
    let full = work.0.join("linkdir/out.md");
    for output in [
        "linkdir/out.md",
        "linkdir/newsub/out.md",
        "real/up/out.md",
        full.to_str().unwrap(),
        "newdot/.",
        "newdot2/..",
        "real/.",
        "real/..",
        ".",
        "..",
    ] {
        let message = work.refused_in_time(&["doc.md", "-o", output]);
        assert!(message.contains("-o takes"), "{output}: {message}");
        assert_eq!(names(""), before, "{output}");
        assert_eq!(names("real"), ["up"], "{output}");
    }

    let in_a_file = work.extract(&["doc.md", "-o", "doc.md/out.md"]);
    assert_eq!(in_a_file.status.code(), Some(6), "{in_a_file:?}");
    assert!(
        String::from_utf8_lossy(&in_a_file.stderr).contains("doc.md is not a folder"),
        "{in_a_file:?}"
    );
    let written = work.extract(&["doc.md", "-o", "real/new/out.md"]);
    assert!(written.status.success(), "{written:?}");
    assert_eq!(names(""), before);
    assert_eq!(names("real"), ["new", "up"]);
}
