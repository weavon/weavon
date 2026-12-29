//! Checks how the XML reader finds the parts of an element.

use serde_json::{Value, json};
use weavon_core::{Context, Reader, ReaderOptions, Sources};

// Each case has an input and the result of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: the blocks, the
// metadata and the blocks, or the error message.
#[test]
fn parts_are_found_by_name() -> Result<(), Box<dyn std::error::Error>> {
    let Some(Reader::Text(reader)) = weavon_tail_writers::reader("xml") else {
        return Err("Missing XML reader.".into());
    };
    let cases: Vec<(String, Value)> =
        serde_json::from_str(include_str!("fixtures/xml-parts.json"))?;
    for (input, expected) in cases {
        let doc = reader.read(
            &Sources::from_text(input.as_str()),
            &ReaderOptions::default(),
            &mut Context::pure(),
        );
        let result = match doc {
            Ok(doc) => {
                let mut doc: Value = serde_json::from_str(&weavon_ast::json::to_json(&doc))?;
                let blocks = doc["blocks"].take();
                match doc["meta"].take() {
                    Value::Object(meta) if meta.is_empty() => blocks,
                    meta => json!({"meta": meta, "blocks": blocks}),
                }
            }
            Err(error) => error
                .to_string()
                .replace("Invalid XML:\n", "")
                .trim_end()
                .into(),
        };
        assert_eq!(result, expected, "{input}");
    }
    Ok(())
}
