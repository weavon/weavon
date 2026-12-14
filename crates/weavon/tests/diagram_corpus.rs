//! Checks the Mermaid corpus of `tests/diagram_corpus/`.
//!
//! Each file has one manifest entry with its provenance and expected result.
//! The test also renders each accepted diagram twice, so a corpus entry
//! proves that the output is deterministic.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/diagram_corpus")
}

#[test]
fn every_corpus_file_is_manifested_and_renders_as_expected() {
    let dir = corpus_dir();
    let text = fs::read_to_string(dir.join("manifest.json")).expect("read manifest");
    let manifest: Value = serde_json::from_str(&text).expect("valid manifest JSON");
    let entries = manifest["entries"]
        .as_array()
        .expect("manifest has an entries array")
        .clone();
    assert!(!entries.is_empty(), "the corpus is empty");
    let options = DiagramOptions::default();
    let mut listed = BTreeSet::new();
    for entry in entries {
        let file = entry["file"].as_str().expect("file");
        assert!(listed.insert(file.to_owned()), "duplicate entry {file}");
        let kind = entry["kind"].as_str().expect("kind");
        assert!(
            !entry["source"].as_str().unwrap_or_default().is_empty(),
            "{file} has no source"
        );
        assert!(
            !entry["licence"].as_str().unwrap_or_default().is_empty(),
            "{file} has no licence"
        );
        let source = fs::read_to_string(dir.join(file))
            .unwrap_or_else(|error| panic!("read {file}: {error}"));
        let result = render_diagram_svg(kind, &source, &options);
        match entry["expect"].as_str().expect("expect") {
            "ok" => {
                let svg = result.unwrap_or_else(|error| panic!("{file}: {error}"));
                assert!(svg.starts_with("<svg "), "{file}: no SVG start");
                assert!(svg.ends_with("</svg>"), "{file}: no SVG end");
                let again =
                    render_diagram_svg(kind, &source, &options).expect("second render succeeds");
                assert_eq!(svg, again, "{file}: not deterministic");
            }
            "error" => {
                let message = result.expect_err(&format!("{file}: expected an error"));
                let needle = entry["error_contains"].as_str().unwrap_or_default();
                assert!(
                    message.contains(needle),
                    "{file}: '{message}' does not contain '{needle}'"
                );
            }
            other => panic!("{file}: unknown expect '{other}'"),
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
