//! Checks the Mermaid corpus of `tests/diagram_corpus/`.
//!
//! Each file has one manifest entry with its provenance and expected result.
//! The test also renders each accepted diagram twice, so a corpus entry
//! proves that the output is deterministic.

mod support;

use std::collections::BTreeSet;
use std::fs;

use support::corpus::{self, Expect};
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

#[test]
fn every_corpus_file_is_manifested_and_renders_as_expected() {
    let dir = corpus::corpus_dir();
    let entries = corpus::entries();
    assert!(!entries.is_empty(), "the corpus is empty");
    let options = DiagramOptions::default();
    let mut listed = BTreeSet::new();
    for entry in entries {
        assert!(
            listed.insert(entry.file.clone()),
            "duplicate entry {}",
            entry.file
        );
        assert!(!entry.source.is_empty(), "{} has no source", entry.file);
        assert!(!entry.licence.is_empty(), "{} has no licence", entry.file);
        let source = corpus::source(&entry);
        let result = render_diagram_svg(&entry.kind, &source, &options);
        match entry.expect {
            Expect::Ok => {
                let svg = result.unwrap_or_else(|error| panic!("{}: {error}", entry.file));
                assert!(svg.starts_with("<svg "), "{}: no SVG start", entry.file);
                assert!(svg.ends_with("</svg>"), "{}: no SVG end", entry.file);
                let again = render_diagram_svg(&entry.kind, &source, &options)
                    .expect("second render succeeds");
                assert_eq!(svg, again, "{}: not deterministic", entry.file);
            }
            Expect::Error => {
                let message = result.expect_err(&format!("{}: expected an error", entry.file));
                assert!(
                    message.contains(&entry.error_contains),
                    "{}: '{message}' does not contain '{}'",
                    entry.file,
                    entry.error_contains
                );
            }
        }
    }
    let on_disk: BTreeSet<String> = fs::read_dir(&dir)
        .expect("read corpus dir")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".mmd"))
        .collect();
    assert_eq!(listed, on_disk, "the manifest and the corpus files differ");
}
