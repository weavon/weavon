//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Reader, ReaderOptions, Source, Sources, default_extensions};

fn spans(format: &str, text: &str) -> Vec<String> {
    spans_of(format, &[text])
}

fn spans_of(format: &str, texts: &[&str]) -> Vec<String> {
    let source = |text: &&str| Source {
        name: "".into(),
        text: (*text).into(),
    };
    let sources = Sources(texts.iter().map(source).collect());
    let joined = sources.concat();
    let text = joined.as_str();
    let Some(Reader::Text(reader)) = weavon_asciidoc::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    let read = |track| {
        let mut context = Context::pure();
        context.set_track_source_spans(track);
        let doc = reader
            .read(&sources, &options, &mut context)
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
        "\u{feff}= Title *x*\r\nMe\r\n\r\n",
        "== The *caf\u{e9}* name\r\n\r\n",
        "A _b `c d`_ `e` https://x.org[l *k*] and\r\n// comment\r\n#m# <<id,see>> stem:[x^2] +\r\nend footnote:[n *o*].\r\n\r\n",
        "[source,rust]\n----\nlet x;\n----\n\n",
        "  indented\n\n",
        ".A _title_\n[NOTE]\n====\nin _it_\n\n---\n====\n\n",
        "[quote,Me]\n____\nq *w*\n____\n\n",
        "WARNING: no **go**\n\n",
        ".Fig _f_\nimage::a.png[alt]\n\n",
        "++++\n<b>r</b>\n++++\n\n",
        "[[id]]\nkbd:[a+b] +++<i>x</i>+++ *z* <https://y.org>\n",
    );
    assert_eq!(
        spans("asciidoc", text),
        [
            "/0 Header 4:1-4:19 == The *café* name",
            "/0/2 Strong 4:8-4:14 *café*",
            "/1 Para 6:1-9:22 A _b `c d`_ `e` https://x.org[l *k*] and\r\n// comment\r\n#m# <<id,see>> stem:[x^2] +\r\nend footnote:[n *o*].",
            "/1/2 Emph 6:3-6:12 _b `c d`_",
            "/1/2/2 Code 6:7-6:8 c",
            "/1/2/4 Code 6:9-6:10 d",
            "/1/4 Code 6:13-6:16 `e`",
            "/1/6 Link 6:17-6:37 https://x.org[l *k*]",
            "/1/6/2 Strong 6:33-6:36 *k*",
            "/1/10 Span 8:1-8:4 #m#",
            "/1/12 Link 8:5-8:15 <<id,see>>",
            "/1/14 Math 8:16-8:26 stem:[x^2]",
            "/1/15 LineBreak 8:27-9:1 +\r\n",
            "/1/18 Note 9:5-9:21 footnote:[n *o*]",
            "/1/18/0 Para 9:15-9:20 n *o*",
            "/1/18/0/2 Strong 9:17-9:20 *o*",
            "/2 CodeBlock 12:1-14:5 ----\nlet x;\n----",
            "/3 CodeBlock 16:3-16:11 indented",
            "/4 Div 18:1-24:5 .A _title_\n[NOTE]\n====\nin _it_\n\n---\n====",
            "/4/0 Div 18:2-18:11 A _title_",
            "/4/0/0 Para 18:2-18:11 A _title_",
            "/4/0/0/2 Emph 18:4-18:11 _title_",
            "/4/1 Para 21:1-21:8 in _it_",
            "/4/1/2 Emph 21:4-21:8 _it_",
            "/4/2 HorizontalRule 23:1-23:4 ---",
            "/5 BlockQuote 27:1-29:5 ____\nq *w*\n____",
            "/5/0 Para 28:1-28:6 q *w*",
            "/5/0/2 Strong 28:3-28:6 *w*",
            "/6 Div 31:1-31:19 WARNING: no **go**",
            "/6/1 Para 31:10-31:19 no **go**",
            "/6/1/2 Strong 31:13-31:19 **go**",
            "/7 Figure 33:1-34:18 .Fig _f_\nimage::a.png[alt]",
            "/7/0/0 Plain 33:2-33:9 Fig _f_",
            "/7/0/0/2 Emph 33:6-33:9 _f_",
            "/7/1 Plain 34:1-34:18 image::a.png[alt]",
            "/7/1/0 Image 34:1-34:18 image::a.png[alt]",
            "/8 Plain 37:1-37:9 <b>r</b>",
            "/8/0 Strong 37:1-37:9 <b>r</b>",
            "/9 Div 40:1-41:45 [[id]]\nkbd:[a+b] +++<i>x</i>+++ *z* <https://y.org>",
            "/9/0 Para 41:1-41:45 kbd:[a+b] +++<i>x</i>+++ *z* <https://y.org>",
            "/9/0/0 Span 41:6-41:7 a",
            "/9/0/2 Span 41:8-41:9 b",
            "/9/0/4 Emph 41:14-41:22 <i>x</i>",
            "/9/0/6 Strong 41:26-41:29 *z*",
            "/9/0/8 Link 41:30-41:45 <https://y.org>",
        ]
    );
}

