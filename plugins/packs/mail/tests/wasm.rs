//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.
//!
//! The first test builds the module with the Cargo of the test run, into
//! the target folder of the test run.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test"
)]

mod fixtures;

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use weavon_core::byte_source::SliceSource;
use weavon_core::pack::PluginDescriptor;
use weavon_core::{CancelToken, Context, PureHost};
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_to_writer_with_context};

use fixtures::*;

const TARGET: &str = "wasm32-unknown-unknown";

fn module() -> &'static [u8] {
    static MODULE: OnceLock<Vec<u8>> = OnceLock::new();
    MODULE.get_or_init(|| {
        let exe = std::env::current_exe().expect("the test knows its path");
        let target_dir: PathBuf = exe
            .ancestors()
            .nth(3)
            .expect("target/PROFILE/deps/TEST")
            .into();
        let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = Command::new(cargo)
            .args([
                "build",
                "--release",
                "--target",
                TARGET,
                "-p",
                "weavon-plugin-mail",
            ])
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--target-dir")
            .arg(&target_dir)
            .status()
            .expect("cargo starts");
        assert!(status.success(), "the release module builds");
        let path = target_dir
            .join(TARGET)
            .join("release/weavon_plugin_mail.wasm");
        std::fs::read(path).expect("the release module exists")
    })
}

fn context() -> Context {
    Context::new(Box::new(PureHost::sandboxed()))
}

fn run(input: &[u8], context: &Context) -> (Result<u64, PluginError>, Vec<u8>) {
    let mut output = Vec::new();
    let result = run_plugin_to_writer_with_context(
        module(),
        &SliceSource(input),
        &mut output,
        &PluginLimits::restricted(),
        context,
    );
    (result.map(|stats| stats.fuel_used), output)
}

fn convert(input: &[u8]) -> String {
    let (result, output) = run(input, &context());
    let fuel = result.expect("the plugin succeeds");
    assert!(fuel < PluginLimits::restricted().max_fuel);
    canonical_outline(&output)
}

fn returned(input: &[u8]) -> i32 {
    match run(input, &context()) {
        (Err(PluginError::PluginReturned(status)), _) => status,
        (other, _) => panic!("the plugin gives a status, not {other:?}"),
    }
}

#[test]
fn msg_with_utf16_properties_and_an_attachment() {
    assert_eq!(convert(&msg()), MSG_OUTLINE);
}

#[test]
fn tnef_with_checksums_dates_and_an_attachment() {
    assert_eq!(convert(&tnef()), TNEF_OUTLINE);
}

#[test]
fn multipart_message_with_quoted_printable_and_base64() {
    assert_eq!(convert(&eml()), EML_OUTLINE);
}

#[test]
fn hostile_inputs_end_with_a_status() {
    const MALFORMED: i32 = 2;
    const LIMIT: i32 = 3;
    let file = msg();
    assert_eq!(returned(&file[..file.len() / 2]), MALFORMED);

    let mut bad_checksum = tnef();
    let subject = bad_checksum
        .windows(7)
        .position(|window| window == b"Quarter")
        .expect("the subject is in the file");
    bad_checksum[subject] = b'q';
    assert_eq!(returned(&bad_checksum), MALFORMED);

    let mut overflow = tnef();
    overflow.extend(tnef_record(1, 0x0001_8004, b"x"));
    let len = overflow.len();
    overflow[len - 7..len - 3].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(returned(&overflow), MALFORMED);

    let mut many = tnef();
    for _ in 0..=1_024 {
        many.extend(tnef_record(2, 0x0006_9002, &[0; 14]));
    }
    assert_eq!(returned(&many), LIMIT);

    assert_eq!(returned(&msg_with(1_025)), LIMIT);
}

#[test]
fn html_body_with_unclosed_tags_stays_inside_the_fuel() {
    let message = format!(
        "Subject: Tags\nContent-Type: text/html\n\n{}",
        "<a".repeat(20_000)
    );
    let (result, _) = run(message.as_bytes(), &context());
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn cancelled_run_stops_before_output() {
    let mut context = context();
    let token = CancelToken::new();
    token.cancel();
    context.set_cancel_token(Some(token));
    let (result, output) = run(&msg(), &context);
    assert!(
        matches!(
            result,
            Err(PluginError::Interrupted(weavon_core::Error::Cancelled))
        ),
        "{result:?}"
    );
    assert!(output.is_empty());
}

#[test]
fn descriptor_names_each_format() {
    let descriptor =
        PluginDescriptor::parse(include_bytes!("../plugin.json")).expect("plugin.json parses");
    let names: Vec<&str> = descriptor
        .formats()
        .iter()
        .map(|format| format.name())
        .collect();
    assert_eq!(names, ["msg", "tnef", "eml", "mbox", "maildir"]);
    for extension in ["msg", "tnef", "eml", "mbox", "mbx"] {
        assert_eq!(
            descriptor.module_for_extension(extension),
            Some("mail.wasm")
        );
    }
}
