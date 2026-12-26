//! Replays `tests/random_trees.jsonl` (`tools/mdw_tool.py trees`): random
//! trees of fixed seeds with the output and the warnings of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> in each format.
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use serde_json::Value;
use weavon_core::{Context, FormatSpec, LogMessage, WriterOptions};

const FORMATS: &[&str] = &["markdown", "gfm", "commonmark", "markua"];

fn write(doc: &weavon_ast::Pandoc, format: &str) -> (String, String) {
    let spec = FormatSpec::parse(format);
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions().unwrap();
    let writer = weavon_markdown_writer::writer(&spec.name).unwrap();
    let mut context = Context::pure();
    let output = writer.write(doc, &options, &mut context).unwrap();
    let mut text = String::from_utf8(output.into_bytes()).unwrap();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let warnings = context
        .log()
        .iter()
        .filter(|message| message.level() <= context.state.verbosity)
        .map(LogMessage::render)
        .collect();
    (text, warnings)
}

#[test]
fn the_random_trees_give_the_output_of_pandoc() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/random_trees.jsonl");
    let data = std::fs::read_to_string(path).unwrap();
    let mut failures = Vec::new();
    let mut trees = 0;
    for line in data.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let id = &case["id"];
        let doc = weavon_ast::json::from_json(case["doc"].as_str().unwrap()).unwrap();
        for format in FORMATS {
            let expected = &case["expected"][format];
            let (text, warnings) = write(&doc, format);
            if text != expected["out"].as_str().unwrap()
                || warnings != expected["err"].as_str().unwrap()
            {
                failures.push(format!("tree {id}, {format}:\n{text}{warnings}"));
            }
        }
        trees += 1;
    }
    assert_eq!(trees, 250);
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
