// Checks a writer or a text reader against the recorded output of Pandoc. Each
// line of a `.jsonl` file is one case. The `oracle_cases` and `reader_cases`
// tests of the format crates include this file by its path.

#[allow(
    dead_code,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test includes this file for one of the two checks, and a failed step stops it"
)]
mod recorded_cases {
    use serde_json::{Value, json};
    use weavon_ast::{Pandoc, json};
    use weavon_core::{Context, Output, Reader, ReaderOptions, Sources, Writer, WriterOptions};

    /// The blocks of a case as a document, with its metadata if it has some.
    fn document(case: &Value) -> Pandoc {
        let doc = json!({
            "pandoc-api-version": [1, 23, 1, 2],
            "meta": case.get("meta").unwrap_or(&json!({})),
            "blocks": case["blocks"],
        });
        json::from_json(&doc.to_string()).unwrap()
    }

    fn check(cases: &str, difference: impl Fn(&Value, &str) -> Option<String>) {
        let mut failures = Vec::new();
        for (index, line) in cases.lines().enumerate() {
            let case: Value = serde_json::from_str(line).unwrap();
            let format = case["format"].as_str().unwrap();
            if let Some(text) = difference(&case, format) {
                failures.push(format!("line {} ({format}) {text}", index + 1));
            }
        }
        let count = failures.len();
        assert!(
            failures.is_empty(),
            "{count} cases differ\n{}",
            failures.join("\n")
        );
    }

    fn difference<T: PartialEq + std::fmt::Debug>(actual: T, expected: T) -> Option<String> {
        (actual != expected).then(|| format!("\n  expected {expected:?}\n    actual {actual:?}"))
    }

    pub(super) fn assert_writer(writer: fn(&str) -> Option<Writer>, cases: &str) {
        check(cases, |case, format| {
            let options = WriterOptions::default();
            let writer = writer(format).unwrap();
            let output = writer.write(&document(case), &options, &mut Context::pure());
            let Output::Text(actual) = output.unwrap() else {
                panic!("Expected text output.");
            };
            difference(actual.as_str(), case["expected"].as_str().unwrap())
        });
    }

    pub(super) fn assert_reader(reader: fn(&str) -> Option<Reader>, cases: &str) {
        check(cases, |case, format| {
            let Some(Reader::Text(reader)) = reader(format) else {
                panic!("Expected a text reader for {format}.");
            };
            let input = case["input"].as_str().unwrap();
            let options = ReaderOptions::default();
            let read = reader.read(&Sources::from_text(input), &options, &mut Context::pure());
            let mut actual = read.unwrap();
            if case.get("meta").is_none() {
                actual.meta = Default::default();
            }
            difference(actual, document(case)).map(|text| format!("{input:?}{text}"))
        });
    }
}
