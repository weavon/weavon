//! Tests of the source spans of `Context::track_source_spans`.

use weavon_ast::source::{NodeKind, NodePath, SpanTable, resolve};
use weavon_core::{Context, ReaderOptions, Sources, default_extensions};

fn read(format: &str, text: &str, track: bool) -> (weavon_ast::Pandoc, SpanTable) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let mut context = Context::pure();
    context.set_track_source_spans(track);
    let doc = crate::read(&Sources::from_text(text), &options, &mut context)
        .unwrap_or_else(|e| unreachable!("{e}"));
    (doc, context.span_table().clone())
}

/// Returns each entry as `path kind text`, and checks that each span is
/// valid and that each path resolves to a node of the recorded kind.
fn dump(format: &str, text: &str) -> Vec<String> {
    let (doc, map) = read(format, text, true);
    assert!(
        map.invalid_spans(text).is_empty(),
        "{:?}",
        map.invalid_spans(text)
    );
    map.iter()
        .map(|(path, entry)| {
            let node = resolve(&doc.blocks, path).map(|n| n.kind());
            assert_eq!(node, Some(entry.kind), "{path}");
            format!(
                "{path} {:?} {:?}",
                entry.kind,
                entry.span.slice(text).unwrap_or("?")
            )
        })
        .collect()
}

fn span_text<'t>(map: &SpanTable, text: &'t str, path: &[u32]) -> Option<&'t str> {
    map.get(&NodePath::from_indices(path.iter().copied()))?
        .slice(text)
}

#[test]
fn spans_do_not_change_the_document() {
    let text = "# T *x*\n\n- a `c`\n- [l](u)\n\n> q $m$\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\ncode\n```\n";
    for format in ["commonmark", "gfm", "commonmark_x"] {
        let (plain, map) = read(format, text, false);
        assert!(map.is_empty());
        let (tracked, map) = read(format, text, true);
        assert!(!map.is_empty());
        assert_eq!(plain, tracked, "{format}");
        assert_eq!(
            weavon_ast::json::to_json(&plain),
            weavon_ast::json::to_json(&tracked)
        );
    }
}

#[test]
fn blocks_and_inlines_have_exact_spans() {
    let text = "# Title *em*\n\n- one `code`\n- two [link](http://x)\n\n> quote\n> more\n\n```rust\nfn x() {}\n```\n";
    let (_, map) = read("commonmark_x", text, true);
    let entries = dump("commonmark_x", text);
    assert_eq!(
        span_text(&map, text, &[0]),
        Some("# Title *em*"),
        "{entries:#?}"
    );
    assert_eq!(span_text(&map, text, &[0, 2]), Some("*em*"), "{entries:#?}");
    assert_eq!(
        span_text(&map, text, &[1]),
        Some("- one `code`\n- two [link](http://x)")
    );
    assert_eq!(span_text(&map, text, &[1, 0]), Some("- one `code`"));
    assert_eq!(span_text(&map, text, &[1, 0, 0]), Some("one `code`"));
    assert_eq!(span_text(&map, text, &[1, 0, 0, 2]), Some("`code`"));
    assert_eq!(
        span_text(&map, text, &[1, 1, 0, 2]),
        Some("[link](http://x)")
    );
    assert_eq!(span_text(&map, text, &[2]), Some("> quote\n> more"));
    assert_eq!(span_text(&map, text, &[2, 0]), Some("quote\n> more"));
    assert_eq!(span_text(&map, text, &[3]), Some("```rust\nfn x() {}\n```"));
}

#[test]
fn spans_count_bytes_of_multibyte_text_tabs_and_crlf() {
    let text = "Ünïcødé `çø`\n\n-\tTäb [ℓ](u)\r\n";
    let (_, map) = read("commonmark", text, true);
    let entries = dump("commonmark", text);
    assert_eq!(span_text(&map, text, &[0, 2]), Some("`çø`"), "{entries:#?}");
    assert_eq!(
        span_text(&map, text, &[1, 0, 0, 2]),
        Some("[ℓ](u)"),
        "{entries:#?}"
    );
}

#[test]
fn footnotes_and_link_definitions_keep_the_body_spans() {
    let text = "[d]: /u\n\nA[^1] and [d].\n\n[^1]: The note.\n\nLast.\n";
    let (doc, map) = read("commonmark_x", text, true);
    let entries = dump("commonmark_x", text);
    assert_eq!(doc.blocks.len(), 2, "{entries:#?}");
    assert_eq!(
        span_text(&map, text, &[0]),
        Some("A[^1] and [d]."),
        "{entries:#?}"
    );
    assert_eq!(span_text(&map, text, &[1]), Some("Last."));
    assert_eq!(
        map.entry(&NodePath::from_indices([0, 5])).map(|e| e.kind),
        Some(NodeKind::Link)
    );
}

#[test]
fn many_links_on_one_line_have_exact_spans() {
    // Multibyte text and a tab make the reader count columns, not bytes.
    let links: Vec<String> = (0..1000).map(|k| format!("[é{k}](#u{k})")).collect();
    let text = format!("x\t{}\n", links.join(" "));
    let (_, map) = read("commonmark", &text, true);
    let found: Vec<&str> = map
        .iter()
        .filter(|(_, entry)| entry.kind == NodeKind::Link)
        .filter_map(|(_, entry)| entry.span.slice(&text))
        .collect();
    let first_wrong = found.iter().zip(&links).position(|(a, b)| a != b);
    assert_eq!((found.len(), first_wrong), (links.len(), None));
}
