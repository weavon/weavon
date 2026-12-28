//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

#![allow(clippy::expect_used, reason = "a test stops at a failed step")]

mod fixtures;

use weavon_plugin_kit::testing::{Module, check_pack, convert, module, returned};
use weavon_plugin_kit::xml::MAX_DEPTH;
use weavon_plugin_sdk::Failure;

use fixtures::{FIXTURES, deep_groups, deep_segment, large_po, large_tmx, large_xliff};

fn xliff() -> &'static Module {
    module("weavon-plugin-xliff")
}

#[test]
fn pack_names_one_module_for_each_format() {
    let formats = ["xliff", "po", "tmx"];
    check_pack("xliff", include_bytes!("../plugin.json"), xliff(), &formats);
    assert_eq!(xliff().file_name, "xliff.wasm");
}

#[test]
fn module_gives_the_outline_of_each_fixture() {
    for fixture in FIXTURES {
        let outline = convert(xliff(), fixture.input.as_bytes());
        assert_eq!(outline + "\n", fixture.outline, "{}", fixture.name);
    }
}

#[test]
fn module_gives_the_status_of_each_failure() {
    let status = |input: &str| returned(xliff(), input.as_bytes());
    assert_eq!(status("<svg/>"), Failure::UnknownFormat.status());
    assert_eq!(status("msgid \"a"), Failure::Malformed.status());
    assert_eq!(status(&deep_segment(MAX_DEPTH)), Failure::Limit.status());
}

#[test]
fn deepest_inputs_fit_the_call_depth_of_the_host() {
    convert(xliff(), deep_segment(MAX_DEPTH - 5).as_bytes());
    convert(xliff(), deep_groups(MAX_DEPTH - 5).as_bytes());
}

#[test]
fn five_hundred_segments_fit_the_restricted_fuel() {
    for input in [large_xliff(500), large_po(500), large_tmx(500)] {
        let outline = convert(xliff(), input.as_bytes());
        let rows = outline.lines().filter(|line| line.starts_with("td: "));
        assert_eq!(rows.count(), 500);
    }
}
