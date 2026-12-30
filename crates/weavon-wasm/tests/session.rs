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
use weavon_ast::json::to_json;
use weavon_core::{CompatMode, ProgressEvent};
use weavon_wasm::api::{
    CODE_CANCELLED, CODE_CONVERT, CODE_INVALID_ARG, CODE_PANIC, CODE_TIMEOUT, MAX_REQUEST_BYTES,
    Operation, WasmOutput, copy_request, read_document, run,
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
fn a_document_for_the_host_is_the_document_that_json_output_has() {
    let request =
        json!({ "input": "!include a.md", "to": "json", "enable_include": true }).to_string();
    let session = || {
        let mut session = Session::library(100);
        session.hooks.read_file = Some(Box::new(|_, _| Ok(b"*a*".to_vec())));
        session
    };
    let document = read_document(request.as_bytes(), session()).unwrap();
    let output = run(Operation::Convert, request.as_bytes(), session());
    assert_eq!(format!("{}\n", to_json(&document)), text(&output));
    let failed = read_document(request.as_bytes(), Session::library(100)).unwrap_err();
    assert_eq!(failed.code, CODE_CONVERT);
}

#[test]
fn a_request_above_the_limits_makes_no_copy() {
    let mut session = Session::library(100);
    session.limits.limits.max_input_size = 10;
    let mut copy = |operation, request: &[u8], parts: &[(&str, &[u8])]| {
        let parts: Vec<_> = parts.iter().map(|&(n, b)| (n.to_owned(), b)).collect();
        session.parts.clear();
        let copied = copy_request(operation, request, &parts, &mut session);
        assert_eq!(
            session.parts.len(),
            copied.as_ref().map_or(0, |_| parts.len())
        );
        copied.map_err(|output| (output.code, output.message()))
    };
    let five = [0; 5].as_slice();
    let six = [0; 6].as_slice();
    let ten = [0; 10].as_slice();
    let convert = Operation::Convert;
    let two = [("input", five), ("files/a", five)];
    assert_eq!(copy(convert, b"{}", &two), Ok(b"{}".to_vec()));
    assert!(copy(convert, br#"{"max_input_bytes":9}"#, &two).is_err());
    assert!(
        copy(
            convert,
            br#"{"max_input_bytes":64}"#,
            &[("input", six), ("files/a", five)]
        )
        .is_err()
    );
    let (code, message) = copy(convert, b"{}", &[("input", five), ("files/a", six)]).unwrap_err();
    assert_eq!(code, CODE_INVALID_ARG);
    assert!(message.contains("the other files"), "{message}");
    assert!(copy(convert, b"{}", &[("files/a", [0; 11].as_slice())]).is_err());
    let documents = [("old", ten), ("new", ten), ("files/a", five)];
    assert!(copy(Operation::Diff, b"{}", &documents[..2]).is_ok());
    assert!(copy(Operation::Diff, b"{}", &documents).is_err());
    assert!(copy(convert, &vec![b' '; MAX_REQUEST_BYTES + 1], &[]).is_err());
    assert!(copy(Operation::SniffFormat, &[0; 11], &[]).is_err());
}

#[test]
fn a_cancel_and_a_deadline_have_their_own_codes() {
    let request = json!({ "input": "a", "to": "html" });
    let session = Session::library(100);
    session.cancel_token().cancel();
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

#[test]
fn conversion_budget_counts_decoded_bytes_and_respects_host_limits() {
    let request = |limit| {
        json!({
            "input": "é", "media": {"a": "YWJj"}, "to": "html", "max_input_bytes": limit,
        })
    };
    assert_eq!(text(&convert(&request(5), Session::wasm())), "<p>é</p>\n");
    for limit in [0, 4, (64 << 20) + 1] {
        let error = convert(&request(limit), Session::wasm());
        assert_eq!(error.code, CODE_INVALID_ARG);
        assert!(error.message().contains("bytes"), "{}", error.message());
    }
    let mut host = Session::library(100);
    host.limits.limits.max_input_size = 4;
    assert_eq!(convert(&request(5), host).code, CODE_INVALID_ARG);
}

#[test]
fn larger_binary_parts_need_an_explicit_conversion_budget() {
    for operation in [Operation::Convert, Operation::ConvertWithLog] {
        let with_media = |request: &[u8]| {
            let mut session = Session::wasm();
            session.parts.insert("media/a".into(), vec![0; 17 << 20]);
            run(operation, request, session)
        };
        let default = with_media(br#"{"input":"Hello","to":"html"}"#);
        assert_eq!(default.code, CODE_INVALID_ARG);
        assert!(default.message().contains("16777216 bytes"));
        let large = with_media(br#"{"input":"Hello","to":"html","max_input_bytes":67108864}"#);
        assert!(large.is_ok(), "{}", large.message());
        assert!(text(&large).contains("<p>Hello</p>"));
    }
}

#[test]
fn a_large_base64_request_needs_room_for_the_json_and_the_decoded_file() {
    let encoded = "AAAA".repeat(8 << 20);
    let request =
        |limit: &str| format!(r#"{{"input":"a","to":"html","media":{{"a":"{encoded}"}}{limit}}}"#);
    let default = weavon_wasm::api::convert(request("").as_bytes());
    assert_eq!(default.code, CODE_INVALID_ARG);
    assert!(default.message().contains("33554432 bytes"));
    let large = weavon_wasm::api::convert(request(r#","max_input_bytes":33554432"#).as_bytes());
    assert_eq!(text(&large), "<p>a</p>\n");
}

#[test]
fn output_budget_bounds_conversions_and_respects_host_limits() {
    let request = |limit| {
        json!({
            "input": "*hi*",
            "to": "html",
            "max_output_bytes": limit,
        })
    };
    let expected = "<p><em>hi</em></p>\n";
    for operation in [Operation::Convert, Operation::ConvertWithLog] {
        let ok = run(
            operation,
            request(expected.len()).to_string().as_bytes(),
            Session::wasm(),
        );
        assert!(ok.is_ok(), "{}", ok.message());
        if operation == Operation::Convert {
            assert_eq!(text(&ok), expected);
        } else {
            let body: Value = serde_json::from_slice(&ok.data).unwrap();
            assert_eq!(body["output"], expected);
        }
        let too_small = run(
            operation,
            request(expected.len() - 1).to_string().as_bytes(),
            Session::wasm(),
        );
        assert_eq!(too_small.code, CODE_CONVERT);
    }
    for limit in [0, (64 << 20) + 1] {
        let error = convert(&request(limit), Session::wasm());
        assert_eq!(error.code, CODE_INVALID_ARG);
        assert!(
            error.message().contains("max_output_bytes"),
            "{}",
            error.message()
        );
    }
    let mut host = Session::library(100);
    host.limits.limits.max_output_size = (expected.len() - 1) as u64;
    assert_eq!(convert(&request(64), host).code, CODE_CONVERT);
}

#[test]
fn larger_outputs_need_an_explicit_output_budget() {
    let body = "x".repeat(33 << 20);
    let expected_len = body.len() + 1;
    let default_req = br#"{"from":"markdown","to":"plain","max_input_bytes":67108864}"#;
    let raised_req = br#"{"from":"markdown","to":"plain","max_input_bytes":67108864,"max_output_bytes":67108864}"#;
    for operation in [Operation::Convert, Operation::ConvertWithLog] {
        let run_with = |request: &[u8]| {
            let mut session = Session::wasm();
            session
                .parts
                .insert("input".into(), body.as_bytes().to_vec());
            run(operation, request, session)
        };
        let default = run_with(default_req);
        assert_eq!(default.code, CODE_CONVERT);
        let raised = run_with(raised_req);
        assert!(raised.is_ok(), "{}", raised.message());
        if operation == Operation::Convert {
            assert_eq!(raised.data.len(), expected_len);
        } else {
            let payload: Value = serde_json::from_slice(&raised.data).unwrap();
            assert_eq!(payload["output"].as_str().unwrap().len(), expected_len);
        }
    }
    let small = convert(&json!({ "input": "*ok*", "to": "html" }), Session::wasm());
    assert_eq!(text(&small), "<p><em>ok</em></p>\n");
}
