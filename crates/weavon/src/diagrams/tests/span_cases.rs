use super::*;

const UNDRAWABLE_DUPLICATES: &str =
    "```mermaid\njourney\n title x\n```\n\n```mermaid\njourney\n title x\n```\n";

/// Reads Markdown with the source map of its text, so a diagnostic span
/// resolves.
fn markdown(text: &str, context: &mut Context, track_spans: bool) -> Pandoc {
    context.set_track_source_spans(track_spans);
    let sources = weavon_core::Sources::from_text(text);
    *context.source_map_mut() = weavon_core::SourceMap::from_sources(&sources);
    let reader = crate::formats::text_reader("markdown").unwrap();
    let mut options = weavon_core::ReaderOptions::default();
    options.extensions = weavon_core::default_extensions("markdown");
    reader.read(&sources, &options, context).unwrap()
}

/// Returns the span of each diagnostic that has one.
fn warning_spans(context: &Context) -> Vec<ByteSpan> {
    context
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| diagnostic.primary)
        .collect()
}

/// Reads `text` with the span table, changes its first block with `edit`,
/// and expands the diagrams.
fn edited_spans(text: &str, edit: impl FnOnce(&mut Block)) -> Vec<ByteSpan> {
    let mut context = Context::pure();
    let mut doc = markdown(text, &mut context, true);
    edit(&mut doc.blocks[0]);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    warning_spans(&context)
}

/// Returns a note with a code block.
fn note() -> Inline {
    Inline::Note(vec![Block::code_block(Attr::default(), "x".into())])
}

#[test]
fn a_fallback_warning_points_at_its_code_block() {
    let text = "Intro.\n\n```dot\ndigraph { a [shape=egg] }\n```\n";
    let mut context = Context::pure();
    let mut doc = markdown(text, &mut context, true);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let spans = warning_spans(&context);
    let fence = text.find("```dot").unwrap();
    assert_eq!(spans.len(), 1, "{:?}", context.diagnostics());
    assert_eq!(spans[0].start as usize, fence);
    assert_eq!(context.diagnostics()[0].code, "W_DIAGRAM_FALLBACK");
}

#[test]
fn a_warning_points_at_its_own_duplicate_code_block() {
    let mut context = Context::pure();
    let mut doc = markdown(UNDRAWABLE_DUPLICATES, &mut context, true);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let spans = warning_spans(&context);
    assert_eq!(spans.len(), 2, "{:?}", context.diagnostics());
    let second = UNDRAWABLE_DUPLICATES.rfind("```mermaid").unwrap();
    assert!(spans[0].start < second as u32, "{spans:?}");
    assert_eq!(spans[1].start as usize, second, "{spans:?}");
    assert_eq!(Some(spans[1].file), context.source_map().file_id(0));
}

#[test]
fn the_text_search_advances_past_each_duplicate() {
    let mut context = Context::pure();
    let mut doc = markdown(UNDRAWABLE_DUPLICATES, &mut context, false);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let spans = warning_spans(&context);
    assert_eq!(spans.len(), 2, "{:?}", context.diagnostics());
    let second = UNDRAWABLE_DUPLICATES.rfind("journey").unwrap();
    assert!(spans[0].start < spans[1].start, "{spans:?}");
    assert_eq!(spans[1].start as usize, second, "{spans:?}");
}

#[test]
fn the_text_search_continues_after_a_match() {
    let source = "one\ntwo\none\n";
    let mut sources = weavon_core::SourceMap::new();
    sources.add_file("input.md", source);
    let mut from = 0;
    let first = find_span(&sources, "one", &mut from).unwrap();
    assert_eq!((first.start, first.end), (0, 3));
    let second = find_span(&sources, "one", &mut from).unwrap();
    assert_eq!(second.start, 8);
    assert_eq!(find_span(&sources, "three", &mut from), None);
}

#[test]
fn a_note_in_a_short_caption_keeps_the_next_warning_span() {
    let figure = "![A figure](a.png)\n\n```mermaid\njourney\n title x\n```\n";
    let table = "| a |\n|---|\n| b |\n\n: A table\n\n```mermaid\njourney\n title x\n```\n";
    for text in [figure, table] {
        let spans = edited_spans(text, |block| {
            let caption = match block {
                Block::Figure(figure) => &mut figure.1,
                Block::Table(table) => &mut table.caption,
                other => panic!("{other:?}"),
            };
            caption.short = Some(vec![note()]);
        });
        let fence = text.find("```mermaid").unwrap();
        assert_eq!(spans.len(), 1, "{text}");
        assert_eq!(spans[0].start as usize, fence, "{text}");
    }
}

#[test]
fn a_note_in_a_citation_keeps_the_next_warning_span() {
    let text = "See [@doe].\n\n```mermaid\njourney\n title x\n```\n";
    let spans = edited_spans(text, |block| {
        let Block::Para(inlines) = block else {
            panic!("{block:?}");
        };
        let Some(Inline::Cite(cite)) = inlines.iter_mut().find(|i| matches!(i, Inline::Cite(_)))
        else {
            panic!("{inlines:?}");
        };
        cite.0[0].prefix = vec![note()];
        cite.0[0].suffix = vec![note()];
    });
    let fence = text.find("```mermaid").unwrap();
    assert_eq!(spans.len(), 1, "{spans:?}");
    assert_eq!(spans[0].start as usize, fence, "{spans:?}");
}

#[test]
fn a_moved_block_still_gets_its_warning_span() {
    let text = "```mermaid\njourney\n title x\n```\n\n```pikchr\nrocket \"x\"\n```\n";
    let mut context = Context::pure();
    let mut doc = markdown(text, &mut context, false);
    doc.blocks.swap(0, 1);
    expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context).unwrap();
    let starts: Vec<usize> = warning_spans(&context)
        .iter()
        .map(|span| span.start as usize)
        .collect();
    let expected = [text.find("rocket").unwrap(), text.find("journey").unwrap()];
    assert_eq!(starts, expected, "{:?}", context.diagnostics());
}
