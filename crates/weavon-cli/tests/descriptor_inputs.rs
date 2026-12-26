//! Inputs that name an open descriptor, such as `/dev/stdin`.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start or file read stops the test"
)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const TEXT: &str = "# Title\n\nThe text of the file.\n";

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-descriptor-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), TEXT).unwrap();
        Self(dir)
    }

    /// Runs a shell command in which `$W` is the program.
    fn sh(&self, command: &str) -> Output {
        Command::new("sh")
            .args(["-c", command])
            .env("W", env!("CARGO_BIN_EXE_weavon"))
            .env_remove("WEAVON_COMPAT")
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn stdout(&self, command: &str) -> String {
        let output = self.sh(command);
        assert!(output.status.success(), "{command}: {}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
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
fn a_descriptor_of_a_file_gives_the_output_of_the_file() {
    let work = Work::new("file");
    let html = work.stdout("\"$W\" --no-config a.md -t html");
    assert!(html.contains("The text of the file."), "{html}");
    for command in [
        "\"$W\" --no-config - -t html < a.md",
        "\"$W\" --no-config /dev/stdin -t html < a.md",
        "\"$W\" --no-config /dev/fd/0 -t html < a.md",
        "\"$W\" --no-config /dev/fd/3 -t html 3< a.md",
        "\"$W\" --no-config -f markdown /dev/stdin -t html < a.md",
        "cat a.md | \"$W\" --no-config /dev/stdin -t html",
        "\"$W\" --compat=pandoc /dev/stdin -t html < a.md",
    ] {
        assert_eq!(work.stdout(command), html, "{command}");
    }
    work.stdout("\"$W\" --no-config a.md -o a.docx");
    let from_docx = work.stdout("\"$W\" --no-config /dev/stdin -t plain < a.docx");
    assert!(from_docx.contains("The text of the file."), "{from_docx}");
}

#[test]
fn a_descriptor_and_a_second_file_give_the_text_of_both() {
    let work = Work::new("two");
    fs::write(work.0.join("notes"), "The text of the notes.\n").unwrap();
    let html = work.stdout("\"$W\" --no-config /dev/stdin notes -t html < a.md");
    assert!(
        html.contains("The text of the file.") && html.contains("The text of the notes."),
        "{html}"
    );
}

/// The notebook reader reads the input again for an output of a second format.
const NOTEBOOK: &str = r#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["The text of the notebook."]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#;

#[test]
fn each_output_gets_the_text_of_a_descriptor() {
    let work = Work::new("outputs");
    fs::write(work.0.join("n.ipynb"), NOTEBOOK).unwrap();
    work.stdout("\"$W\" --no-config /dev/stdin -o a.html -o a.tex -o a.rst < a.md");
    work.stdout("\"$W\" --no-config -f ipynb /dev/stdin -o n.html -o n.tex -o n.rst < n.ipynb");
    for (stem, text) in [
        ("a", "The text of the file."),
        ("n", "The text of the notebook."),
    ] {
        for extension in ["html", "tex", "rst"] {
            let name = format!("{stem}.{extension}");
            let output = fs::read_to_string(work.0.join(&name)).unwrap();
            assert!(output.contains(text), "{name}: {output}");
        }
    }
}

#[test]
fn a_pipe_that_a_second_output_must_read_again_is_an_error() {
    let work = Work::new("pipe");
    fs::write(work.0.join("n.ipynb"), NOTEBOOK).unwrap();
    let run = work.sh("cat n.ipynb | \"$W\" --no-config -f ipynb /dev/stdin -o n.html -o n.tex");
    assert_eq!(run.status.code(), Some(6), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("Give the input as a file."),
        "{}",
        stderr(&run)
    );
    assert!(!work.0.join("n.html").exists() && !work.0.join("n.tex").exists());
}
