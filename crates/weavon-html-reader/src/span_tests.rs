//! Tests of the source spans of `Context::track_source_spans`.

use weavon_ast::source::{NodePath, SpanTable, resolve};
use weavon_core::{Context, ReaderOptions, Sources, default_extensions};

fn read(text: &str, track: bool) -> (weavon_ast::Pandoc, SpanTable) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("html");
    let mut context = Context::pure();
    context.set_track_source_spans(track);
    let doc = crate::read(&Sources::from_text(text), &options, &mut context)
        .unwrap_or_else(|e| unreachable!("{e}"));
    (doc, context.span_table().clone())
}

fn dump(text: &str) -> Vec<String> {
    let (doc, map) = read(text, true);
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

const SAMPLE: &str = "<h1 id=\"t\">Title <em>é</em></h1>\n<p>Some <code>code</code> and <a href=\"#t\">a link</a>.</p>\n<ul>\n<li>one</li>\n<li>two <strong>b</strong></li>\n</ul>\n<blockquote><p>quote</p></blockquote>\n<div class=\"note\"><p>Inside</p></div>\n<pre><code>fn x() {}</code></pre>\n<table><tr><th>a</th></tr><tr><td>1</td></tr></table>\n";

#[test]
fn spans_do_not_change_the_document() {
    let (plain, map) = read(SAMPLE, false);
    assert!(map.is_empty());
    let (tracked, map) = read(SAMPLE, true);
    assert!(!map.is_empty());
    assert_eq!(plain, tracked);
    assert_eq!(
        weavon_ast::json::to_json(&plain),
        weavon_ast::json::to_json(&tracked)
    );
}

#[test]
fn elements_have_exact_spans() {
    let entries = dump(SAMPLE);
    let (_, map) = read(SAMPLE, true);
    let at = |path: &[u32]| span_text(&map, SAMPLE, path);
    assert_eq!(
        at(&[0]),
        Some("<h1 id=\"t\">Title <em>é</em></h1>"),
        "{entries:#?}"
    );
    assert_eq!(at(&[0, 2]), Some("<em>é</em>"), "{entries:#?}");
    assert_eq!(
        at(&[1]),
        Some("<p>Some <code>code</code> and <a href=\"#t\">a link</a>.</p>"),
        "{entries:#?}"
    );
    assert_eq!(at(&[1, 2]), Some("<code>code</code>"), "{entries:#?}");
    assert_eq!(
        at(&[1, 6]),
        Some("<a href=\"#t\">a link</a>"),
        "{entries:#?}"
    );
    assert!(
        at(&[2]).is_some_and(|s| s.starts_with("<ul>") && s.ends_with("</ul>")),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[3]),
        Some("<blockquote><p>quote</p></blockquote>"),
        "{entries:#?}"
    );
    assert_eq!(at(&[3, 0]), Some("<p>quote</p>"), "{entries:#?}");
    assert_eq!(
        at(&[4]),
        Some("<div class=\"note\"><p>Inside</p></div>"),
        "{entries:#?}"
    );
    assert_eq!(
        at(&[5]),
        Some("<pre><code>fn x() {}</code></pre>"),
        "{entries:#?}"
    );
    assert!(
        at(&[6]).is_some_and(|s| s.starts_with("<table>")),
        "{entries:#?}"
    );
}

#[test]
fn each_item_of_a_long_list_has_its_span() {
    let items: Vec<String> = (0..2000).map(|k| format!("<li>item {k}</li>")).collect();
    let text = format!("<ul>\n{}\n</ul>\n", items.join("\n"));
    let (_, map) = read(&text, true);
    for k in [0u32, 1, 1999] {
        assert_eq!(
            span_text(&map, &text, &[0, k]),
            Some(items[k as usize].as_str())
        );
    }
    let plain = span_text(&map, &text, &[0, 1999, 0]);
    assert!(
        plain.is_some_and(|s| s.starts_with("item 1999")),
        "{plain:?}"
    );
}

#[test]
fn a_fragment_keeps_the_spans_of_its_document() {
    let mut context = Context::pure();
    context.set_track_source_spans(true);
    let options = ReaderOptions::default();
    let result = crate::read(&Sources::from_text(SAMPLE), &options, &mut context);
    assert!(result.is_ok(), "{result:?}");
    let before = context.span_table().clone();
    assert!(!before.is_empty());

    let fragment = crate::read_fragment("<img src=\"a.png\"/>", &options, &mut context);
    assert!(
        fragment.is_ok_and(|doc| !doc.blocks.is_empty()),
        "the fragment has no blocks"
    );
    assert_eq!(context.span_table(), &before);
    assert!(context.track_source_spans());
}
