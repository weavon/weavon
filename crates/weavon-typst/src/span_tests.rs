//! Tests of the source spans of `Context::track_source_spans`.

use weavon_ast::source::SpanTable;
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};
use weavon_testkit::spans::{assert_spans_keep_the_document, dump, span_text};

fn read(text: &str, track: bool) -> (weavon_ast::Pandoc, SpanTable) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("typst");
    let mut context = Context::pure();
    context.set_track_source_spans(track);
    let Some(Reader::Text(reader)) = crate::reader("typst") else {
        unreachable!("the typst reader")
    };
    let doc = reader
        .read(&Sources::from_text(text), &options, &mut context)
        .unwrap_or_else(|e| unreachable!("{e}"));
    (doc, context.span_table().clone())
}

const SAMPLE: &str = "#set page(width: 10cm)\n\n= Intro _é_ <intro>\n\nSome `code` and *bold* with $x^2$ at https://example.com here.\n\n- one\n- two\n\n+ first\n+ second\n\n```rust\nfn x() {}\n```\n";

#[test]
fn spans_do_not_change_the_document() {
    assert_spans_keep_the_document(&read, SAMPLE);
}

#[test]
fn markup_has_exact_spans() {
    let entries = dump(&read, SAMPLE);
    let (_, map) = read(SAMPLE, true);
    let at = |path: &[u32]| span_text(&map, SAMPLE, path);
    assert_eq!(at(&[0]), Some("= Intro _é_"), "{entries:#?}");
    assert_eq!(at(&[0, 2]), Some("_é_"), "{entries:#?}");
    // A label after a heading is an anchor paragraph of its own.
    assert_eq!(at(&[1]), Some("<intro>"), "{entries:#?}");
    assert_eq!(
        at(&[2]),
        Some("Some `code` and *bold* with $x^2$ at https://example.com here."),
        "{entries:#?}"
    );
    assert_eq!(at(&[2, 2]), Some("`code`"), "{entries:#?}");
    assert_eq!(at(&[2, 6]), Some("*bold*"), "{entries:#?}");
    assert_eq!(at(&[2, 10]), Some("$x^2$"), "{entries:#?}");
    assert_eq!(at(&[2, 14]), Some("https://example.com"), "{entries:#?}");
    assert_eq!(at(&[3]), Some("- one\n- two"), "{entries:#?}");
    assert_eq!(at(&[3, 1]), Some("- two"), "{entries:#?}");
    assert_eq!(at(&[3, 1, 0]), Some("two"), "{entries:#?}");
    assert_eq!(at(&[4]), Some("+ first\n+ second"), "{entries:#?}");
    assert_eq!(at(&[5]), Some("```rust\nfn x() {}\n```"), "{entries:#?}");
}

#[test]
fn link_calls_record_exact_spans() {
    let text = concat!(
        "= Intro <intro>\n\n",
        "See #link(\"#missing\")[Missing] and #link(\"#other\") and #link(<gone>)[Gone].\n\n",
        "#link(\"https://example.com\")[*bold* link]\n",
    );
    let entries = dump(&read, text);
    let (_, map) = read(text, true);
    let at = |path: &[u32]| span_text(&map, text, path);
    assert_eq!(
        at(&[2, 2]),
        Some("#link(\"#missing\")[Missing]"),
        "{entries:#?}"
    );
    assert_eq!(at(&[2, 6]), Some("#link(\"#other\")"), "{entries:#?}");
    assert_eq!(at(&[2, 10]), Some("#link(<gone>)[Gone]"), "{entries:#?}");
    assert_eq!(
        at(&[3]),
        Some("#link(\"https://example.com\")[*bold* link]"),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[3, 0]),
        Some("#link(\"https://example.com\")[*bold* link]"),
        "{entries:#?}"
    );
    assert_eq!(at(&[3, 0, 0]), Some("*bold*"), "{entries:#?}");
}
