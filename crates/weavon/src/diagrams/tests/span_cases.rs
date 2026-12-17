use super::*;

/// Two identical code blocks that no renderer can draw.
const DUPLICATES: &str = "```mermaid\nmindmap\n root\n```\n\n```mermaid\nmindmap\n root\n```\n";

/// Reads Markdown with the source map of its text, so a diagnostic span
/// resolves. With `track_spans` the reader also fills the span table.
fn markdown(text: &str, context: &mut Context, track_spans: bool) -> Pandoc {
    context.set_track_source_spans(track_spans);
    let sources = weavon_core::Sources::from_text(text);
    *context.source_map_mut() = weavon_core::SourceMap::from_sources(&sources);
    let reader = crate::formats::text_reader("markdown").unwrap();
    let mut options = weavon_core::ReaderOptions::default();
    options.extensions = weavon_core::default_extensions("markdown");
    reader.read(&sources, &options, context).unwrap()
}

#[test]
fn a_warning_points_at_its_own_duplicate_code_block() {
    let mut context = Context::pure();
    let mut doc = markdown(DUPLICATES, &mut context, true);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let spans: Vec<ByteSpan> = context
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| diagnostic.primary)
        .collect();
    assert_eq!(spans.len(), 2, "{:?}", context.diagnostics());
    // The span table gives the whole second code block, fences included.
    let second = DUPLICATES.rfind("```mermaid").unwrap();
    assert!(spans[0].start < second as u32, "{spans:?}");
    assert_eq!(spans[1].start as usize, second, "{spans:?}");
    assert_eq!(spans[1].file, FileId(0));
}

#[test]
fn the_text_search_advances_past_each_duplicate() {
    let mut context = Context::pure();
    let mut doc = markdown(DUPLICATES, &mut context, false);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let spans: Vec<ByteSpan> = context
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| diagnostic.primary)
        .collect();
    assert_eq!(spans.len(), 2, "{:?}", context.diagnostics());
    // Without a span table the search finds the first line of each block,
    // and the second one starts after the first.
    let second = DUPLICATES.rfind("mindmap").unwrap();
    assert!(spans[0].start < spans[1].start, "{spans:?}");
    assert_eq!(spans[1].start as usize, second, "{spans:?}");
}

#[test]
fn the_text_search_continues_after_a_match() {
    let source = "one\ntwo\none\n";
    let (first, after) = find_span_from(source, "one", 0).unwrap();
    assert_eq!((first.start, first.end), (0, 3));
    let (second, _) = find_span_from(source, "one", after).unwrap();
    assert_eq!(second.start, 8);
    assert_eq!(find_span_from(source, "three", 0), None);
}
