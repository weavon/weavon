//! The callbacks, the limits and the stop conditions that a native host
//! gives to an operation.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use weavon_core::{CancelToken, CompatMode, ProgressEvent};
use weavon_wasm::api::{
    CODE_CANCELLED, CODE_CONVERT, CODE_INVALID_ARG, CODE_PANIC, CODE_TIMEOUT, Operation,
    WasmOutput, run,
};
use weavon_wasm::session::{FetchedBody, Session};
use weavon_wasm_filter::PluginLimits;

fn convert(request: &Value, session: Session) -> WasmOutput {
    run(Operation::Convert, request.to_string().as_bytes(), session)
}

fn text(output: &WasmOutput) -> &str {
    std::str::from_utf8(&output.data).unwrap()
}

#[test]
fn each_operation_has_a_name() {
    for (name, operation) in Operation::ALL {
        assert_eq!(Operation::from_name(name), Some(operation));
    }
    assert_eq!(Operation::from_name("nope"), None);
}

#[test]
fn read_file_gives_an_include_and_no_callback_gives_an_error() {
    let request = json!({ "input": "!include a.md", "to": "html", "enable_include": true });
    let mut session = Session::library(100);
    session.hooks.read_file = Some(Box::new(|path, _| match path {
        "a.md" => Ok(b"*a*".to_vec()),
        _ => Err(io::ErrorKind::NotFound.into()),
    }));
    assert_eq!(text(&convert(&request, session)), "<p><em>a</em></p>\n");
    let output = convert(&request, Session::library(100));
    assert_eq!(output.code, CODE_CONVERT);
    assert!(text(&output).contains("a.md"), "{}", text(&output));
}

#[test]
fn a_file_larger_than_the_limit_is_an_error() {
    let mut session = Session::library(100);
    session.limits.limits.max_resource_size = 4;
    session.hooks.read_file = Some(Box::new(|_, _| Ok(b"12345".to_vec())));
    let request = json!({ "input": "!include a.md", "to": "html", "enable_include": true });
    assert_eq!(convert(&request, session).code, CODE_CONVERT);
}

#[test]
fn a_fetch_callback_does_not_change_the_sandbox() {
    let settings = |fetch: bool| {
        let mut session = Session::library(256);
        if fetch {
            session.hooks.fetch = Some(Box::new(|_| Ok(FetchedBody::default())));
        }
        let context = session.context(CompatMode::Native, None, BTreeMap::new());
        (context.is_sandboxed(), PluginLimits::for_context(&context))
    };
    assert!(settings(false).0);
    assert_eq!(settings(true), settings(false));
}

#[test]
fn a_host_filter_changes_the_document_or_stops_the_conversion() {
    let request =
        json!({ "input": "one", "to": "html", "filters": [{ "type": "host", "name": "f" }] });
    let mut session = Session::library(100);
    session.hooks.filter = Some(Box::new(|index, document| {
        assert_eq!(index, 0);
        Ok(document.replace("one", "two"))
    }));
    assert_eq!(text(&convert(&request, session)), "<p>two</p>\n");
    let mut session = Session::library(100);
    session.hooks.filter = Some(Box::new(|_, _| Err("no blocks".to_owned())));
    let output = convert(&request, session);
    assert_eq!(output.code, CODE_CONVERT);
    assert!(text(&output).contains("no blocks"));
    assert_eq!(
        convert(&request, Session::library(100)).code,
        CODE_INVALID_ARG
    );
}

#[test]
fn a_panic_gives_an_internal_error() {
    let request = json!({ "input": "one", "to": "html", "filters": [{ "type": "host" }] });
    let mut session = Session::library(100);
    session.hooks.filter = Some(Box::new(|_, _| std::panic::panic_any("boom")));
    let output = convert(&request, session);
    assert_eq!(output.code, CODE_PANIC);
    assert_eq!(
        text(&output),
        r#"{"error":"Weavon stopped on an internal error: boom"}"#
    );
}

#[cfg(feature = "lua")]
#[test]
fn a_lua_filter_runs_in_the_sandbox() {
    let request = |source: &str| json!({ "input": "*one*", "to": "html", "filters": [{ "type": "lua", "name": "f.lua", "source": source }] });
    let strong = request("function Emph(e) return pandoc.Strong(e.content) end");
    let output = convert(&strong, Session::library(100));
    assert_eq!(text(&output), "<p><strong>one</strong></p>\n");
    for source in [
        "assert(io.open('Cargo.toml'))",
        "assert(os.execute('true'))",
        "require('a')",
    ] {
        let output = convert(&request(source), Session::library(100));
        assert_eq!(output.code, CODE_CONVERT, "{source}: {}", text(&output));
    }
}

#[cfg(not(feature = "lua"))]
#[test]
fn a_lua_filter_needs_the_lua_feature() {
    let request = json!({ "input": "a", "to": "html", "filters": [{ "type": "lua", "source": "return {}" }] });
    let output = convert(&request, Session::wasm());
    assert_eq!(output.code, CODE_INVALID_ARG);
    assert!(text(&output).contains("host filter"));
}

#[test]
fn a_cancel_and_a_deadline_have_their_own_codes() {
    let request = json!({ "input": "a", "to": "html" });
    let mut session = Session::library(100);
    let token = CancelToken::new();
    token.cancel();
    session.cancel_token = Some(token);
    assert_eq!(convert(&request, session).code, CODE_CANCELLED);
    let mut session = Session::library(100);
    session.deadline = Some(Instant::now());
    assert_eq!(convert(&request, session).code, CODE_TIMEOUT);
    let mut session = Session::library(100);
    session.deadline = Some(Instant::now() + Duration::from_secs(60));
    assert!(convert(&request, session).is_ok());
}

#[test]
fn progress_reports_the_stages_of_each_operation() {
    let stages = |operation: Operation, request: Value| {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut session = Session::library(100);
        let sink = Arc::clone(&seen);
        session.progress = Some(Arc::new(move |event: &ProgressEvent| {
            sink.lock().unwrap().push(event.stage.as_str());
        }));
        let output = run(operation, request.to_string().as_bytes(), session);
        assert!(output.is_ok(), "{}", text(&output));
        std::mem::take(&mut *seen.lock().unwrap())
    };
    let convert = json!({ "input": "a", "to": "html" });
    assert_eq!(stages(Operation::Convert, convert), ["read", "write"]);
    let edit = json!({ "input": "a", "from": "markdown", "old": "a", "new": "b" });
    assert_eq!(stages(Operation::Edit, edit), ["read"]);
}
