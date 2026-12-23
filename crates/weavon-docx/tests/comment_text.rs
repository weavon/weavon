//! The text of a comment that `--track-changes=all` puts in the
//! `comment-start` span, for each kind of block that a comment can hold. The
//! paragraphs of a comment and of a note do not join into lists, definition
//! lists, captions or figures.
//! Each expected value is the output of
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for the same document.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Attr, Block, Inline, Pandoc, drop_deep, json};
use weavon_core::{Context, Extension, Reader, ReaderOptions, TrackChanges, default_extensions};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const WORD_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REFERENCE_MARK: &str =
    r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/></w:r>"#;

struct Case {
    name: &'static str,
    content: String,
    plain: Vec<Inline>,
    styled: Vec<Inline>,
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn styled_run(style: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr><w:rStyle w:val="{style}"/></w:rPr><w:t>{text}</w:t></w:r>"#)
}

fn para(style: &str, runs: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{runs}</w:p>"#)
}

fn item(level: u8, runs: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="CommentText"/><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr>{runs}</w:p>"#
    )
}

fn table(rows: &[&[String]]) -> String {
    let rows: String = rows
        .iter()
        .map(|cells| {
            let cells: String = cells
                .iter()
                .map(|cell| format!("<w:tc>{cell}</w:tc>"))
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!("<w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>{rows}</w:tbl>")
}

fn definition_list() -> String {
    [
        ("DefinitionTerm", "term"),
        ("Definition", "a"),
        ("Definition", "b"),
    ]
    .map(|(style, text)| para(style, &run(text)))
    .concat()
}

fn captioned_table() -> String {
    para("Caption", &run("title")) + &table(&[&[para("CommentText", &run("cell"))]])
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn custom_style(name: &str, inlines: Vec<Inline>) -> Inline {
    Inline::span(
        Attr::new("", vec![], vec![("custom-style".into(), name.into())]),
        inlines,
    )
}

fn lines(texts: &[&str]) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, text) in texts.iter().enumerate() {
        if index > 0 {
            out.push(Inline::LineBreak);
        }
        out.push(s(text));
    }
    out
}

fn same_with_styles(name: &'static str, content: String, plain: Vec<Inline>) -> Case {
    Case {
        name,
        content,
        styled: plain.clone(),
        plain,
    }
}

fn cases() -> Vec<Case> {
    let text = |value: &str| para("CommentText", &run(value));
    let reference = || custom_style("annotation reference", vec![]);
    let marked = |runs: &str| para("CommentText", &format!("{REFERENCE_MARK}{runs}"));
    let around = |middle: &str| format!("{}{middle}{}", text("one"), text("three"));
    vec![
        Case {
            name: "one paragraph",
            content: marked(&run("one")),
            plain: lines(&["one"]),
            styled: vec![reference(), s("one")],
        },
        Case {
            name: "three paragraphs",
            content: marked(&run("one")) + &text("two") + &text("three"),
            plain: lines(&["one", "two", "three"]),
            styled: [vec![reference()], lines(&["one", "two", "three"])].concat(),
        },
        Case {
            name: "character styles in a styled paragraph",
            content: para(
                "CommentText",
                &[
                    run("a "),
                    styled_run("Hand", "b"),
                    run(" "),
                    styled_run("Leaning", "c"),
                ]
                .concat(),
            ),
            plain: vec![
                s("a"),
                Inline::Space,
                s("b"),
                Inline::Space,
                Inline::Emph(vec![s("c")]),
            ],
            styled: vec![
                s("a"),
                Inline::Space,
                custom_style("Handwriting", vec![s("b")]),
                Inline::Space,
                custom_style("Leaning Letters", vec![s("c")]),
            ],
        },
        same_with_styles(
            "a paragraph without a style between styled ones",
            around(&format!("<w:p>{}</w:p>", run("two"))),
            lines(&["one", "two", "three"]),
        ),
        same_with_styles(
            "an empty paragraph",
            around(&para("CommentText", "")),
            lines(&["one", "three"]),
        ),
        same_with_styles(
            "a quote",
            around(&para("Quote", &run("two"))),
            lines(&["one", "two", "three"]),
        ),
        same_with_styles(
            "a heading",
            around(&para("Heading1", &run("two"))),
            lines(&["one", "two", "three"]),
        ),
        same_with_styles(
            "code",
            around(&para("SourceCode", &run("two"))),
            vec![
                s("one"),
                Inline::LineBreak,
                Inline::code(Attr::default(), "two".into()),
                Inline::LineBreak,
                s("three"),
            ],
        ),
        same_with_styles(
            "a list with a second level",
            around(&[item(0, &run("a")), item(1, &run("b")), item(0, &run("c"))].concat()),
            lines(&["one", "a", "b", "c", "three"]),
        ),
        same_with_styles(
            "a definition list",
            definition_list(),
            lines(&["term", "a", "b"]),
        ),
        same_with_styles(
            "a table with a caption",
            captioned_table(),
            lines(&["title", "cell"]),
        ),
        same_with_styles(
            "a table",
            around(&table(&[
                &[text("a"), text("b")],
                &[
                    text("c") + &text("d"),
                    [item(0, &run("e")), item(0, &run("f"))].concat(),
                ],
            ])),
            lines(&["one", "ab", "c", "def", "three"]),
        ),
    ]
}

fn comment(id: usize, content: &str) -> String {
    format!(r#"<w:comment w:id="{id}" w:author="Ada">{content}</w:comment>"#)
}

fn docx_with_comment_and_note(content: &str) -> Vec<u8> {
    let footnote = format!(r#"<w:footnote w:id="1">{content}</w:footnote>"#);
    docx(comment(1, content), footnote)
}

fn docx(comments: String, footnotes: String) -> Vec<u8> {
    let style = |kind: &str, id: &str, name: &str, more: &str| {
        format!(
            r#"<w:style w:type="{kind}" w:styleId="{id}"><w:name w:val="{name}"/>{more}</w:style>"#
        )
    };
    let styles = [
        style("paragraph", "CommentText", "annotation text", ""),
        style("paragraph", "Quote", "Quote", ""),
        style("paragraph", "Heading1", "heading 1", ""),
        style("paragraph", "SourceCode", "Source Code", ""),
        style("paragraph", "DefinitionTerm", "Definition Term", ""),
        style("paragraph", "Definition", "Definition", ""),
        style("paragraph", "Caption", "caption", ""),
        style("character", "CommentReference", "annotation reference", ""),
        style("character", "Hand", "Handwriting", ""),
        style(
            "character",
            "Leaning",
            "Leaning Letters",
            "<w:rPr><w:i/></w:rPr>",
        ),
    ]
    .concat();
    let level = |n: u8| {
        format!(r#"<w:lvl w:ilvl="{n}"><w:numFmt w:val="bullet"/><w:lvlText w:val="-"/></w:lvl>"#)
    };
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        level(0),
        level(1)
    );
    let body = format!(
        r#"<w:body><w:p><w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p></w:body>"#,
        run("marked")
    );
    let parts = [
        ("document", "document.main", body),
        ("styles", "styles", styles),
        ("numbering", "numbering", numbering),
        ("comments", "comments", comments),
        ("footnotes", "footnotes", footnotes),
    ];

    let mut archive = ArchiveWriter::new();
    let mut add = |name: &str, xml: String| {
        archive.write_deflated(name, xml.as_bytes()).unwrap();
    };
    let overrides: String = parts
        .iter()
        .map(|(name, kind, _)| {
            format!(
                r#"<Override PartName="/word/{name}.xml" ContentType="{WORD_TYPE}.{kind}+xml"/>"#
            )
        })
        .collect();
    add(
        "[Content_Types].xml",
        format!(
            r#"<Types xmlns="{TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{overrides}</Types>"#
        ),
    );
    add(
        "_rels/.rels",
        format!(
            r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>"#
        ),
    );
    let relationships: String = parts[1..]
        .iter()
        .map(|(name, ..)| {
            format!(r#"<Relationship Id="{name}" Type="{OFFICE}/{name}" Target="{name}.xml"/>"#)
        })
        .collect();
    add(
        "word/_rels/document.xml.rels",
        format!(r#"<Relationships xmlns="{PACKAGE}">{relationships}</Relationships>"#),
    );
    for (name, _, xml) in parts {
        add(
            &format!("word/{name}.xml"),
            format!("<w:{name} {W}>{xml}</w:{name}>"),
        );
    }
    archive.finish().unwrap()
}

fn read(content: &str, styles: bool) -> Pandoc {
    let file = docx_with_comment_and_note(content);
    read_file(&file, styles, &mut Context::pure()).unwrap()
}

fn read_file(file: &[u8], styles: bool, context: &mut Context) -> weavon_core::Result<Pandoc> {
    let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
        panic!("The DOCX reader reads bytes.");
    };
    let mut options = ReaderOptions::default();
    options.track_changes = TrackChanges::AllChanges;
    options.extensions = default_extensions("docx");
    if styles {
        options.extensions.enable(Extension::Styles);
    }
    reader.read(file, &options, context)
}

fn paragraph(document: &Pandoc) -> &[Inline] {
    let [Block::Para(inlines)] = document.blocks.as_slice() else {
        panic!("Expected one paragraph: {:?}", document.blocks);
    };
    inlines
}

fn first_comment(inlines: &[Inline]) -> Option<&[Inline]> {
    inlines.iter().find_map(|inline| match inline {
        Inline::Span(b) if b.0.classes.as_slice() == ["comment-start"] => Some(b.1.as_slice()),
        _ => None,
    })
}

fn comment_text(document: &Pandoc) -> &[Inline] {
    first_comment(paragraph(document)).expect("a comment-start span")
}

fn note(document: &Pandoc) -> &[Block] {
    match paragraph(document).last() {
        Some(Inline::Note(blocks)) => blocks,
        other => panic!("Expected a note: {other:?}"),
    }
}

fn oracle(content: &str, styles: bool) -> Pandoc {
    let executable = std::env::var_os("WEAVON_ORACLE_PANDOC").expect("Set WEAVON_ORACLE_PANDOC.");
    let from = if styles { "docx+styles" } else { "docx" };
    let mut process = Command::new(executable)
        .args(["-f", from, "--track-changes=all", "-t", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(&docx_with_comment_and_note(content))
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    json::from_json(std::str::from_utf8(&output.stdout).unwrap()).unwrap()
}

#[test]
fn a_comment_keeps_the_text_of_each_block() {
    let mut failures = Vec::new();
    for case in cases() {
        for (styles, want) in [(false, &case.plain), (true, &case.styled)] {
            let document = read(&case.content, styles);
            let got = comment_text(&document);
            if got != want.as_slice() {
                failures.push(format!(
                    "{}, styles {styles}:\n  want {want:?}\n  got  {got:?}",
                    case.name
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_note_keeps_its_paragraphs_apart() {
    let text = |value: &str| Block::Para(vec![s(value)]);
    let part = |class: &str, value: &str| {
        Block::div(Attr::new("", vec![class.into()], vec![]), vec![text(value)])
    };
    assert_eq!(
        note(&read(&definition_list(), false)),
        [
            part("Definition-Term", "term"),
            part("Definition", "a"),
            part("Definition", "b"),
        ]
    );

    let document = read(&captioned_table(), false);
    let [title, Block::Table(table)] = note(&document) else {
        panic!("Expected a paragraph and a table: {document:?}");
    };
    assert_eq!(*title, text("title"));
    assert!(table.caption.long.is_empty(), "{table:?}");
}

const NESTED_COMMENTS: usize = 6_000;

fn read_nested_comments(block: impl Fn(&str) -> String) {
    let mut comments = String::new();
    for id in 1..NESTED_COMMENTS {
        let next = format!(r#"<w:commentRangeStart w:id="{}"/>"#, id + 1);
        comments += &comment(id, &block(&next));
    }
    comments += &comment(NESTED_COMMENTS, &block(&run("last")));
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 8 * NESTED_COMMENTS;
    let deadline = Instant::now() + Duration::from_secs(3);
    context.set_deadline(Some(deadline));
    let document = read_file(&docx(comments, String::new()), false, &mut context).unwrap();
    assert!(Instant::now() < deadline, "the reader is too slow");

    let mut inlines = paragraph(&document);
    for _ in 0..NESTED_COMMENTS {
        inlines = first_comment(inlines).expect("a nested comment");
    }
    assert_eq!(inlines, [s("last")]);
    drop_deep(document);
}

#[test]
fn nested_comments_are_read_before_the_deadline() {
    let blocks: [fn(&str) -> String; 3] = [
        |runs| para("CommentText", runs),
        |runs| para("Heading1", runs),
        |runs| table(&[&[para("CommentText", runs)]]),
    ];
    for block in blocks {
        let thread = std::thread::Builder::new().stack_size(1 << 30);
        let reader = thread.spawn(move || read_nested_comments(block)).unwrap();
        reader.join().unwrap();
    }
}

#[test]
#[ignore = "Requires Pandoc 3.14."]
fn comments_and_notes_equal_the_oracle() {
    for case in cases() {
        for (styles, want) in [(false, &case.plain), (true, &case.styled)] {
            let expected = oracle(&case.content, styles);
            assert_eq!(comment_text(&expected), want.as_slice(), "{}", case.name);
            let got = read(&case.content, styles);
            assert_eq!(comment_text(&got), want.as_slice(), "{}", case.name);
        }
    }
    for content in [definition_list(), captioned_table()] {
        assert_eq!(note(&read(&content, false)), note(&oracle(&content, false)));
    }
}
