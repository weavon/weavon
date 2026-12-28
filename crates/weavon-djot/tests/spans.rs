//! The source spans that the reader records.

use weavon_ast::source::{LineIndex, resolve};
use weavon_core::{Context, Extension, Reader, ReaderOptions, Sources, default_extensions};

fn spans(format: &str, text: &str) -> Vec<String> {
    spans_with(format, &[], text)
}

fn spans_with(format: &str, extensions: &[Extension], text: &str) -> Vec<String> {
    let Some(Reader::Text(reader)) = weavon_djot::reader(format) else {
        unreachable!("no text reader for {format}");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions(format);
    for extension in extensions {
        options.extensions.enable(*extension);
    }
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
        "# The *caf\u{e9}* title\r\n\r\n",
        "A _b {=c=}_ [link](u){.k} and\n  `x y` <https://x.org> $`m` \"q *r*\"\\\nend\n\n",
        "``` rs\nlet x;\n\n```\n\n",
        "> quote\n> *two*\n>\n> - `a`\n\n",
        "---\n\n",
        "::: note\nin _it_{.w}\n:::\n\n",
        "## Two\n\n``` =html\n<b>\n```\n",
    );
    assert_eq!(
        spans("djot", text),
        [
            "/0 Div 1:1-27:4 # The *café* title\r\n\r\nA _b {=c=}_ [link](u){.k} and\n  `x y` <https://x.org> $`m` \"q *r*\"\\\nend\n\n``` rs\nlet x;\n\n```\n\n> quote\n> *two*\n>\n> - `a`\n\n---\n\n::: note\nin _it_{.w}\n:::\n\n## Two\n\n``` =html\n<b>\n```",
            "/0/0 Header 1:1-1:19 # The *café* title",
            "/0/0/2 Strong 1:7-1:13 *café*",
            "/0/1 Para 3:1-5:4 A _b {=c=}_ [link](u){.k} and\n  `x y` <https://x.org> $`m` \"q *r*\"\\\nend",
            "/0/1/2 Emph 3:3-3:12 _b {=c=}_",
            "/0/1/2/2 Span 3:6-3:11 {=c=}",
            "/0/1/4 Link 3:13-3:22 [link](u)",
            "/0/1/8 Code 4:3-4:8 `x y`",
            "/0/1/10 Link 4:9-4:24 <https://x.org>",
            "/0/1/12 Math 4:25-4:29 $`m`",
            "/0/1/14 Quoted 4:30-4:37 \"q *r*\"",
            "/0/1/14/2 Strong 4:33-4:36 *r*",
            "/0/1/15 LineBreak 4:37-5:1 \\\n",
            "/0/2 CodeBlock 7:1-10:4 ``` rs\nlet x;\n\n```",
            "/0/3 BlockQuote 12:1-15:8 > quote\n> *two*\n>\n> - `a`",
            "/0/3/0 Para 12:3-13:8 quote\n> *two*",
            "/0/3/0/2 Strong 13:3-13:8 *two*",
            "/0/3/1 BulletList 15:3-15:8 - `a`",
            "/0/3/1/0/0 Plain 15:5-15:8 `a`",
            "/0/3/1/0/0/0 Code 15:5-15:8 `a`",
            "/0/4 HorizontalRule 17:1-17:4 ---",
            "/0/5 Div 19:1-21:4 ::: note\nin _it_{.w}\n:::",
            "/0/5/0 Para 20:1-20:12 in _it_{.w}",
            "/0/5/0/2 Span 20:4-20:8 _it_",
            "/0/5/0/2/0 Emph 20:4-20:8 _it_",
            "/0/6 Div 23:1-27:4 ## Two\n\n``` =html\n<b>\n```",
            "/0/6/0 Header 23:1-23:7 ## Two",
            "/0/6/1 RawBlock 25:1-27:4 ``` =html\n<b>\n```",
        ]
    );
}

