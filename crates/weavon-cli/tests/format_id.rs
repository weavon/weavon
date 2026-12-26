//! Check the CLI lists against the public format IDs and native format names.

#![allow(
    clippy::expect_used,
    reason = "a failed run of the weavon binary stops the test"
)]

use std::collections::BTreeSet;
use std::process::Command;

use weavon::{FormatId, formats};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

fn list(flag: &str) -> Vec<String> {
    let out = Command::new(WEAVON).arg(flag).output().expect("run weavon");
    assert!(out.status.success(), "{flag} failed");
    String::from_utf8(out.stdout)
        .expect("utf-8 list")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn listed_names() -> BTreeSet<String> {
    ["--list-input-formats", "--list-output-formats"]
        .into_iter()
        .flat_map(list)
        .collect()
}

#[test]
fn each_listed_name_round_trips() {
    let names = listed_names();
    assert!(!names.is_empty());
    for name in &names {
        if let Ok(id) = name.parse::<FormatId>() {
            assert_eq!(id.as_str(), name);
            assert_eq!(id.to_string(), *name);
        } else {
            let spec = formats::native_format_spec(name)
                .unwrap_or_else(|| panic!("unknown format `{name}`"));
            assert_eq!(spec.name.as_str(), name);
        }
    }
}

#[test]
fn each_variant_is_listed() {
    let names = listed_names();
    let expected: BTreeSet<_> = FormatId::ALL
        .iter()
        .copied()
        .map(FormatId::as_str)
        .chain(formats::native_reader_names().iter().copied())
        .chain(formats::native_writer_names().iter().copied())
        .collect();
    assert_eq!(
        names.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        expected
    );
}

#[test]
fn unknown_or_different_case_names_are_errors() {
    for name in ["", "nope", "HTML", "Markdown", " html", "html "] {
        assert!(name.parse::<FormatId>().is_err(), "`{name}` must not parse");
    }
}

#[test]
fn native_extensions_and_lists_agree_with_the_available_converters() {
    let inputs = list("--list-input-formats");
    let outputs = list("--list-output-formats");
    for (extension, format, writes) in [
        ("ics", "ics", false),
        ("vcf", "vcf", false),
        ("vtt", "webvtt", true),
        ("srt", "srt", true),
        ("ods", "ods", false),
        ("odp", "odp", false),
        ("fods", "fods", false),
        ("fodp", "fodp", false),
    ] {
        let path = format!("doc.{extension}");
        assert_eq!(
            weavon::formats::native_extension_format(&path),
            Some(format)
        );
        assert!(inputs.iter().any(|name| name == format), "{format}");
        assert_eq!(
            outputs.iter().any(|name| name == format),
            writes,
            "{format}"
        );
    }
}
