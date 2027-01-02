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
const WRITERS: &[&[&str]] = &[
    &["plain"],
    &["markdown"],
    &["rst"],
    &["org"],
    &["asciidoc"],
    &["djot"],
    &["typst"],
    &["textile"],
    &["bbcode"],
    &["native"],
    &["man"],
    &["markdown", "-s"],
    &["plain", "-s"],
];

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

fn convert(input: &str, writer: &[&str]) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["-f", "markdown", "-t"])
        .args(writer)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child_stdin::write(child.stdin.take().unwrap(), input.as_bytes());
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{writer:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_document_of_many_short_blocks_needs_no_layout_of_the_whole_document() {
    let input = document();
    convert(&input, &["html"]);
    let limit = peak_of_children() / 2 * 3;
    for writer in WRITERS {
        convert(&input, writer);
        let peak = peak_of_children();
        assert!(
            peak < limit,
            "{writer:?}: peak {} MiB, limit {} MiB",
            peak >> 20,
            limit >> 20
        );
    }
}
