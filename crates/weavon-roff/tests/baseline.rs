//! Baseline conversion tests.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::path::Path;

use serde_json::Value;
use weavon_ast::{PANDOC_API_VERSION, Pandoc, json};
use weavon_core::{
    Context, FormatSpec, Output, Reader, ReaderOptions, Sources, Verbosity, WriterOptions,
};
use weavon_roff::{reader, writer};

fn decode_expected_ast(text: &str) -> Pandoc {
    if let Ok(doc) = json::from_json(text) {
        return doc;
    }
    let mut value: Value = serde_json::from_str(text).unwrap();
    value["pandoc-api-version"] = serde_json::json!(PANDOC_API_VERSION);
    json::from_json(&value.to_string()).unwrap()
}

fn expected(category: &str, suite: &str) -> Value {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/expected");
    let text =
        std::fs::read_to_string(directory.join(category).join(format!("{suite}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn warnings(context: &Context) -> String {
    context
        .log()
        .iter()
        .filter(|message| message.level() <= Verbosity::default())
        .map(weavon_core::LogMessage::render)
        .collect()
}

fn check_reader(format: &str, case: &str, input: &str) {
    let Reader::Text(read) = reader(format).unwrap() else {
        panic!("Expected a text reader.");
    };
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().unwrap();
    let mut context = Context::pure();
    let doc = read
        .read(&Sources::from_text(input), &options, &mut context)
        .unwrap();
    let expected_doc = expected("reader-baseline", format);
    let recorded = &expected_doc["units"][format!("{case}#read")];
    let expected_output = recorded["stdout"].as_str().unwrap();
    assert_eq!(doc, decode_expected_ast(expected_output));
    assert_eq!(recorded["exit"], 0);
    assert_eq!(recorded["stderr"], warnings(&context));
}

fn check_writer(category: &str, suite: &str, format: &str) {
    let expected_doc = expected(category, suite);
    let units = expected_doc["units"].as_object().unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (id, recorded) in units {
        let Some((case, target)) = id.split_once("#write:") else {
            continue;
        };
        let spec = FormatSpec::parse(target);
        if spec.name != format {
            continue;
        }
        let ast = units[&format!("{case}#read")]["stdout"].as_str().unwrap();
        let doc = decode_expected_ast(ast);
        let mut options = WriterOptions::default();
        options.extensions = spec.extensions().unwrap();
        let mut context = Context::pure();
        let Output::Text(mut actual) = writer(format)
            .unwrap()
            .write(&doc, &options, &mut context)
            .unwrap()
        else {
            panic!("Expected text output.");
        };
        if options.template.is_none() && !actual.ends_with('\n') {
            actual.push('\n');
        }
        let expected_output = recorded["stdout"].as_str().unwrap();
        assert_eq!(recorded["exit"], 0, "{id}");
        assert_eq!(recorded["stderr"], warnings(&context), "{id}");
        let end_to_end = &units[&format!("{case}#e2e:{target}")];
        assert_eq!(recorded["stdout"], end_to_end["stdout"], "{id}");
        assert_eq!(recorded["exit"], end_to_end["exit"], "{id}");
        assert_eq!(recorded["stderr"], end_to_end["stderr"], "{id}");
        if actual != expected_output {
            failures.push(format!(
                "{suite}/{id}
EXPECTED {expected_output:?}
ACTUAL   {actual:?}"
            ));
        }
        checked += 1;
    }
    assert!(checked > 0, "{suite}/{format}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn write_man() {
    check_writer("writer-baseline", "roff", "man");
}

#[test]
fn write_ms() {
    check_writer("writer-baseline", "roff", "ms");
}

#[test]
fn read_man_escapes() {
    check_reader(
        "man",
        "escapes",
        r#"Read 7\(de, allow \(+-2 units, and enter \e to quit.
"#,
    );
}
