//! Compare small inputs with the recorded reader output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use serde_json::Value;
use weavon_ast::json;
use weavon_core::{Context, Reader, ReaderOptions, Sources};

#[test]
fn each_input_gives_the_recorded_blocks() {
    let mut failures = Vec::new();
    let cases = include_str!("reader_cases.jsonl");
    for (index, line) in cases.lines().enumerate() {
        let case: Value = serde_json::from_str(line).unwrap();
        let format = case["format"].as_str().unwrap();
        let input = case["input"].as_str().unwrap();
        let expected = serde_json::json!({
            "pandoc-api-version": [1, 23, 1, 2],
            "meta": {},
            "blocks": case["blocks"],
        });
        let expected = json::from_json(&expected.to_string()).unwrap().blocks;
        let Some(Reader::Text(reader)) = weavon_xmlformats::reader(format) else {
            panic!("Expected a text reader for {format}.");
        };
        let options = ReaderOptions::default();
        let actual = reader
            .read(&Sources::from_text(input), &options, &mut Context::pure())
            .unwrap()
            .blocks;
        if actual != expected {
            let line = index + 1;
            failures.push(format!(
                "line {line} ({format}) {input:?}\n  expected {expected:?}\n    actual {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} cases differ\n{}",
        failures.len(),
        failures.join("\n")
    );
}
