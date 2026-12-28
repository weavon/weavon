//! Tests of the warning for input files whose extensions name different
//! formats when no `-f` names the input format.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const WARNING: &str = "W_MIXED_INPUT_FORMATS";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-mixed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.md"), "# Notes\n\nSome *text*.\n").unwrap();
        fs::write(dir.join("more.md"), "More *text*.\n").unwrap();
        fs::write(dir.join("extra.html"), "<p>Extra <b>bold</b></p>\n").unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .args(["-t", "plain"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result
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
fn native_mode_warns_when_input_extensions_name_different_formats() {
    let work = Work::new("warns");
    let shown = stderr(&work.run(&["notes.md", "extra.html"]));
    assert!(shown.contains(WARNING), "{shown}");
    assert!(shown.contains("as markdown"), "{shown}");
    assert!(shown.contains("names html"), "{shown}");
    assert!(shown.contains("-f FORMAT"), "{shown}");
    assert!(shown.contains("weavon build"), "{shown}");

    let json = stderr(&work.run(&["--diagnostics=json", "notes.md", "extra.html"]));
    let records: serde_json::Value = serde_json::from_str(json.trim()).unwrap();
    assert_eq!(records[0]["code"], WARNING, "{json}");
    assert_eq!(records[0]["severity"], "warning", "{json}");

    assert_eq!(
        stderr(&work.run(&["--quiet", "notes.md", "extra.html"])),
        ""
    );
}

#[test]
fn an_explicit_format_or_one_format_gives_no_warning() {
    let work = Work::new("silent");
    for args in [
        &["-f", "markdown", "notes.md", "extra.html"][..],
        &["--from=html", "notes.md", "extra.html"],
        &["notes.md", "more.md"],
    ] {
        assert_eq!(stderr(&work.run(args)), "", "{args:?}");
    }
}

#[test]
fn compat_mode_reads_mixed_inputs_as_pandoc_does_with_no_warning() {
    let work = Work::new("compat");
    let compat = work.run(&["--compat=pandoc", "notes.md", "extra.html"]);
    assert_eq!(stderr(&compat), "");
    let markdown = work.run(&["-f", "markdown", "notes.md", "extra.html"]);
    assert_eq!(compat.stdout, markdown.stdout);
}
