//! `weavon redact` never writes over the file that it reads.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-redact-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("in.md"), SOURCE).unwrap();
        Work(dir)
    }

    fn redact(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .arg("redact")
            .args(args)
            .output()
            .unwrap()
    }

    fn assert_refused(&self, input: &str, output: &str, more: &[&str]) {
        let args = [&[input, "-o", output], more].concat();
        let out = self.redact(&args);
        assert_eq!(out.status.code(), Some(6), "{args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().trim_end(),
            "The output would replace the input.",
            "{args:?}"
        );
        assert_eq!(fs::read_to_string(self.0.join("in.md")).unwrap(), SOURCE);
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str = "Write to jane@example.org now.\n";

#[test]
fn an_output_that_names_the_input_is_refused() {
    let work = Work::new("same");
    let full = work.0.join("in.md");
    for output in ["in.md", "./in.md", "sub/../in.md", full.to_str().unwrap()] {
        work.assert_refused("in.md", output, &[]);
        work.assert_refused("in.md", output, &["--verify"]);
    }
}

#[cfg(unix)]
#[test]
fn an_output_that_reaches_the_input_through_a_link_is_refused() {
    let work = Work::new("link");
    std::os::unix::fs::symlink("in.md", work.0.join("link.md")).unwrap();
    std::os::unix::fs::symlink("..", work.0.join("sub/up")).unwrap();
    fs::hard_link(work.0.join("in.md"), work.0.join("hard.md")).unwrap();
    for output in ["link.md", "sub/up/in.md", "hard.md"] {
        work.assert_refused("in.md", output, &[]);
    }
    work.assert_refused("link.md", "in.md", &[]);
}

#[test]
fn another_output_and_standard_output_hold_the_redacted_text() {
    let work = Work::new("other");
    let out = work.redact(&["in.md", "-o", "out.md"]);
    assert!(out.status.success(), "{out:?}");
    let written = fs::read_to_string(work.0.join("out.md")).unwrap();
    assert!(!written.contains("jane@example.org"), "{written}");
    let out = work.redact(&["in.md", "-o", "-"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), written);
    assert_eq!(fs::read_to_string(work.0.join("in.md")).unwrap(), SOURCE);
}
