//! Where the reader finds the parts of a package, and the target of a
//! `w:hyperlink`. Each compat expectation is the output of
//! `pandoc -f docx -t native` of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for the same package.

#![allow(clippy::expect_used)]

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Attr, Block, Inline, Target};
use weavon_core::{CompatMode, Context, ReaderOptions, TrackChanges};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PR: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn rels(rows: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{PR}">{rows}</Relationships>"#
    )
}

fn rel(id: &str, kind: &str, target: &str) -> String {
    let mode = if kind == "hyperlink" {
        r#" TargetMode="External""#
    } else {
        ""
    };
    format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"{mode}/>"#)
}

fn document(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
    )
}

fn footnotes(text: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="{W}"><w:footnote w:id="1"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    )
}

fn styles(heading: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="{heading}"><w:name w:val="heading 1"/></w:style></w:styles>"#
    )
}

fn read(main: &str, parts: &[(&str, String)], mode: CompatMode) -> Vec<Block> {
    read_with(main, parts, mode, &ReaderOptions::default())
}

fn read_with(
    main: &str,
    parts: &[(&str, String)],
    mode: CompatMode,
    options: &ReaderOptions,
) -> Vec<Block> {
    let mut zip = ArchiveWriter::new();
    let root = rels(&rel("rId1", "officeDocument", main));
    zip.write_deflated("_rels/.rels", root.as_bytes())
        .expect("write entry");
    for (name, text) in parts {
        zip.write_deflated(name, text.as_bytes())
            .expect("write entry");
    }
    let bytes = zip.finish().expect("finish zip");
    let mut context = Context::pure();
    context.set_compat_mode(mode);
    crate::convert::read_docx(&bytes, options, &mut context)
        .expect("the package converts")
        .blocks
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para(inlines)
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn note(text: &str) -> Inline {
    Inline::Note(vec![para(vec![str(text)])])
}

fn heading() -> Block {
    Block::Header(Box::new((
        1,
        Attr::new("x", vec![], vec![]),
        vec![str("x"), note("fixed")],
    )))
}

fn link(text: &str, url: &str, title: &str) -> Inline {
    Inline::link(Attr::default(), vec![str(text)], Target::new(url, title))
}

const NOTE_REFERENCE: &str = r#"<w:p><w:pPr><w:pStyle w:val="H"/></w:pPr><w:r><w:t>x</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;

/// The relationships name `fn2.xml` and `st2.xml`; the fixed paths hold
/// other parts.
fn relationship_and_fixed_parts() -> Vec<(&'static str, String)> {
    vec![
        ("word/document.xml", document(NOTE_REFERENCE)),
        (
            "word/_rels/document.xml.rels",
            rels(
                &[
                    rel("rId5", "footnotes", "fn2.xml"),
                    rel("rId6", "styles", "st2.xml"),
                ]
                .concat(),
            ),
        ),
        ("word/footnotes.xml", footnotes("fixed")),
        ("word/fn2.xml", footnotes("related")),
        ("word/styles.xml", styles("H")),
        ("word/st2.xml", styles("other")),
    ]
}

#[test]
fn compat_reads_the_parts_of_the_main_document_at_their_fixed_paths() {
    let blocks = read(
        "word/document.xml",
        &relationship_and_fixed_parts(),
        CompatMode::Pandoc3_14,
    );
    assert_eq!(blocks, vec![heading()]);
}

#[test]
fn native_follows_the_relationships_of_the_main_document() {
    let blocks = read(
        "word/document.xml",
        &relationship_and_fixed_parts(),
        CompatMode::Native,
    );
    assert_eq!(blocks, vec![para(vec![str("x"), note("related")])]);
}

#[test]
fn compat_reads_notes_and_styles_with_no_document_relationships() {
    let parts = vec![
        ("word/document.xml", document(NOTE_REFERENCE)),
        ("word/footnotes.xml", footnotes("fixed")),
        ("word/styles.xml", styles("H")),
    ];
    let blocks = read("word/document.xml", &parts, CompatMode::Pandoc3_14);
    assert_eq!(blocks, vec![heading()]);
}

#[test]
fn compat_takes_the_relationships_of_a_moved_main_part_from_word() {
    let body = r#"<w:p><w:hyperlink r:id="rId9"><w:r><w:t>x</w:t></w:r></w:hyperlink></w:p>"#;
    let parts = vec![
        ("x/main.xml", document(body)),
        (
            "x/_rels/main.xml.rels",
            rels(&rel("rId9", "hyperlink", "https://x.example/")),
        ),
        (
            "word/_rels/main.xml.rels",
            rels(&rel("rId9", "hyperlink", "https://word.example/")),
        ),
    ];
    let blocks = read("x/main.xml", &parts, CompatMode::Pandoc3_14);
    assert_eq!(
        blocks,
        vec![para(vec![link("x", "https://word.example/", "")])]
    );
    let blocks = read("x/main.xml", &parts, CompatMode::Native);
    assert_eq!(
        blocks,
        vec![para(vec![link("x", "https://x.example/", "")])]
    );
}

const HYPERLINKS: &str = concat!(
    r#"<w:p><w:hyperlink r:id="rId99"><w:r><w:t>h1</w:t></w:r></w:hyperlink></w:p>"#,
    r#"<w:p><w:hyperlink w:anchor=""><w:r><w:t>h2</w:t></w:r></w:hyperlink></w:p>"#,
    r#"<w:p><w:hyperlink r:id="rId99" w:anchor="a" w:tooltip="t"><w:r><w:t>h3</w:t></w:r></w:hyperlink></w:p>"#,
    r#"<w:p><w:r><w:t>before</w:t></w:r><w:hyperlink><w:r><w:t>h4</w:t></w:r></w:hyperlink></w:p>"#,
    r#"<w:p><w:hyperlink r:id="rId6" w:anchor="a"><w:r><w:t>h5</w:t></w:r></w:hyperlink></w:p>"#,
);

fn hyperlinks(mode: CompatMode) -> Vec<Block> {
    let parts = vec![
        ("word/document.xml", document(HYPERLINKS)),
        (
            "word/_rels/document.xml.rels",
            rels(&rel("rId6", "hyperlink", "https://e.example/p")),
        ),
    ];
    read("word/document.xml", &parts, mode)
}

#[test]
fn compat_keeps_a_hyperlink_whose_relationship_is_missing() {
    assert_eq!(
        hyperlinks(CompatMode::Pandoc3_14),
        vec![
            para(vec![link("h1", "", "")]),
            para(vec![link("h2", "#", "")]),
            para(vec![link("h3", "", "t")]),
            para(vec![str("before")]),
            para(vec![link("h5", "https://e.example/p#a", "")]),
        ]
    );
}

#[test]
fn native_keeps_the_text_of_a_hyperlink_with_no_target() {
    assert_eq!(
        hyperlinks(CompatMode::Native),
        vec![
            para(vec![str("h1")]),
            para(vec![str("h2")]),
            para(vec![link("h3", "#a", "t")]),
            para(vec![str("beforeh4")]),
            para(vec![link("h5", "https://e.example/p#a", "")]),
        ]
    );
}

fn comment_end(id: &str, content: Vec<Inline>) -> Inline {
    Inline::span(
        Attr::new(
            "",
            vec!["comment-end".into()],
            vec![("comment-id".into(), id.into())],
        ),
        content,
    )
}

#[test]
fn compat_keeps_the_end_of_a_comment_that_has_no_definition() {
    let body = concat!(
        r#"<w:p><w:commentRangeStart w:id="5"/><w:r><w:t>x</w:t></w:r><w:commentRangeEnd w:id="5"/>"#,
        r#"<w:r><w:commentReference w:id="5"/></w:r><w:commentRangeEnd w:id="7"/></w:p>"#,
    );
    let parts = vec![("word/document.xml", document(body))];
    let mut options = ReaderOptions::default();
    options.track_changes = TrackChanges::AllChanges;
    assert_eq!(
        read_with(
            "word/document.xml",
            &parts,
            CompatMode::Pandoc3_14,
            &options
        ),
        vec![para(vec![
            str("x"),
            comment_end("5", vec![comment_end("7", vec![])])
        ])]
    );
    assert_eq!(
        read_with("word/document.xml", &parts, CompatMode::Native, &options),
        vec![para(vec![str("x")])]
    );
}
