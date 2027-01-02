//! Each test file is a separate program, so the peak of the children of this
//! program is the peak of the largest conversion.
#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start stops the test"
)]

mod child_peak;
mod child_stdin;

use std::process::{Command, Stdio};

use child_peak::peak_of_children;

const PARAGRAPHS: usize = 60_000;
const WRITERS: &[&str] = &["html", "latex", "rst", "org", "typst", "man"];

fn document() -> String {
    let words = ["alpha", "bravo", "delta", "gamma", "kilo", "lima"];
    let mut text = String::new();
    for paragraph in 0..PARAGRAPHS {
        for word in 0..12 {
            text.push_str(words[(paragraph + word) % words.len()]);
            text.push(' ');
        }
        text.push_str("end.\n\n");
    }
    text
}

fn convert(input: &str, args: &[&str]) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["-f", "markdown", "-t"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child_stdin::write(child.stdin.take().unwrap(), input.as_bytes());
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_template_lays_out_a_large_body_in_parts() {
    let input = document();
    convert(&input, &["html"]);
    let limit = peak_of_children() * 3;
    for writer in WRITERS {
        convert(&input, &[writer, "-s"]);
        let peak = peak_of_children();
        assert!(
            peak < limit,
            "{writer} -s: peak {} MiB, limit {} MiB",
            peak >> 20,
            limit >> 20
        );
    }
}
