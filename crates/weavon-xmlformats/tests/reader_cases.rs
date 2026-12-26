//! Compare small inputs with the recorded reader output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use serde_json::Value;
use weavon_ast::json;
use weavon_core::{Context, Reader, ReaderOptions, Sources};

#[test]
fn each_input_gives_the_recorded_document() {
    let mut failures = Vec::new();
    let cases = include_str!("reader_cases.jsonl");
    let no_meta = serde_json::json!({});
    for (index, line) in cases.lines().enumerate() {
        let case: Value = serde_json::from_str(line).unwrap();
        let format = case["format"].as_str().unwrap();
        let input = case["input"].as_str().unwrap();
        let expected = serde_json::json!({
            "pandoc-api-version": [1, 23, 1, 2],
            "meta": case.get("meta").unwrap_or(&no_meta),
            "blocks": case["blocks"],
        });
        let expected = json::from_json(&expected.to_string()).unwrap();
        let Some(Reader::Text(reader)) = weavon_xmlformats::reader(format) else {
            panic!("Expected a text reader for {format}.");
        };
        let options = ReaderOptions::default();
        let actual = reader
            .read(&Sources::from_text(input), &options, &mut Context::pure())
            .unwrap();
        if actual.blocks != expected.blocks
            || case.get("meta").is_some() && actual.meta != expected.meta
        {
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
