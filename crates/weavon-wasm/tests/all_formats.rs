//! Each format name that the module lists converts.

#![cfg(feature = "all-formats")]
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use weavon_wasm::api::{Operation, WasmOutput, formats, run};
use weavon_wasm::session::Session;

fn convert(input: &[u8], from: &str, to: &str) -> WasmOutput {
    let mut session = Session::wasm();
    session.parts.insert("input".to_owned(), input.to_vec());
    let request = json!({ "from": from, "to": to, "standalone": true });
    run(Operation::Convert, request.to_string().as_bytes(), session)
}

fn text_of(output: &WasmOutput) -> String {
    String::from_utf8_lossy(&output.data).to_ascii_lowercase()
}

#[test]
fn wasm_all_formats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let samples = std::fs::read(root.join("tests/formats/samples.json")).unwrap();
    let samples: Value = serde_json::from_slice(&samples).unwrap();
    let document = samples["document"].as_str().unwrap();
    let names: BTreeMap<String, Vec<String>> =
        serde_json::from_slice(&formats(b"{}").data).unwrap();

    let mut written = BTreeMap::new();
    for to in &names["output"] {
        let output = convert(document.as_bytes(), "markdown", to);
        let text = text_of(&output);
        assert!(output.is_ok(), "{to}: {text}");
        assert!(
            output.data.starts_with(b"PK") || text.contains("lighthouse"),
            "{to} has no text"
        );
        written.insert(to.as_str(), output.data);
    }
    for from in &names["input"] {
        let file = samples["files"][from].as_str();
        let input = match (samples["inputs"][from].as_str(), file) {
            (Some(text), _) => text.as_bytes().to_vec(),
            (None, Some(path)) => std::fs::read(root.join("../..").join(path)).unwrap(),
            (None, None) => written[from.as_str()].clone(),
        };
        let output = convert(&input, from, "json");
        let text = text_of(&output);
        assert!(output.is_ok(), "{from}: {text}");
        let expected = if file.is_some() {
            "\"str\""
        } else {
            "lighthouse"
        };
        assert!(text.contains(expected), "{from} gives no text: {text}");
    }
}
