//! Tests of the source spans of `Context::track_source_spans`.

use weavon_ast::source::{NodeKind, NodePath, SpanTable};
use weavon_core::{Context, ReaderOptions, default_extensions};
use weavon_testkit::spans::{assert_spans_keep_the_document, dump, span_text};

fn read(text: &str, track: bool) -> (weavon_ast::Pandoc, SpanTable) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let mut context = Context::pure();
    context.set_track_source_spans(track);
    let doc = crate::read_markdown(text, "", &options, &mut context)
        .unwrap_or_else(|e| unreachable!("{e}"));
    (doc, context.span_table().clone())
}

const SAMPLE: &str = "---\ntitle: T\n---\n\n# Title *em* {#top}\n\nSome `code` and [a link](#top) with $x^2$.\n\n- one\n- two **bold**\n\n  second para\n\n> quote [ref]\n> more\n\n::: note\nInside.\n:::\n\n```rust\nfn x() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nTerm\n:   Definition.\n\n![cap](img.png)\n\n[ref]: http://example.com\n";

#[test]
fn spans_do_not_change_the_document() {
    assert_spans_keep_the_document(&read, SAMPLE);
}

#[test]
fn blocks_have_exact_spans() {
    let entries = dump(&read, SAMPLE);
    let (doc, map) = read(SAMPLE, true);
    let at = |path: &[u32]| span_text(&map, SAMPLE, path);
    assert_eq!(at(&[0]), Some("# Title *em* {#top}"), "{entries:#?}");
    assert_eq!(
        at(&[1]),
        Some("Some `code` and [a link](#top) with $x^2$."),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[2]),
        Some("- one\n- two **bold**\n\n  second para"),
        "{entries:#?}"
    );
    assert_eq!(at(&[2, 1, 1]), Some("second para"), "{entries:#?}");
    assert_eq!(at(&[3]), Some("> quote [ref]\n> more"), "{entries:#?}");
    assert_eq!(at(&[3, 0]), Some("quote [ref]\n> more"), "{entries:#?}");
    assert_eq!(at(&[4]), Some("::: note\nInside.\n:::"), "{entries:#?}");
    assert_eq!(at(&[4, 0]), Some("Inside."), "{entries:#?}");
    assert_eq!(at(&[5]), Some("```rust\nfn x() {}\n```"), "{entries:#?}");
    assert_eq!(
        at(&[6]),
        Some("| a | b |\n|---|---|\n| 1 | 2 |"),
        "{entries:#?}"
    );
    assert_eq!(at(&[7]), Some("Term\n:   Definition."), "{entries:#?}");
    assert_eq!(at(&[8]), Some("![cap](img.png)"), "{entries:#?}");
    assert!(matches!(
        doc.blocks.get(8),
        Some(weavon_ast::Block::Figure(_))
    ));
}

#[test]
fn inlines_have_exact_spans() {
    let entries = dump(&read, SAMPLE);
    let (_, map) = read(SAMPLE, true);
    let at = |path: &[u32]| span_text(&map, SAMPLE, path);
    assert_eq!(at(&[0, 2]), Some("*em*"), "{entries:#?}");
    assert_eq!(at(&[1, 2]), Some("`code`"), "{entries:#?}");
    assert_eq!(at(&[1, 6]), Some("[a link](#top)"), "{entries:#?}");
    assert_eq!(at(&[1, 10]), Some("$x^2$"), "{entries:#?}");
    assert_eq!(at(&[2, 1, 0, 2]), Some("**bold**"), "{entries:#?}");
    assert_eq!(at(&[3, 0, 2]), Some("[ref]"), "{entries:#?}");
    assert_eq!(
        map.entry(&NodePath::from_indices([1, 6])).map(|e| e.kind),
        Some(NodeKind::Link)
    );
}

#[test]
fn spans_handle_multibyte_text_tabs_and_crlf() {
    let text = "Çà `ü` [ℓ](u) 😀 *é*\n\n-\tTäb `x`\n\nA\r\nB `c`\r\n";
    let entries = dump(&read, text);
    let (_, map) = read(text, true);
    let at = |path: &[u32]| span_text(&map, text, path);
    assert_eq!(at(&[0, 2]), Some("`ü`"), "{entries:#?}");
    assert_eq!(at(&[0, 4]), Some("[ℓ](u)"), "{entries:#?}");
    assert_eq!(at(&[0, 8]), Some("*é*"), "{entries:#?}");
    assert!(
        at(&[1]).is_some_and(|s| s.starts_with("-\tTäb")),
        "{entries:#?}"
    );
    assert!(
        at(&[2]).is_some_and(|s| s.starts_with("A\r\nB")),
        "{entries:#?}"
    );
}
