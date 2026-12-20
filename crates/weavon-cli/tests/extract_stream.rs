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

    #[cfg(all(unix, feature = "pdf-edit"))]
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

    #[cfg(all(unix, feature = "pdf-edit"))]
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
        assert!(message.contains("--features pdf-edit"), "{message}");
        assert!(!work.0.join("boxes").exists());
    }
}
