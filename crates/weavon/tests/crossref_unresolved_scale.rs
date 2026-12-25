//! Scale test for unresolved cross-references (LIM-1024).

#![cfg(feature = "format-markdown")]
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use weavon::crossref::{CrossrefOptions, resolve_crossrefs};
use weavon::pipeline::{PipelineOptions, convert_bytes};
use weavon::{CompatMode, Context, Extension, PureHost, ReaderOptions, default_extensions};

const TARGETS: usize = 20_000;
const LIMIT: Duration = if cfg!(debug_assertions) {
    Duration::from_secs(2)
} else {
    Duration::from_millis(200)
};

/// Paragraph `i` cites `fig:m{i}` and then `fig:m{i / 2}`, so each target
/// is cited two times and the first citations come in the order 0, 1, 2.
fn document() -> String {
    let mut text = String::new();
    for i in 0..TARGETS {
        writeln!(text, "See @fig:m{i} and @fig:m{}.\n", i / 2).unwrap();
    }
    text
}

fn unresolved_ids(context: &Context) -> Vec<String> {
    context
        .diagnostics()
        .iter()
        .map(|d| {
            assert_eq!(d.code, "W_CROSSREF_UNRESOLVED");
            let rest = d.message.strip_prefix("the cross-reference @").unwrap();
            rest.strip_suffix(" has no target").unwrap().to_owned()
        })
        .collect()
}

fn expected_ids() -> Vec<String> {
    (0..TARGETS).map(|i| format!("fig:m{i}")).collect()
}

#[test]
fn twenty_thousand_unresolved_targets_resolve_in_first_seen_order() {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let mut context = Context::pure().with_compat(CompatMode::Native);
    let mut doc = read_markdown(document(), &options, &mut context);
    let start = Instant::now();
    let stats = resolve_crossrefs(&mut doc, &CrossrefOptions::default(), &mut context).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(stats.unresolved, 2 * TARGETS);
    assert_eq!(stats.resolved, 0);
    assert_eq!(unresolved_ids(&context), expected_ids());
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed < LIMIT,
            "resolving {TARGETS} unresolved targets took {elapsed:?}"
        );
    }
}

#[test]
fn twenty_thousand_unresolved_targets_convert_to_html_with_one_warning_each() {
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("markdown".into());
    let mut extensions = default_extensions("markdown");
    extensions.enable(Extension::XCrossref);
    options.reader_options.extensions = extensions;
    let mut context = Context::new(Box::new(PureHost::sandboxed()));
    let result = convert_bytes(document().as_bytes(), None, &options, &mut context).unwrap();
    let html = String::from_utf8(result.output.into_bytes()).unwrap();
    assert!(html.contains("@fig:m19999"), "{}", &html[..200]);
    assert_eq!(unresolved_ids(&context), expected_ids());
}

fn read_markdown(
    text: String,
    options: &ReaderOptions,
    context: &mut Context,
) -> weavon::ast::Pandoc {
    let reader = match weavon::formats::reader("markdown") {
        Some(weavon::Reader::Text(reader)) => Some(reader),
        _ => None,
    };
    reader
        .unwrap()
        .read(&weavon::Sources::from_text(text), options, context)
        .unwrap()
}