#[test]
fn lists_and_tables_have_exact_spans() {
    let text = concat!(
        "* one\n** *two*\n+\n----\ncode\n----\n\n* [x] done `c`\nmore\n\n",
        ". a\n. _b_\n\n",
        "term *t*:: text `c`\n more\nnext::\n* i\n\n",
        ".Cap *x*\n|===\n|*h* |b\n\n|`c` d a|* _i_\ns|z *y*|w\n|===\n\n",
        "last image:b.png[] *end*\n",
    );
    assert_eq!(
        spans("asciidoc", text),
        [
            "/0 BulletList 1:1-6:5 * one\n** *two*\n+\n----\ncode\n----",
            "/0/0 Item 1:1-6:5 * one\n** *two*\n+\n----\ncode\n----",
            "/0/0/0 Para 1:3-1:6 one",
            "/0/0/1 BulletList 2:1-6:5 ** *two*\n+\n----\ncode\n----",
            "/0/0/1/0 Item 2:1-6:5 ** *two*\n+\n----\ncode\n----",
            "/0/0/1/0/0 Para 2:4-2:9 *two*",
            "/0/0/1/0/0/0 Strong 2:4-2:9 *two*",
            "/0/0/1/0/1 CodeBlock 4:1-6:5 ----\ncode\n----",
            "/1 BulletList 8:1-9:5 * [x] done `c`\nmore",
            "/1/0 Item 8:1-9:5 * [x] done `c`\nmore",
            "/1/0/0 Para 8:3-9:5 [x] done `c`\nmore",
            "/1/0/0/4 Code 8:12-8:15 `c`",
            "/2 OrderedList 11:1-12:6 . a\n. _b_",
            "/2/0 Item 11:1-11:4 . a",
            "/2/0/0 Para 11:3-11:4 a",
            "/2/1 Item 12:1-12:6 . _b_",
            "/2/1/0 Para 12:3-12:6 _b_",
            "/2/1/0/0 Emph 12:3-12:6 _b_",
            "/3 DefinitionList 14:1-17:4 term *t*:: text `c`\n more\nnext::\n* i",
            "/3/0/0 Term 14:1-14:9 term *t*",
            "/3/0/0/2 Strong 14:6-14:9 *t*",
            "/3/0/1/0 Para 14:12-15:6 text `c`\n more",
            "/3/0/1/0/2 Code 14:17-14:20 `c`",
            "/3/1/0 Term 16:1-16:5 next",
            "/3/1/1/0 BulletList 17:1-17:4 * i",
            "/3/1/1/0/0 Item 17:1-17:4 * i",
            "/3/1/1/0/0/0 Para 17:3-17:4 i",
            "/4 Table 19:1-25:5 .Cap *x*\n|===\n|*h* |b\n\n|`c` d a|* _i_\ns|z *y*|w\n|===",
            "/4/0/0 Plain 19:2-19:9 Cap *x*",
            "/4/0/0/2 Strong 19:6-19:9 *x*",
            "/4/1/0 Para 21:2-21:5 *h*",
            "/4/1/0/0 Strong 21:2-21:5 *h*",
            "/4/2/0 Para 21:7-21:8 b",
            "/4/3/0 Para 23:2-23:7 `c` d",
            "/4/3/0/0 Code 23:2-23:5 `c`",
            "/4/4/0 BulletList 23:10-23:15 * _i_",
            "/4/4/0/0 Item 23:10-23:15 * _i_",
            "/4/4/0/0/0 Para 23:12-23:15 _i_",
            "/4/4/0/0/0/0 Emph 23:12-23:15 _i_",
            "/4/5/0 Para 24:3-24:8 z *y*",
            "/4/5/0/0 Strong 24:3-24:8 z *y*",
            "/4/5/0/0/2 Strong 24:5-24:8 *y*",
            "/4/6/0 Para 24:9-24:10 w",
            "/5 Para 27:1-27:25 last image:b.png[] *end*",
            "/5/2 Image 27:6-27:19 image:b.png[]",
            "/5/4 Strong 27:20-27:25 *end*",
        ]
    );
}

#[test]
fn each_source_has_its_place_in_the_joined_text() {
    for first in ["== One", "== One\n"] {
        assert_eq!(
            spans_of("asciidoc", &[first, "\u{1f600}"]),
            ["/0 Header 1:1-1:7 == One", "/1 Para 3:1-3:2 \u{1f600}"]
        );
    }
    assert_eq!(
        spans_of("asciidoc", &["", "a", "", "*\u{e9}*\n", "b"]),
        [
            "/0 Para 2:1-2:2 a",
            "/1 Para 5:1-5:4 *\u{e9}*",
            "/1/0 Strong 5:1-5:4 *\u{e9}*",
            "/2 Para 7:1-7:2 b",
        ]
    );
}

#[test]
fn a_line_break_includes_the_full_line_end() {
    assert_eq!(
        spans("asciidoc", "a +\r\n\u{1f600}"),
        [
            "/0 Para 1:1-2:2 a +\r\n\u{1f600}",
            "/0/1 LineBreak 1:3-2:1 +\r\n"
        ]
    );
}
