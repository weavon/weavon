//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

/// Each span as `path kind line:column-line:column`, with its source text.
fn spans(format: &str, text: &str) -> Vec<String> {
    let Some(Reader::Text(reader)) = weavon_rtf::reader(format) else {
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
        "{\\rtf1 {\\fonttbl{\\f1 \\fmodern Courier;}}\n",
        "{\\pard \\outlinelevel0 \\b Intro\\par}\n",
        "{\\pard Some {\\b bold {\\i both}} and {\\field{\\*\\fldinst{HYPERLINK \"http://x\"}}",
        "{\\fldrslt a link}} here{\\footnote \\pard a note\\par}.\\par}\n",
        "{\\pard \\f1 let x;\\line\ny;\\par}\n",
        "{\\pard \\ls1\\ilvl0 {\\listtext *\\tab}one\\par}\n",
        "{\\pard \\ls1\\ilvl0 {\\listtext *\\tab}two\\par}\n",
        "{\\pard \\ls1\\ilvl1 {\\listtext *\\tab}deep\\par}\n",
        "{\\trowd\\intbl {a\\cell}{b\\cell}\\row}\n",
        "{\\pard caf\\'e9 end\\par}}\n",
    );
    assert_eq!(
        spans("rtf", text),
        [
            "/0 Header 2:26-2:31 Intro",
            "/1 Para 3:8-3:130 Some {\\b bold {\\i both}} and {\\field{\\*\\fldinst{HYPERLINK \"http://x\"}}{\\fldrslt a link}} here{\\footnote \\pard a note\\par}.",
            "/1/2 Strong 3:17-3:30 bold {\\i both",
            "/1/2/2 Emph 3:26-3:30 both",
            "/1/6 Link 3:88-3:94 a link",
            "/1/9 Note 3:101-3:129 {\\footnote \\pard a note\\par}",
            "/1/9/0 Para 3:118-3:124 a note",
            "/2 CodeBlock 4:12-5:3 let x;\\line\ny;",
            "/3 BulletList 6:19-8:40 {\\listtext *\\tab}one\\par}\n{\\pard \\ls1\\ilvl0 {\\listtext *\\tab}two\\par}\n{\\pard \\ls1\\ilvl1 {\\listtext *\\tab}deep",
            "/3/0 Item 6:19-6:39 {\\listtext *\\tab}one",
            "/3/0/0 Para 6:36-6:39 one",
            "/3/1 Item 7:19-8:40 {\\listtext *\\tab}two\\par}\n{\\pard \\ls1\\ilvl1 {\\listtext *\\tab}deep",
            "/3/1/0 Para 7:36-7:39 two",
            "/3/1/1 BulletList 8:19-8:40 {\\listtext *\\tab}deep",
            "/3/1/1/0 Item 8:19-8:40 {\\listtext *\\tab}deep",
            "/3/1/1/0/0 Para 8:36-8:40 deep",
            "/4 Table 9:16-9:35 a\\cell}{b\\cell}\\row",
            "/4/1/0 Para 9:16-9:17 a",
            "/4/2/0 Para 9:24-9:25 b",
            "/5 Para 10:8-10:19 caf\\'e9 end",
        ]
    );
}
