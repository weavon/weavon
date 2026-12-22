//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

/// Each span as `path kind line:column-line:column`, with its source text.
fn spans(format: &str, text: &str) -> Vec<String> {
    let Some(Reader::Text(reader)) = weavon_pod::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let read = |track| {
        let mut context = Context::pure();
        context.set_track_source_spans(track);
        let doc = reader
            .read(&Sources::from_text(text), &options, &mut context)
            .unwrap_or_else(|error| unreachable!("{error}"));
        (doc, context.span_table().clone())
    };
    let (plain, none) = read(false);
    let (doc, map) = read(true);
    assert!(none.is_empty());
    assert_eq!(plain, doc, "the spans do not change the document");
    assert!(map.invalid_spans(text).is_empty());
    let lines = LineIndex::new(text);
    let place = |offset| match lines.line_col(text, offset) {
        Some(at) => format!("{}:{}", at.line, at.col),
        None => "?".to_owned(),
    };
    map.iter()
        .map(|(path, entry)| {
            let kind = resolve(&doc.blocks, path).map(|node| node.kind());
            assert_eq!(kind, Some(entry.kind), "{path}");
            let (start, end) = (place(entry.span.start), place(entry.span.end));
            let source = entry.span.slice(text).unwrap_or_default();
            format!("{path} {:?} {start}-{end} {source}", entry.kind)
        })
        .collect()
}

#[test]
fn blocks_and_inlines_have_exact_spans() {
    let text = concat!(
        "\u{feff}=pod\r\n\r\n",
        "=head1 The C<x> name\r\n\r\n",
        "A B<bold I<é>> text\r\nwith L<a link|https://x.org> and F<name>.\r\n\r\n",
        "  let x;\r\n\r\n  let y;\r\n\r\n",
        "=over 4\r\n\r\n=item *\r\n\r\none\r\n\r\n=item *\r\n\r\ntwo\r\n\r\n  code\r\n\r\n=back\r\n\r\n",
        "=begin html\r\n\r\n<b>\r\n\r\n=end html\r\n\r\n",
        "=for :note I<remark>\r\n\r\n",
        "=cut\r\n",
    );
    assert_eq!(
        spans("pod", text),
        [
            "/0 Header 3:1-3:21 =head1 The C<x> name",
            "/0/2 Code 3:12-3:16 C<x>",
            "/1 Para 5:1-6:42 A B<bold I<é>> text\r\nwith L<a link|https://x.org> and F<name>.",
            "/1/2 Strong 5:3-5:15 B<bold I<é>>",
            "/1/2/2 Emph 5:10-5:14 I<é>",
            "/1/8 Link 6:6-6:29 L<a link|https://x.org>",
            "/1/12 Span 6:34-6:41 F<name>",
            "/2 CodeBlock 8:1-10:9   let x;\r\n\r\n  let y;",
            "/3 BulletList 12:1-24:6 =over 4\r\n\r\n=item *\r\n\r\none\r\n\r\n=item *\r\n\r\ntwo\r\n\r\n  code\r\n\r\n=back",
            "/3/0 Item 14:1-16:4 =item *\r\n\r\none",
            "/3/0/0 Para 16:1-16:4 one",
            "/3/1 Item 18:1-22:7 =item *\r\n\r\ntwo\r\n\r\n  code",
            "/3/1/0 Para 20:1-20:4 two",
            "/3/1/1 CodeBlock 22:1-22:7   code",
            "/4 RawBlock 26:1-30:10 =begin html\r\n\r\n<b>\r\n\r\n=end html",
            "/5 Div 32:1-32:21 =for :note I<remark>",
            "/5/0 Para 32:12-32:21 I<remark>",
            "/5/0/0 Emph 32:12-32:21 I<remark>",
        ]
    );
}

#[test]
fn definition_lists_have_spans_of_terms_and_items() {
    let text =
        "=over\n\n=item B<x> Z<I<no>>\n\nfirst\n\n=item\n\nterm I<two>\n\nsecond\n\n=back\n\nend";
    assert_eq!(
        spans("pod", text),
        [
            "/0 DefinitionList 1:1-13:6 =over\n\n=item B<x> Z<I<no>>\n\nfirst\n\n=item\n\nterm I<two>\n\nsecond\n\n=back",
            "/0/0 DefItem 3:1-5:6 =item B<x> Z<I<no>>\n\nfirst",
            "/0/0/0 Term 3:7-3:20 B<x> Z<I<no>>",
            "/0/0/1/0 Para 5:1-5:6 first",
            "/0/1 DefItem 7:1-11:7 =item\n\nterm I<two>\n\nsecond",
            "/0/1/0 Term 7:1-9:12 =item\n\nterm I<two>",
            "/0/1/1/0 Para 11:1-11:7 second",
            "/1 Para 15:1-15:4 end",
        ]
    );
}