#[test]
fn lists_and_tables_have_exact_spans() {
    let text = concat!(
        "- one\n- *two*\n\n  \t``` x\n  \tcode\n  \t```\n\n",
        "1. a\n   1. _b_\n\n",
        "- [x] done `c`\n- [ ] _open_\n\n",
        ": term `t`\n\n  _d_\n\n",
        "| *h* | b |\n|---|:-:|\n| `c|d` | \u{e9} _i_ |\n\n^ The *caption*\n\n",
        "{.c}\nLast[^n] [r][]\n\n[^n]: A *note*\n\n  _more_\n\n[r]: url\n",
    );
    assert_eq!(
        spans("djot", text),
        [
            "/0 BulletList 1:1-6:7 - one\n- *two*\n\n  \t``` x\n  \tcode\n  \t```",
            "/0/0/0 Para 1:3-1:6 one",
            "/0/1/0 Para 2:3-2:8 *two*",
            "/0/1/0/0 Strong 2:3-2:8 *two*",
            "/0/1/1 CodeBlock 4:4-6:7 ``` x\n  \tcode\n  \t```",
            "/1 OrderedList 8:1-9:10 1. a\n   1. _b_",
            "/1/0/0 Plain 8:4-9:10 a\n   1. _b_",
            "/1/0/0/4 Emph 9:7-9:10 _b_",
            "/2 BulletList 11:1-12:13 - [x] done `c`\n- [ ] _open_",
            "/2/0/0 Plain 11:7-11:15 done `c`",
            "/2/0/0/4 Code 11:12-11:15 `c`",
            "/2/1/0 Plain 12:7-12:13 _open_",
            "/2/1/0/2 Emph 12:7-12:13 _open_",
            "/3 DefinitionList 14:1-16:6 : term `t`\n\n  _d_",
            "/3/0/0/2 Code 14:8-14:11 `t`",
            "/3/0/1/0 Plain 16:3-16:6 _d_",
            "/3/0/1/0/0 Emph 16:3-16:6 _d_",
            "/4 Table 18:1-22:16 | *h* | b |\n|---|:-:|\n| `c|d` | é _i_ |\n\n^ The *caption*",
            "/4/0/0/2 Strong 22:7-22:16 *caption*",
            "/4/1/0/0 Strong 18:3-18:6 *h*",
            "/4/3/0/0 Code 20:3-20:8 `c|d`",
            "/4/4/0/2 Emph 20:13-20:16 _i_",
            "/5 Div 25:1-25:15 Last[^n] [r][]",
            "/5/0 Para 25:1-25:15 Last[^n] [r][]",
            "/5/0/1/0 Para 27:7-27:15 A *note*",
            "/5/0/1/0/2 Strong 27:9-27:15 *note*",
            "/5/0/1/1 Para 29:3-29:9 _more_",
            "/5/0/1/1/0 Emph 29:3-29:9 _more_",
            "/5/0/3 Link 25:10-25:15 [r][]",
        ]
    );
}

#[test]
fn joined_marks_and_removed_spaces_keep_exact_spans() {
    let text = "`a` *b*{*c `d`*}  \\\n{} _e_ [f](g)\n{} ^h^\n";
    assert_eq!(
        spans("djot", text),
        [
            "/0 Para 1:1-3:7 `a` *b*{*c `d`*}  \\\n{} _e_ [f](g)\n{} ^h^",
            "/0/0 Code 1:1-1:4 `a`",
            "/0/2 Strong 1:5-1:17 *b*{*c `d`*}",
            "/0/2/3 Code 1:12-1:15 `d`",
            "/0/3 LineBreak 1:19-2:1 \\\n",
            "/0/4 Emph 2:4-2:7 _e_",
            "/0/6 Link 2:8-2:14 [f](g)",
            "/0/8 Superscript 3:4-3:7 ^h^",
        ]
    );
}

