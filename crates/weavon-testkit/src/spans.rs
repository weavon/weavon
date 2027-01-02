//! Checks of the source spans of a reader.

use weavon_ast::source::{NodePath, SpanTable, resolve};
use weavon_ast::{Pandoc, json};

/// Reads a text, with its source spans when the second argument is true.
pub type ReadSpans<'r> = &'r dyn Fn(&str, bool) -> (Pandoc, SpanTable);

/// Returns each entry as `path kind text`, and checks that each span is
/// valid and that each path resolves to a node of the recorded kind.
pub fn dump(read: ReadSpans<'_>, text: &str) -> Vec<String> {
    let (doc, map) = read(text, true);
    let invalid = map.invalid_spans(text);
    assert!(invalid.is_empty(), "{invalid:?}");
    map.iter()
        .map(|(path, entry)| {
            let node = resolve(&doc.blocks, path).map(|n| n.kind());
            assert_eq!(node, Some(entry.kind), "{path}");
            let span = entry.span.slice(text).unwrap_or("?");
            format!("{path} {:?} {span:?}", entry.kind)
        })
        .collect()
}

/// The text of the node at `path`.
pub fn span_text<'t>(map: &SpanTable, text: &'t str, path: &[u32]) -> Option<&'t str> {
    map.get(&NodePath::from_indices(path.iter().copied()))?
        .slice(text)
}

/// The reader gives the same document with and without spans, and spans only when asked.
pub fn assert_spans_keep_the_document(read: ReadSpans<'_>, text: &str) {
    let (plain, map) = read(text, false);
    assert!(map.is_empty());
    let (tracked, map) = read(text, true);
    assert!(!map.is_empty());
    assert_eq!(plain, tracked);
    assert_eq!(json::to_json(&plain), json::to_json(&tracked));
}
