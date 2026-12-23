//! Compare small documents with the recorded output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use serde_json::Value;
use weavon_ast::json;
use weavon_core::{Context, Output, WriterOptions};
use weavon_templates::Template;

#[test]
fn each_case_matches_the_recorded_output() {
    let mut failures = Vec::new();
    let cases = include_str!("oracle_cases.jsonl");
    for (index, line) in cases.lines().enumerate() {
        let case: Value = serde_json::from_str(line).unwrap();
        let format = case["format"].as_str().unwrap();
        let meta = case.get("meta").cloned().unwrap_or_default();
        let doc = serde_json::json!({
            "pandoc-api-version": [1, 23, 1, 2],
            "meta": if meta.is_null() { serde_json::json!({}) } else { meta },
            "blocks": case["blocks"],
        });
        let doc = json::from_json(&doc.to_string()).unwrap();
        let mut options = WriterOptions::default();
        options.list_tables = case["options"]["list_tables"] == true;
        options.reference_links = case["options"]["reference_links"] == true;
        if let Some(columns) = case["options"]["columns"].as_i64() {
            options.columns = columns;
        }
        if let Some(text) = case["template"].as_str() {
            let template = Template::compile::<()>(format, text, 64, &mut |_| Err(()));
            options.template = Some(template.unwrap());
        }
        let writer = weavon_rst::writer(format).unwrap();
        let output = writer.write(&doc, &options, &mut Context::pure()).unwrap();
        let Output::Text(actual) = output else {
            panic!("Expected text output.");
        };
        let expected = case["expected"].as_str().unwrap();
        if actual != expected {
            let line = index + 1;
            failures.push(format!(
                "line {line} ({format})\n  expected {expected:?}\n    actual {actual:?}"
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
