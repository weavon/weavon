//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

#![allow(clippy::expect_used, reason = "a test stops at a failed step")]

mod fixtures;

use weavon_plugin_kit::testing::{
    Module, canonical_outline, check_pack, convert, module, returned, run,
};
use weavon_plugin_sdk::Failure;

use fixtures::{FIXTURES, deep_openapi, deep_proto, large_openapi, wide_table};

fn apiref() -> &'static Module {
    module("weavon-plugin-apiref")
}

#[test]
fn pack_names_one_module_for_each_format() {
    let formats = ["openapi", "asyncapi", "graphql", "protobuf", "sql"];
    check_pack(
        "apiref",
        include_bytes!("../plugin.json"),
        apiref(),
        &formats,
    );
    assert_eq!(apiref().file_name, "apiref.wasm");
}

#[test]
fn module_gives_the_outline_of_each_fixture() {
    for fixture in FIXTURES {
        let outline = convert(apiref(), fixture.input.as_bytes());
        assert_eq!(outline + "\n", fixture.outline, "{}", fixture.name);
    }
}

#[test]
fn module_gives_the_status_of_each_failure() {
    let status = |input: &str| returned(apiref(), input.as_bytes());
    assert_eq!(status("Dear reader,"), Failure::UnknownFormat.status());
    assert_eq!(status("{\"openapi\": "), Failure::Malformed.status());
    assert_eq!(status(&deep_proto(100)), Failure::Limit.status());
}

#[test]
fn deepest_inputs_fit_the_call_depth_of_the_host() {
    let yaml = |depth: usize| {
        format!(
            "openapi: 3.0.0\ninfo: {{}}\nx-deep: {}{}\n",
            "[".repeat(depth),
            "]".repeat(depth)
        )
    };
    convert(apiref(), yaml(47).as_bytes());
    assert_eq!(
        returned(apiref(), yaml(48).as_bytes()),
        Failure::Limit.status()
    );
    convert(apiref(), deep_openapi(60).as_bytes());
    convert(apiref(), deep_proto(32).as_bytes());
    let quotes = format!(
        "openapi: 3.0.0\ninfo:\n  description: |\n    {} text\n",
        "> ".repeat(12)
    );
    convert(apiref(), quotes.as_bytes());
}

#[test]
fn document_of_seventy_operations_fits_the_restricted_fuel() {
    let (result, output) = run(apiref(), large_openapi(70).as_bytes());
    result.expect("the plugin succeeds");
    let outline = canonical_outline(&output);
    let operations = outline.lines().filter(|line| line.contains("#operation-"));
    assert_eq!(operations.count(), 70);
}

#[test]
fn table_of_one_thousand_columns_fits_the_restricted_fuel() {
    let (result, _) = run(apiref(), wide_table(1_000).as_bytes());
    result.expect("the plugin succeeds");
}
