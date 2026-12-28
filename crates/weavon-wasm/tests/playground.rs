//! The choices of `site/playground.html` work with the module.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::path::Path;

use serde_json::{Value, json};
use weavon_wasm::api::{self, Operation, WasmOutput};
use weavon_wasm::session::Session;

fn repository_file(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap()
}

fn choices(id: &str) -> Vec<String> {
    let page = repository_file("site/playground.html");
    let (_, list) = page.split_once(&format!("<select id=\"{id}\"")).unwrap();
    let (list, _) = list.split_once("</select>").unwrap();
    let values: Vec<String> = list
        .split("<option value=\"")
        .skip(1)
        .map(|option| option.split_once('"').unwrap().0.to_owned())
        .collect();
    assert_eq!(values.len(), list.matches("<option").count(), "{id}");
    assert!(!values.is_empty(), "{id}");
    values
}

fn in_this_build(choice: &String) -> bool {
    cfg!(feature = "pdf") || choice != "pdf"
}

fn format_names(side: &str) -> Vec<String> {
    let names: Value = serde_json::from_slice(&api::formats(b"{}").data).unwrap();
    serde_json::from_value(names[side].clone()).unwrap()
}

fn sample() -> String {
    let samples = repository_file("crates/weavon-wasm/tests/formats/samples.json");
    let samples: Value = serde_json::from_str(&samples).unwrap();
    samples["document"].as_str().unwrap().to_owned()
}

fn call(operation: fn(&[u8]) -> WasmOutput, request: &Value) -> Vec<u8> {
    let output = operation(request.to_string().as_bytes());
    assert!(output.is_ok(), "{request}: {}", output.message());
    output.data
}

fn has_text(data: &[u8]) -> bool {
    String::from_utf8_lossy(data)
        .to_ascii_lowercase()
        .contains("lighthouse")
}

#[test]
fn each_output_choice_is_a_format_that_converts() {
    let formats = format_names("output");
    for choice in choices("pg-to").iter().filter(|c| in_this_build(c)) {
        let mut request = json!({ "input": sample(), "from": "markdown", "to": choice });
        if choice == "html-svg" {
            request["to"] = json!("html");
            request["math"] = json!("svg");
        }
        let format = request["to"].as_str().unwrap();
        assert!(formats.iter().any(|name| name == format), "{choice}");
        let data = call(api::convert, &request);
        assert!(data.starts_with(b"%PDF-") || has_text(&data), "{choice}");
        assert!(
            choice != "html-svg" || String::from_utf8_lossy(&data).contains("<svg"),
            "{choice} has no SVG math"
        );
    }
}

#[test]
fn each_input_choice_is_a_format_that_converts() {
    let formats = format_names("input");
    for choice in choices("pg-from").iter().filter(|c| in_this_build(c)) {
        let detected = choice == "auto";
        let format = if detected { "html" } else { choice };
        assert!(formats.iter().any(|name| name == format), "{choice}");
        let written = call(
            api::convert,
            &json!({ "input": sample(), "from": "markdown", "to": format }),
        );
        let mut session = Session::wasm();
        session.parts.insert("input".to_owned(), written);
        let request = if detected {
            json!({ "to": "json" })
        } else {
            json!({ "from": choice, "to": "json" })
        };
        let output = api::run(Operation::Convert, request.to_string().as_bytes(), session);
        assert!(output.is_ok(), "{choice}: {}", output.message());
        assert!(has_text(&output.data), "{choice} gives no text");
    }
}

#[test]
fn each_diff_and_lint_choice_works() {
    for choice in choices("pg-diff-to").iter().filter(|c| in_this_build(c)) {
        let request = json!({ "old": "a lamp\n", "new": "a lighthouse\n", "to": choice });
        assert!(!call(api::diff, &request).is_empty(), "{choice}");
    }
    for choice in choices("pg-lint-format") {
        let request = json!({ "input": "![](a.png)\n", "format": choice });
        assert!(!call(api::lint, &request).is_empty(), "{choice}");
    }
}
