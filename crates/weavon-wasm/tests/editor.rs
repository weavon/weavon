//! Binary editor protocol tests through the public session API.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use weavon_wasm::api::{self, CODE_INVALID_ARG, Operation, WasmOutput};
use weavon_wasm::session::Session;

fn send(bytes: &[u8], action: Value) -> WasmOutput {
    let mut session = Session::wasm();
    session.parts.insert("input".into(), bytes.to_vec());
    api::run(Operation::Edit, action.to_string().as_bytes(), session)
}

fn decode(result: &WasmOutput) -> (Value, &[u8]) {
    assert!(result.is_ok(), "{}", String::from_utf8_lossy(&result.data));
    let data = &result.data;
    let header = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    let body = u64::from_le_bytes(data[4..12].try_into().unwrap());
    assert!((1..=4096).contains(&header));
    assert_eq!(data.len() as u64, 12 + header as u64 + body);
    (
        serde_json::from_slice(&data[12..12 + header]).unwrap(),
        &data[12 + header..],
    )
}

#[test]
fn addresses_are_bound_to_the_revision_and_source() {
    let bytes = b"# Notes\n\nOne\n\nTwo\n";
    let mut request =
        json!({"protocol":"editor.v1","source":"a.md","from":"markdown","action":"open"});
    let opened = send(bytes, request.clone());
    let (header, view) = decode(&opened);
    let rows: Value = serde_json::from_slice(view).unwrap();
    assert_eq!(rows[1]["address"], "a.md#b2");
    request["action"] = json!("apply");
    request["address"] = rows[1]["address"].clone();
    request["new"] = json!("First\n\nExtra");
    request["expect_sha256"] = header["revision"].clone();
    let result = send(bytes, request.clone());
    let (header, edited) = decode(&result);
    assert_eq!(edited, b"# Notes\n\nFirst\n\nExtra\n\nTwo\n");
    assert_eq!(header["receipt"]["moves"][0]["new"], "a.md#b4");
    assert_eq!(header["formula_deltas"], json!([]));
    assert!(header.get("output_base64").is_none());
    assert_eq!(send(edited, request.clone()).code, CODE_INVALID_ARG);
    request["address"] = json!("other.md#b2");
    assert_eq!(send(bytes, request.clone()).code, CODE_INVALID_ARG);
    request["protocol"] = json!("editor.v2");
    assert_eq!(send(bytes, request).code, CODE_INVALID_ARG);
}

#[test]
fn negotiated_edits_require_binary_input_and_charge_the_prefix() {
    let request = json!({"protocol":"editor.v1","action":"open","source":"f.txt","from":"plain"});
    assert_eq!(
        api::edit(request.to_string().as_bytes()).code,
        CODE_INVALID_ARG
    );
    let input = b"one\r\ntwo";
    let opened = send(input, request.clone());
    let (header, _) = decode(&opened);
    let mut session = Session::wasm();
    session.limits.limits.max_output_size = opened.data.len() as u64 - 1;
    session.parts.insert("input".into(), input.to_vec());
    assert_eq!(
        api::run(Operation::Edit, request.to_string().as_bytes(), session).code,
        CODE_INVALID_ARG
    );
    let edited = send(
        input,
        json!({"protocol":"editor.v1","action":"apply","source":"f.txt","from":"plain",
        "expect_sha256":header["revision"],"address":"f.txt#b2","new":"second"}),
    );
    assert_eq!(decode(&edited).1, b"one\r\nsecond");
    let legacy = send(
        b"one",
        json!({"from":"markdown","old":"one","new":"second"}),
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&legacy.data).unwrap()["output"],
        "second"
    );
}

#[test]
fn plain_addresses_escape_the_source_and_follow_inserted_lines() {
    let input = b"one\ntwo";
    let opened = send(
        input,
        json!({"protocol":"editor.v1","action":"open","source":"a#b.txt","from":"plain"}),
    );
    let (header, view) = decode(&opened);
    let rows: Value = serde_json::from_slice(view).unwrap();
    assert_eq!(rows[0]["address"], "a%23b.txt#b1");
    let result = send(
        input,
        json!({"protocol":"editor.v1","action":"apply","source":"a#b.txt","from":"plain",
        "expect_sha256":header["revision"],"address":rows[0]["address"],"new":"one\nmore"}),
    );
    let (header, edited) = decode(&result);
    assert_eq!(edited, b"one\nmore\ntwo");
    assert_eq!(header["receipt"]["moves"][0]["new"], "a%23b.txt#b3");
}