#[test]
fn a_position_attribute_of_the_document_is_not_a_place() {
    for label in ["[click]", "![click]"] {
        let kind = if label.starts_with('!') {
            "Image"
        } else {
            "Link"
        };
        let end = label.len() + 4;
        for value in [
            "2:18446744073709551615-2:1",
            "2:18446744073709551611-2:1",
            "1:1-1:5",
            "user",
        ] {
            let text =
                format!("line1\n\n{label}[k]\n\n{{data-pos=\"{value}\"}}\n[k]: https://x.org\n");
            assert_eq!(
                spans("djot", &text),
                [
                    "/0 Para 1:1-1:6 line1".to_owned(),
                    format!("/1 Para 3:1-3:{end} {label}[k]"),
                    format!("/1/0 {kind} 3:1-3:{end} {label}[k]"),
                ],
                "{value}"
            );
        }
    }
    assert_eq!(
        spans(
            "djot",
            "{data-pos=\"1:1-1:2\"}\npara [a]{data-pos=\"9:9-9:9\"} `b`{data-pos=x}\n"
        ),
        [
            "/0 Div 2:1-2:45 para [a]{data-pos=\"9:9-9:9\"} `b`{data-pos=x}",
            "/0/0 Para 2:1-2:45 para [a]{data-pos=\"9:9-9:9\"} `b`{data-pos=x}",
            "/0/0/2 Span 2:6-2:9 [a]",
            "/0/0/4 Code 2:30-2:33 `b`",
        ]
    );
}

#[test]
fn a_wrapper_attribute_of_the_document_keeps_the_inner_spans() {
    assert_eq!(
        spans("djot", "{wrapper=\"1\"}\n:::\npara1\n\npara2\n:::\n"),
        [
            "/0 Div 2:1-6:4 :::\npara1\n\npara2\n:::",
            "/0/0 Para 3:1-3:6 para1",
            "/0/1 Para 5:1-5:6 para2",
        ]
    );
    assert_eq!(
        spans("djot", "[*a* _b_]{wrapper=\"1\"}\n"),
        [
            "/0 Para 1:1-1:23 [*a* _b_]{wrapper=\"1\"}",
            "/0/0 Span 1:1-1:10 [*a* _b_]",
            "/0/0/0 Strong 1:2-1:5 *a*",
            "/0/0/2 Emph 1:6-1:9 _b_",
        ]
    );
    assert_eq!(
        spans("djot", "{wrapper=\"1\"}\npara _c_{wrapper=\"1\"}\n"),
        [
            "/0 Div 2:1-2:22 para _c_{wrapper=\"1\"}",
            "/0/0 Para 2:1-2:22 para _c_{wrapper=\"1\"}",
            "/0/0/2 Span 2:6-2:9 _c_",
            "/0/0/2/0 Emph 2:6-2:9 _c_",
        ]
    );
}

#[test]
fn a_wrapper_attribute_gives_no_place_to_a_note() {
    let note = |attribute: &str| {
        let text = format!("[x[^n]]{attribute}\n\n[^n]: *note*\n");
        let spans = spans("djot", &text);
        let paths = spans.iter().map(|span| {
            let mut words = span.split(' ');
            format!(
                "{} {}",
                words.next().unwrap_or_default(),
                words.next().unwrap_or_default()
            )
        });
        paths.collect::<Vec<_>>()
    };
    assert_eq!(note("{wrapper=\"1\"}"), note("{other=\"1\"}"));
}

#[test]
fn an_attribute_beside_an_east_asian_line_break_keeps_the_later_spans() {
    for attribute in ["wrapper=\"1\"", ".c"] {
        let text = format!("*a* \u{4e2d}{{{attribute}}}\n\u{6587} _b_\n");
        assert_eq!(
            spans_with("djot", &[Extension::EastAsianLineBreaks], &text),
            [
                format!("/0 Para 1:1-2:6 {}", text.trim_end()),
                "/0/0 Strong 1:1-1:4 *a*".to_owned(),
                "/0/2 Span 1:5-1:6 \u{4e2d}".to_owned(),
                "/0/6 Emph 2:3-2:6 _b_".to_owned(),
            ],
            "{attribute}"
        );
    }
}
