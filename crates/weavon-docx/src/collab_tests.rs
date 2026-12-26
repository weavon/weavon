//! Tests of the native collaboration features (ADR 34 items 7, 12 and 13):
//! tracked changes, comment spans, callouts, table styles, reproducible
//! archives and Google Docs comment marks. Each compat test checks the
//! output that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> gives.

use std::collections::BTreeMap;

use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::callout::{Callout, CalloutKind};
use weavon_ast::diff::{DiffOptions, diff_documents};
use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Table};
use weavon_core::shared::stringify_blocks;
use weavon_core::{
    BinaryWriter, CompatMode, Context, Extension, PureHost, ReaderOptions, Timestamp, TrackChanges,
    WriterOptions,
};

use crate::reader_tests::{Parts, docx, read_with, run};

fn words(value: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, word) in value.split(' ').enumerate() {
        if index > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(word.into()));
    }
    out
}

fn para(value: &str) -> Block {
    Block::Para(words(value))
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Meta::default(),
        blocks,
    }
}

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Vec<u8> {
    let mut options = options.clone();
    options.native_features = context.compat_mode().is_native();
    crate::oracle_dump::writer_input(doc, &options, context, &[]);
    crate::writer::DocxWriter
        .write(doc, &options, context)
        .unwrap()
}

fn write_native(doc: &Pandoc) -> Vec<u8> {
    write(doc, &WriterOptions::default(), &mut native())
}

fn write_compat(doc: &Pandoc) -> Vec<u8> {
    write(doc, &WriterOptions::default(), &mut Context::pure())
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(name).unwrap().unwrap()).unwrap()
}

fn document_xml(bytes: &[u8]) -> String {
    part(bytes, "word/document.xml")
}

fn read_back(bytes: &[u8], track_changes: TrackChanges) -> Vec<Block> {
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    read_with(bytes, &options)
}

/// Returns the text of each block, for a comparison that does not depend on
/// the paragraph styles.
fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| stringify_blocks(std::slice::from_ref(block)).into_string())
        .collect()
}

/// Returns the text of each span with the class `class`, in document order.
fn span_texts(blocks: &[Block], class: &str) -> Vec<String> {
    struct Spans<'a>(&'a str, Vec<String>);
    impl Visitor for Spans<'_> {
        fn inline(&mut self, inline: &Inline) {
            if let Inline::Span(b) = inline
                && b.0.has_class(self.0)
            {
                self.1
                    .push(stringify_blocks(&[Block::Plain(b.1.clone())]).into_string());
            }
        }
    }
    let mut spans = Spans(class, Vec::new());
    query(&doc(blocks.to_vec()), &mut spans);
    spans.1
}

/// Returns the content of each `<tag …>…</tag>` element in `xml`.
fn elements<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag} ");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start..];
        let end = after.find(&close).unwrap();
        out.push(&after[..end]);
        rest = &after[end..];
    }
    out
}

/// Returns the `w:id` values of the change and comment marks in `xml`, in
/// document order.
fn mark_ids(xml: &str) -> Vec<u64> {
    let mut ids = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<w:") {
        rest = &rest[start + 3..];
        let name_end = rest.find([' ', '>', '/']).unwrap();
        let name = &rest[..name_end];
        if matches!(name, "ins" | "del" | "commentRangeStart")
            && let Some(value) = rest.strip_prefix(&format!("{name} w:id=\""))
        {
            ids.push(value[..value.find('"').unwrap()].parse().unwrap());
        }
    }
    ids
}

fn changed(class: &str, author: Option<&str>, inlines: Vec<Inline>) -> Inline {
    let pairs = author
        .map(|author| vec![("author".into(), author.into())])
        .unwrap_or_default();
    Inline::span(Attr::new("", vec![class.into()], pairs), inlines)
}

#[test]
fn diff_writes_word_redlines_that_read_back_as_tracked_changes() {
    let old = doc(vec![
        para("a red door"),
        para("an old paragraph"),
        Block::BulletList(vec![vec![Block::Plain(words("kept item"))]]),
    ]);
    let new = doc(vec![
        para("a blue door"),
        Block::header(2, Attr::default(), words("A new heading")),
        Block::BulletList(vec![
            vec![Block::Plain(words("kept item"))],
            vec![Block::Plain(words("new item"))],
        ]),
    ]);
    let options = DiffOptions {
        author: Some("Ann".into()),
        date: Some("2026-11-30T00:00:00Z".into()),
        word_level: true,
    };
    let diff = diff_documents(&old, &new, &options).document;
    let bytes = write_native(&diff);
    let xml = document_xml(&bytes);

    let insertions = elements(&xml, "w:ins");
    let deletions = elements(&xml, "w:del");
    assert!(!insertions.is_empty() && !deletions.is_empty(), "{xml}");
    for mark in insertions.iter().chain(&deletions) {
        assert!(
            mark.contains(r#"w:author="Ann" w:date="2026-11-30T00:00:00Z""#),
            "{mark}"
        );
    }
    for deletion in &deletions {
        assert!(!deletion.contains("<w:t>") && !deletion.contains("<w:t "));
    }
    assert!(xml.contains(r#"<w:delText xml:space="preserve">red</w:delText>"#));
    assert!(xml.contains(r#"<w:t xml:space="preserve">blue</w:t>"#));
    // The paragraph marks of added and removed paragraphs are tracked too.
    assert!(xml.contains("<w:rPr><w:del w:id="), "{xml}");
    assert!(xml.contains("<w:rPr><w:ins w:id="), "{xml}");

    // The added list item keeps its number and has no empty item before it.
    assert!(
        xml.contains(
            r#"<w:numPr><w:ilvl w:val="0" /><w:numId w:val="1001" /></w:numPr><w:rPr><w:ins w:id=""#
        ),
        "{xml}"
    );
    assert!(!xml.contains(r#"<w:numId w:val="1001" /></w:numPr></w:pPr></w:p>"#));

    let ids = mark_ids(&xml);
    assert!(ids.len() > 3);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");

    let all = read_back(&bytes, TrackChanges::AllChanges);
    let inserted = span_texts(&all, "insertion").concat();
    let deleted = span_texts(&all, "deletion").concat();
    assert!(inserted.contains("blue") && inserted.contains("A new heading"));
    assert!(inserted.contains("new item"));
    assert!(deleted.contains("red") && deleted.contains("an old paragraph"));
    assert_eq!(
        texts(&read_back(&bytes, TrackChanges::AcceptChanges)),
        texts(&new.blocks)
    );
    assert_eq!(
        texts(&read_back(&bytes, TrackChanges::RejectChanges)),
        ["a red door", "an old paragraph", "", "kept item"]
    );
}

#[test]
fn change_spans_default_the_author_and_take_the_fixed_date() {
    let source = doc(vec![Block::Para(vec![
        changed("insertion", None, words("added")),
        Inline::Space,
        changed(
            "deletion",
            Some("Bo"),
            vec![Inline::code(Attr::default(), "x".into())],
        ),
    ])]);
    let mut context = native();
    context.set_source_date_epoch(Some(86_400));
    let xml = document_xml(&write(&source, &WriterOptions::default(), &mut context));
    assert!(
        xml.contains(r#"w:author="unknown" w:date="1970-01-02T00:00:00Z">"#),
        "{xml}"
    );
    let deletion = elements(&xml, "w:del").concat();
    assert!(deletion.contains(r#"w:author="Bo""#), "{xml}");
    assert!(deletion.contains(">x</w:delText>"), "{xml}");

    // No fixed time: the change has no date.
    let xml = document_xml(&write_native(&source));
    assert!(xml.contains(r#"w:author="unknown">"#), "{xml}");
}

fn dated(class: &str, date: &str) -> Inline {
    Inline::span(
        Attr::new("", vec![class.into()], vec![("date".into(), date.into())]),
        words("x"),
    )
}

/// Returns the warning codes of `context`.
fn warning_codes(context: &Context) -> Vec<&str> {
    context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

#[test]
fn native_change_dates_must_be_iso_8601() {
    let cases = [
        ("2026-11-30T12:00:00Z", Some("2026-11-30T12:00:00Z")),
        (
            "2026-11-30T12:00:00+05:30",
            Some("2026-11-30T12:00:00+05:30"),
        ),
        (
            "2026-11-30T12:00:00-14:00",
            Some("2026-11-30T12:00:00-14:00"),
        ),
        ("2026-11-30T12:00:00.125Z", Some("2026-11-30T12:00:00.125Z")),
        ("2026-11-30T23:59:59", Some("2026-11-30T23:59:59")),
        ("2026-11-30", Some("2026-11-30T00:00:00Z")),
        ("2024-02-29", Some("2024-02-29T00:00:00Z")),
        ("yesterday", None),
        ("", None),
        ("2026-02-29", None),
        ("1900-02-29", None),
        ("2026-13-01", None),
        ("2026-11-31", None),
        ("26-11-30", None),
        ("2026-11-30T24:00:00Z", None),
        ("2026-11-30T12:00Z", None),
        ("2026-11-30 12:00:00Z", None),
        ("2026-11-30t12:00:00z", None),
        ("2026-11-30T12:00:00.Z", None),
        ("2026-11-30T12:00:00+15:00", None),
        ("2026-11-30T12:00:00+0530", None),
        ("2026-11-30T12:00:00Z ", None),
    ];
    for (date, expected) in cases {
        for class in ["insertion", "deletion"] {
            let source = doc(vec![Block::Para(vec![dated(class, date)])]);
            let mut context = native();
            let xml = document_xml(&write(&source, &WriterOptions::default(), &mut context));
            let tag = if class == "insertion" {
                "w:ins"
            } else {
                "w:del"
            };
            let mark = elements(&xml, tag).concat();
            let attribute = expected.map(|value| format!(r#" w:date="{value}""#));
            match &attribute {
                Some(attribute) => assert!(mark.contains(attribute), "{date}: {mark}"),
                None => assert!(!mark.contains("w:date="), "{date}: {mark}"),
            }
            let warnings = if expected.is_some() {
                Vec::new()
            } else {
                vec!["W_DOCX_INVALID_DATE"]
            };
            assert_eq!(warning_codes(&context), warnings, "{date}");
        }
    }
}

#[test]
fn an_invalid_date_has_one_warning_and_no_fixed_date() {
    let source = doc(vec![
        Block::Para(vec![
            dated("insertion", "yesterday"),
            Inline::Space,
            dated("deletion", "yesterday"),
        ]),
        Block::BulletList(vec![vec![Block::div(
            Attr::new(
                "",
                vec!["insertion".into()],
                vec![("date".into(), "yesterday".into())],
            ),
            vec![para("one"), para("two")],
        )]]),
    ]);
    let mut context = native();
    context.set_source_date_epoch(Some(86_400));
    let xml = document_xml(&write(&source, &WriterOptions::default(), &mut context));
    assert!(xml.contains("<w:ins ") && xml.contains("<w:del "), "{xml}");
    assert!(!xml.contains("w:date="), "{xml}");
    assert_eq!(warning_codes(&context), ["W_DOCX_INVALID_DATE"]);
    let diagnostic = &context.diagnostics()[0];
    assert!(
        diagnostic.message.contains("\"yesterday\""),
        "{diagnostic:?}"
    );
}

#[test]
fn compat_mode_keeps_dates_as_they_are() {
    let comment = |date: &str| {
        Inline::span(
            Attr::new(
                "",
                vec!["comment-start".into()],
                vec![
                    ("comment-id".into(), "0".into()),
                    ("date".into(), date.into()),
                ],
            ),
            words("c"),
        )
    };
    let source = doc(vec![Block::Para(vec![
        dated("insertion", "yesterday"),
        comment("someday"),
    ])]);
    let mut context = Context::pure();
    let bytes = write(&source, &WriterOptions::default(), &mut context);
    assert!(
        document_xml(&bytes).contains(r#"<w:ins w:id="1" w:author="unknown" w:date="yesterday">"#)
    );
    assert!(part(&bytes, "word/comments.xml").contains(r#"<w:comment w:id="0" w:date="someday">"#));
    assert!(context.diagnostics().is_empty());

    // Native mode checks a comment date and gives a comment with no author
    // the author `unknown`.
    let mut context = native();
    let bytes = write(&source, &WriterOptions::default(), &mut context);
    let comments = part(&bytes, "word/comments.xml");
    assert!(
        comments.contains(r#"w:author="unknown">"#) && !comments.contains("w:date="),
        "{comments}"
    );
    assert_eq!(
        warning_codes(&context),
        ["W_DOCX_INVALID_DATE", "W_DOCX_INVALID_DATE"]
    );
}

#[test]
fn x_criticmarkup_turns_on_tracked_changes_without_native_mode() {
    let source = doc(vec![Block::Para(vec![changed(
        "deletion",
        None,
        words("gone"),
    )])]);
    let mut options = WriterOptions::default();
    options.extensions.enable(Extension::XCriticmarkup);
    let xml = document_xml(&write(&source, &options, &mut Context::pure()));
    assert!(xml.contains("<w:delText"), "{xml}");
}

#[test]
fn diff_tracks_inline_and_display_math_without_stray_zwsp() {
    use weavon_ast::MathType;

    let old = doc(vec![Block::Para(vec![Inline::Math(
        MathType::InlineMath,
        "x^2".into(),
    )])]);
    let new = doc(vec![Block::Para(vec![Inline::Math(
        MathType::InlineMath,
        "x^3".into(),
    )])]);
    let diff = diff_documents(&old, &new, &DiffOptions::default()).document;
    let bytes = write_native(&diff);
    let xml = document_xml(&bytes);
    assert!(!xml.contains('\u{200b}'), "{xml}");
    let deletions = elements(&xml, "w:del").concat();
    let insertions = elements(&xml, "w:ins").concat();
    assert!(deletions.contains("<m:oMath>"), "{xml}");
    assert!(insertions.contains("<m:oMath>"), "{xml}");
    assert_eq!(xml.matches("<m:oMath>").count(), 2, "{xml}");
    let accepted = read_back(&bytes, TrackChanges::AcceptChanges);
    assert_eq!(
        accepted,
        vec![Block::Para(vec![Inline::Math(
            MathType::InlineMath,
            "x^{3}".into()
        )])]
    );
    let rejected = read_back(&bytes, TrackChanges::RejectChanges);
    assert_eq!(
        rejected,
        vec![Block::Para(vec![Inline::Math(
            MathType::InlineMath,
            "x^{2}".into()
        )])]
    );

    let block_diff = diff_documents(
        &old,
        &new,
        &DiffOptions {
            word_level: false,
            ..DiffOptions::default()
        },
    )
    .document;
    let bytes = write_native(&block_diff);
    let xml = document_xml(&bytes);
    assert!(!xml.contains('\u{200b}'), "{xml}");
    assert!(
        elements(&xml, "w:del").concat().contains("<m:oMath>"),
        "{xml}"
    );
    assert!(
        elements(&xml, "w:ins").concat().contains("<m:oMath>"),
        "{xml}"
    );
    assert_eq!(
        read_back(&bytes, TrackChanges::AcceptChanges),
        vec![Block::Para(vec![Inline::Math(
            MathType::InlineMath,
            "x^{3}".into()
        )])]
    );

    let old_display = doc(vec![Block::Para(vec![Inline::Math(
        MathType::DisplayMath,
        "a+b".into(),
    )])]);
    let new_display = doc(vec![Block::Para(vec![Inline::Math(
        MathType::DisplayMath,
        "a+c".into(),
    )])]);
    let display_diff = diff_documents(&old_display, &new_display, &DiffOptions::default()).document;
    let bytes = write_native(&display_diff);
    let xml = document_xml(&bytes);
    assert!(
        elements(&xml, "w:del").concat().contains("<m:oMathPara>"),
        "{xml}"
    );
    assert!(
        elements(&xml, "w:ins").concat().contains("<m:oMathPara>"),
        "{xml}"
    );
    assert_eq!(
        read_back(&bytes, TrackChanges::AcceptChanges),
        vec![Block::Para(vec![Inline::Math(
            MathType::DisplayMath,
            "a + c".into()
        )])]
    );
    assert_eq!(
        read_back(&bytes, TrackChanges::RejectChanges),
        vec![Block::Para(vec![Inline::Math(
            MathType::DisplayMath,
            "a + b".into()
        )])]
    );
}

#[test]
fn heading_style_survives_after_deleted_paragraph_in_compat_and_native() {
    let old = doc(vec![
        para("Removed intro."),
        Block::header(2, Attr::new("terms", vec![], vec![]), words("Terms")),
    ]);
    let new = doc(vec![Block::header(
        2,
        Attr::new("terms", vec![], vec![]),
        words("Terms"),
    )]);
    let diff = diff_documents(&old, &new, &DiffOptions::default()).document;
    let bytes = write_native(&diff);

    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut options = ReaderOptions::default();
        options.track_changes = TrackChanges::AcceptChanges;
        let back =
            crate::oracle_dump::read_docx(&bytes, &options, &mut Context::pure().with_compat(mode))
                .unwrap();
        assert_eq!(back.blocks.len(), 1, "{mode:?}: {:?}", back.blocks);
        let Block::Header(h) = &back.blocks[0] else {
            panic!(
                "Expected Header after deleted paragraph in {mode:?}, got {:?}",
                back.blocks
            );
        };
        assert_eq!(h.0, 2);
        assert_eq!(h.2, words("Terms"));
    }

    let old_list = doc(vec![Block::BulletList(vec![vec![Block::Plain(words(
        "kept item",
    ))]])]);
    let new_list = doc(vec![
        Block::header(2, Attr::new("added", vec![], vec![]), words("Added")),
        Block::BulletList(vec![vec![Block::Plain(words("kept item"))]]),
    ]);
    let diff_list = diff_documents(&old_list, &new_list, &DiffOptions::default()).document;
    let bytes_list = write_native(&diff_list);
    let rejected = read_back(&bytes_list, TrackChanges::RejectChanges);
    assert!(
        matches!(rejected.as_slice(), [Block::Header(h), Block::BulletList(_)] if h.2.is_empty()),
        "{rejected:?}"
    );
}

#[test]
fn surviving_heading_with_deleted_mark_before_next_heading_keeps_both_headings() {
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr>
        <w:pStyle w:val="Heading1"/>
        <w:rPr><w:del w:id="1" w:author="Ada"/></w:rPr>
      </w:pPr>
      <w:r><w:t>First</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading2"/></w:pPr>
      <w:r><w:t>Second</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;
    let styles = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style>
</w:styles>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
    let types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;
    let mut writer = weavon_archive::zip::ArchiveWriter::with_input_limit(1 << 20);
    for (name, bytes) in [
        ("[Content_Types].xml", types.as_slice()),
        ("_rels/.rels", rels.as_slice()),
        ("word/_rels/document.xml.rels", doc_rels.as_slice()),
        ("word/styles.xml", styles.as_slice()),
        ("word/document.xml", document.as_slice()),
    ] {
        writer.write_deflated(name, bytes).unwrap();
    }
    let bytes = writer.finish().unwrap();

    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut options = ReaderOptions::default();
        options.track_changes = TrackChanges::AcceptChanges;
        let back =
            crate::oracle_dump::read_docx(&bytes, &options, &mut Context::pure().with_compat(mode))
                .unwrap();
        assert_eq!(back.blocks.len(), 2, "{mode:?}: {:?}", back.blocks);
        let Block::Header(first) = &back.blocks[0] else {
            panic!("expected first Header in {mode:?}: {:?}", back.blocks);
        };
        let Block::Header(second) = &back.blocks[1] else {
            panic!("expected second Header in {mode:?}: {:?}", back.blocks);
        };
        assert_eq!(first.0, 1);
        assert_eq!(first.2, words("First"));
        assert_eq!(second.0, 2);
        assert_eq!(second.2, words("Second"));
    }
}

#[test]
fn a_deleted_mark_before_a_heading_keeps_the_body_text_only_in_native_mode() {
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr>
        <w:rPr><w:del w:id="1" w:author="Ada"/></w:rPr>
      </w:pPr>
      <w:r><w:t>Body text</w:t></w:r>
      <w:del w:id="2" w:author="Ada"><w:r><w:delText> removed</w:delText></w:r></w:del>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading2"/></w:pPr>
      <w:r><w:t>Next Section</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#;
    let styles = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style>
</w:styles>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
    let types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;
    let mut writer = weavon_archive::zip::ArchiveWriter::with_input_limit(1 << 20);
    for (name, bytes) in [
        ("[Content_Types].xml", types.as_slice()),
        ("_rels/.rels", rels.as_slice()),
        ("word/_rels/document.xml.rels", doc_rels.as_slice()),
        ("word/styles.xml", styles.as_slice()),
        ("word/document.xml", document.as_slice()),
    ] {
        writer.write_deflated(name, bytes).unwrap();
    }
    let bytes = writer.finish().unwrap();

    for (mode, kept) in [
        (CompatMode::Pandoc3_14, vec![]),
        (CompatMode::Native, vec![para("Body text")]),
    ] {
        let mut options = ReaderOptions::default();
        options.track_changes = TrackChanges::AcceptChanges;
        let back =
            crate::oracle_dump::read_docx(&bytes, &options, &mut Context::pure().with_compat(mode))
                .unwrap();
        let (heading, before) = back.blocks.split_last().unwrap();
        assert_eq!(before, kept.as_slice(), "{mode:?}");
        let Block::Header(h) = heading else {
            panic!(
                "expected the last block to remain Header in {mode:?}: {:?}",
                back.blocks
            );
        };
        assert_eq!(h.0, 2);
        assert_eq!(h.2, words("Next Section"));
    }
}

fn keep_me() -> Pandoc {
    doc(vec![Block::Para(vec![
        Inline::Str("Text".into()),
        Inline::Space,
        Inline::span(
            Attr::new("", vec!["comment".into()], Vec::new()),
            words("keep me"),
        ),
    ])])
}

#[test]
fn comment_spans_write_word_comments_in_native_mode_and_stay_text_in_compat() {
    let bytes = write(&keep_me(), &WriterOptions::default(), &mut Context::pure());
    let xml = document_xml(&bytes);
    assert!(xml.contains(">keep me</w:t>"), "{xml}");
    assert!(!xml.contains("<w:comment"), "{xml}");
    let blocks = read_back(&bytes, TrackChanges::AllChanges);
    assert_eq!(texts(&blocks), ["Text keep me"]);

    let bytes = write(&keep_me(), &WriterOptions::default(), &mut native());
    let xml = document_xml(&bytes);
    assert!(!xml.contains("keep me"), "{xml}");
    assert!(xml.contains("<w:commentRangeStart "), "{xml}");
    assert!(xml.contains("<w:commentRangeEnd "), "{xml}");
    assert!(xml.contains("<w:commentReference "), "{xml}");
    assert!(part(&bytes, "word/comments.xml").contains(">keep me</w:t>"));
    assert_eq!(
        span_texts(
            &read_back(&bytes, TrackChanges::AllChanges),
            "comment-start"
        ),
        ["keep me"]
    );
    assert_eq!(
        texts(&read_back(&bytes, TrackChanges::AcceptChanges)),
        ["Text"]
    );
}

#[test]
fn x_criticmarkup_comment_spans_write_word_comments() {
    let comment = Inline::span(
        Attr::new(
            "",
            vec!["comment".into()],
            vec![
                ("author".into(), "Cy".into()),
                ("date".into(), "2026-11-30T00:00:00Z".into()),
            ],
        ),
        words("Check this"),
    );
    let source = doc(vec![Block::Para(vec![
        Inline::Str("Text".into()),
        comment,
        changed("insertion", None, words("more")),
    ])]);
    let mut options = WriterOptions::default();
    options.extensions.enable(Extension::XCriticmarkup);
    let bytes = write(&source, &options, &mut native());
    let xml = document_xml(&bytes);
    assert!(!xml.contains("Check"), "{xml}");
    let comments = part(&bytes, "word/comments.xml");
    let start = xml.find("<w:commentRangeStart w:id=\"").unwrap();
    let id = &xml[start + 27..start + 27 + xml[start + 27..].find('"').unwrap()];
    assert!(xml.contains(&format!(
        r#"<w:commentRangeStart w:id="{id}" /><w:commentRangeEnd w:id="{id}" />"#
    )));
    assert!(xml.contains(&format!(r#"<w:commentReference w:id="{id}" />"#)));
    assert!(comments.contains(&format!(
        r#"<w:comment w:id="{id}" w:author="Cy" w:date="2026-11-30T00:00:00Z">"#
    )));
    assert!(comments.contains("Check"));
    assert!(part(&bytes, "[Content_Types].xml").contains(
        r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml" />"#
    ));
    let rels = part(&bytes, "word/_rels/document.xml.rels");
    assert!(
        rels.contains(r#"relationships/comments" Id="rId1" Target="comments.xml" />"#),
        "{rels}"
    );
    let ids = mark_ids(&xml);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");

    let blocks = read_back(&bytes, TrackChanges::AllChanges);
    assert_eq!(span_texts(&blocks, "comment-start"), ["Check this"]);

    // `[keep me]{.comment}` is a Word comment in compat mode too.
    let bytes = write(&keep_me(), &options, &mut Context::pure());
    assert!(!document_xml(&bytes).contains("keep me"));
    assert!(part(&bytes, "word/comments.xml").contains(">keep me</w:t>"));
}

#[test]
fn comment_start_and_end_pairs_get_new_ids_in_native_mode() {
    let start = Inline::span(
        Attr::new(
            "",
            vec!["comment-start".into()],
            vec![("comment-id".into(), "0".into())],
        ),
        words("note"),
    );
    let end = Inline::span(
        Attr::new(
            "",
            vec!["comment-end".into()],
            vec![("comment-id".into(), "0".into())],
        ),
        Vec::new(),
    );
    let source = doc(vec![Block::Para(vec![
        changed("insertion", None, vec![start, Inline::Str("x".into())]),
        Inline::Str("y".into()),
        end,
    ])]);
    let bytes = write_native(&source);
    let xml = document_xml(&bytes);
    let ids = mark_ids(&xml);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    assert_eq!(xml.matches("<w:commentRangeEnd ").count(), 1);
    let blocks = read_back(&bytes, TrackChanges::AllChanges);
    assert_eq!(span_texts(&blocks, "comment-start"), ["note"]);
    assert_eq!(span_texts(&blocks, "comment-end").len(), 1);
}

#[test]
fn native_callouts_are_shaded_tables_with_a_left_border() {
    let mut callout = Callout::new(CalloutKind::Warning, vec![para("Mind the gap")]);
    callout.title = Some("Careful".into());
    let source = doc(vec![callout.into_block()]);
    let xml = document_xml(&write_native(&source));
    assert!(
        xml.contains(
            r#"<w:tblBorders><w:left w:val="single" w:sz="18" w:space="0" w:color="FF9100" /></w:tblBorders>"#
        ),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:shd w:val="clear" w:color="auto" w:fill="FFF4E5" />"#));
    assert!(xml.contains(r#"<w:b /><w:bCs /></w:rPr><w:t xml:space="preserve">Careful</w:t>"#));
    assert!(xml.contains("Mind"));
    let title = xml.find("Careful").unwrap();
    assert!(title < xml.find("Mind").unwrap());

    // A callout with no title gets the kind name.
    let source = doc(vec![
        Callout::new(CalloutKind::Note, vec![para("Body")]).into_block(),
    ]);
    assert!(document_xml(&write_native(&source)).contains(">Note</w:t>"));

    // Compat mode writes the div as Pandoc does.
    let compat = document_xml(&write_compat(&source));
    assert!(!compat.contains("<w:tbl>") && !compat.contains(">Note</w:t>"));
}

fn simple_table(attr: Attr) -> Block {
    Block::Table(Box::new(Table {
        attr,
        col_specs: vec![Default::default()],
        bodies: vec![weavon_ast::TableBody {
            body: vec![weavon_ast::Row {
                cells: vec![weavon_ast::Cell {
                    content: vec![Block::Plain(words("cell"))],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }))
}

#[test]
fn native_tables_take_the_custom_style_or_the_metadata_default() {
    let custom = Attr::new(
        "",
        Vec::new(),
        vec![("custom-style".into(), "MyGridTable".into())],
    );
    let mut source = doc(vec![simple_table(custom), simple_table(Attr::default())]);
    source.meta.0.insert(
        "default-table-style".into(),
        MetaValue::MetaString("House Table".into()),
    );
    let bytes = write_native(&source);
    let xml = document_xml(&bytes);
    let styles: Vec<_> = xml
        .match_indices(r#"<w:tblStyle w:val=""#)
        .map(|(index, prefix)| {
            let rest = &xml[index + prefix.len()..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    assert_eq!(styles, ["MyGridTable", "HouseTable"]);
    assert!(part(&bytes, "word/styles.xml").contains(r#"<w:name w:val="House Table" />"#));

    // Compat mode keeps the `Table` style for a table with no custom style.
    let xml = document_xml(&write_compat(&source));
    assert!(xml.contains(r#"<w:tblStyle w:val="MyGridTable" />"#));
    assert!(xml.contains(r#"<w:tblStyle w:val="Table" />"#));
    assert!(!xml.contains("HouseTable"));
}

fn host_context(mode: CompatMode, seconds: i64, epoch: Option<&str>) -> Context {
    let mut environment = BTreeMap::new();
    if let Some(epoch) = epoch {
        environment.insert("SOURCE_DATE_EPOCH".into(), epoch.into());
    }
    let host = PureHost {
        time: Timestamp {
            unix_seconds: seconds,
            ..Timestamp::default()
        },
        environment,
        ..PureHost::default()
    };
    Context::new(Box::new(host)).with_compat(mode)
}

#[test]
fn source_date_epoch_gives_byte_identical_archives() {
    let source = doc(vec![
        para("Same bytes"),
        Block::Para(vec![changed("insertion", None, words("tracked"))]),
    ]);
    let options = WriterOptions::default();
    let first = write(
        &source,
        &options,
        &mut host_context(CompatMode::Native, 1_000, Some("1700000000")),
    );
    let second = write(
        &source,
        &options,
        &mut host_context(CompatMode::Native, 2_000_000, Some("1700000000")),
    );
    assert_eq!(first, second);
    let core = part(&first, "docProps/core.xml");
    assert!(core.contains(
        r#"<dcterms:created xsi:type="dcterms:W3CDTF">2023-11-14T22:13:20Z</dcterms:created>"#
    ));
    assert!(core.contains(
        r#"<dcterms:modified xsi:type="dcterms:W3CDTF">2023-11-14T22:13:20Z</dcterms:modified>"#
    ));
    assert!(document_xml(&first).contains(r#"w:date="2023-11-14T22:13:20Z""#));

    // The fixed time of the context comes before the host variable.
    let mut context = host_context(CompatMode::Native, 5, Some("1700000000"));
    context.set_source_date_epoch(Some(0));
    let pinned = write(&source, &options, &mut context);
    assert!(part(&pinned, "docProps/core.xml").contains("1970-01-01T00:00:00Z"));

    // With no fixed time, the host clock gives the time.
    let first = write(
        &source,
        &options,
        &mut host_context(CompatMode::Native, 0, None),
    );
    let second = write(
        &source,
        &options,
        &mut host_context(CompatMode::Native, 86_400 * 400, None),
    );
    assert_ne!(first, second);
}

#[test]
fn compat_mode_reads_source_date_epoch_as_before() {
    let source = doc(vec![para("x")]);
    let options = WriterOptions::default();
    let first = write(
        &source,
        &options,
        &mut host_context(CompatMode::Pandoc3_14, 1, Some("86400")),
    );
    let second = write(
        &source,
        &options,
        &mut host_context(CompatMode::Pandoc3_14, 2, Some("86400")),
    );
    assert_eq!(first, second);
    assert!(part(&first, "docProps/core.xml").contains("1970-01-02T00:00:00Z"));
}

#[test]
fn compat_mode_writes_change_spans_as_pandoc_does() {
    let comment = Inline::span(
        Attr::new("", vec!["comment".into()], Vec::new()),
        words("c"),
    );
    let marked = doc(vec![
        Block::Para(vec![
            changed("insertion", Some("A"), words("in")),
            Inline::Space,
            changed("deletion", None, words("out")),
            changed("insertion", None, Vec::new()),
            comment,
        ]),
        Block::div(
            Attr::new("", vec!["deletion".into()], Vec::new()),
            vec![para("old")],
        ),
    ]);
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(86_400));
    let xml = document_xml(&write(&marked, &WriterOptions::default(), &mut context));
    let space = r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#;
    assert!(
        xml.contains(&format!(
            concat!(
                r#"<w:ins w:id="1" w:author="A"><w:r><w:t xml:space="preserve">in</w:t></w:r></w:ins>{space}"#,
                r#"<w:del w:id="1" w:author="unknown"><w:r><w:delText xml:space="preserve">out</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="2" w:author="unknown" />"#,
                r#"<w:r><w:t xml:space="preserve">c</w:t></w:r>"#,
            ),
            space = space
        )),
        "{xml}"
    );
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does not track divs or paragraph marks, and adds no date.
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">old</w:t>"#),
        "{xml}"
    );
    assert_eq!(xml.matches("<w:del ").count(), 1, "{xml}");
    assert!(
        !xml.contains("w:date=") && !xml.contains("<w:rPr><w:ins"),
        "{xml}"
    );
}

const GOOGLE_COMMENTS: &str = concat!(
    r#"<w:comment w:id="0" w:author="Gail" w:date="2026-01-02T03:04:05Z"><w:p><w:r><w:t>first</w:t></w:r></w:p></w:comment>"#,
    r#"<w:comment w:id="1" w:author="Hal"><w:p><w:r><w:t>second</w:t></w:r></w:p></w:comment>"#,
);

fn ins(inner: &str) -> String {
    format!(r#"<w:ins w:id="90" w:author="Gail" w:date="2026-01-02T03:04:05Z">{inner}</w:ins>"#)
}

fn del(inner: &str) -> String {
    format!(r#"<w:del w:id="91" w:author="Gail">{inner}</w:del>"#)
}

fn start(id: u8) -> String {
    format!(r#"<w:commentRangeStart w:id="{id}"/>"#)
}

fn end(id: u8) -> String {
    format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#)
}

fn deleted_run(value: &str) -> String {
    format!(r#"<w:r><w:delText xml:space="preserve">{value}</w:delText></w:r>"#)
}

fn read_google(body: &str, mode: CompatMode, track_changes: TrackChanges) -> Vec<Block> {
    let parts = Parts {
        comments: GOOGLE_COMMENTS,
        ..Parts::default()
    };
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    options.native_features = mode.is_native();
    crate::oracle_dump::read_docx(
        &docx(body, &parts),
        &options,
        &mut Context::pure().with_compat(mode),
    )
    .unwrap()
    .blocks
}

/// Returns the `comment-id` values of the comment marks with `class`.
fn comment_ids(blocks: &[Block], class: &str) -> Vec<String> {
    struct Ids<'a>(&'a str, Vec<String>);
    impl Visitor for Ids<'_> {
        fn inline(&mut self, inline: &Inline) {
            if let Inline::Span(b) = inline
                && b.0.has_class(self.0)
            {
                self.1
                    .push(b.0.get("comment-id").unwrap_or_default().to_owned());
            }
        }
    }
    let mut ids = Ids(class, Vec::new());
    query(&doc(blocks.to_vec()), &mut ids);
    ids.1
}

#[test]
fn google_docs_comments_that_cross_tracked_changes_keep_their_text() {
    // Comment 0 starts in an insertion and ends after it. Comment 1 starts in
    // a deletion and ends in the next paragraph.
    let body = format!(
        "<w:p>{}{}{}</w:p><w:p>{}{}</w:p>",
        ins(&format!("{}{}{}", run("new "), start(0), run("words"))),
        del(&format!("{}{}{}", start(1), deleted_run("old"), end(0))),
        run(" tail"),
        run("next"),
        end(1),
    );
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let blocks = read_google(&body, mode, TrackChanges::AllChanges);
        assert_eq!(span_texts(&blocks, "comment-start"), ["first", "second"]);
        assert_eq!(comment_ids(&blocks, "comment-end"), ["0", "1"]);
        assert_eq!(span_texts(&blocks, "insertion"), ["new firstwords"]);
        assert_eq!(span_texts(&blocks, "deletion"), ["secondold"]);
        assert_eq!(
            texts(&read_google(&body, mode, TrackChanges::AcceptChanges)),
            ["new words tail", "next"]
        );
        assert_eq!(
            texts(&read_google(&body, mode, TrackChanges::RejectChanges)),
            ["old tail", "next"]
        );

        // The marks survive a native write and a second read.
        let source = doc(blocks);
        let bytes = write_native(&source);
        let xml = document_xml(&bytes);
        assert_eq!(xml.matches("<w:commentRangeStart ").count(), 2);
        assert_eq!(xml.matches("<w:commentRangeEnd ").count(), 2);
        assert_eq!(xml.matches("<w:commentReference ").count(), 2);
        let again = read_back(&bytes, TrackChanges::AllChanges);
        assert_eq!(span_texts(&again, "comment-start"), ["first", "second"]);
        assert_eq!(comment_ids(&again, "comment-end").len(), 2);
    }
}

#[test]
fn google_docs_comment_marks_outside_paragraphs_join_the_next_paragraph() {
    // Google Docs puts a mark between paragraphs and in table cells.
    let body = format!(
        "{}<w:p>{}</w:p>{}<w:tbl><w:tr><w:tc>{}<w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p>{}{}</w:p>",
        start(0),
        run("a"),
        end(0),
        start(1),
        run("cell"),
        run("b"),
        end(1),
    );
    // Compat mode drops the loose marks, as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does, and keeps the
    // end of comment 1 with no start.
    let compat = read_google(&body, CompatMode::Pandoc3_14, TrackChanges::AllChanges);
    assert!(span_texts(&compat, "comment-start").is_empty());
    assert_eq!(comment_ids(&compat, "comment-end"), ["1"]);

    let native = read_google(&body, CompatMode::Native, TrackChanges::AllChanges);
    assert_eq!(span_texts(&native, "comment-start"), ["first", "second"]);
    assert_eq!(comment_ids(&native, "comment-end"), ["0", "1"]);
    assert_eq!(texts(&native)[0], "firsta");
}

#[test]
fn unmatched_comment_ends_go_away_in_native_mode() {
    let body = format!(
        "<w:p>{}{}{}{}</w:p><w:p>{}</w:p>",
        run("x"),
        end(0),
        start(1),
        run("y"),
        end(1)
    );
    let compat = read_google(&body, CompatMode::Pandoc3_14, TrackChanges::AllChanges);
    assert_eq!(comment_ids(&compat, "comment-end"), ["0", "1"]);
    let native = read_google(&body, CompatMode::Native, TrackChanges::AllChanges);
    assert_eq!(comment_ids(&native, "comment-end"), ["1"]);
    assert_eq!(comment_ids(&native, "comment-start"), ["1"]);
}

#[test]
fn comments_in_tracked_changes_are_not_lost_when_nested() {
    // A comment in an insertion in a deletion, and a comment that starts in
    // a deletion and has no end.
    let body = format!(
        "<w:p>{}{}</w:p>",
        del(&ins(&format!("{}{}", start(0), run("n")))),
        del(&format!("{}{}", start(1), deleted_run("z"))),
    );
    let blocks = read_google(&body, CompatMode::Native, TrackChanges::AllChanges);
    assert_eq!(span_texts(&blocks, "comment-start"), ["first", "second"]);
    let bytes = write_native(&doc(blocks));
    let xml = document_xml(&bytes);
    // The writer never nests one change element in another.
    for deletion in elements(&xml, "w:del") {
        assert!(!deletion.contains("<w:ins "), "{xml}");
    }
    assert_eq!(
        span_texts(
            &read_back(&bytes, TrackChanges::AllChanges),
            "comment-start"
        ),
        ["first", "second"]
    );
}

fn two_col_table(head: (&str, &str), body_rows: Vec<weavon_ast::Row>) -> Block {
    use weavon_ast::{
        Alignment, Caption, Cell, ColSpec, ColWidth, Row, TableBody, TableFoot, TableHead,
    };

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: if text.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(words(text))]
        },
    };
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell(head.0), cell(head.1)],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: body_rows,
        }],
        foot: TableFoot::default(),
    }))
}

fn two_col_row(class: Option<&str>, a: &str, b: &str) -> weavon_ast::Row {
    use weavon_ast::{Alignment, Cell, Row};

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: if text.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(words(text))]
        },
    };
    let classes = class.into_iter().map(Into::into).collect();
    Row {
        attr: Attr::new("", classes, Vec::new()),
        cells: vec![cell(a), cell(b)],
    }
}

fn read_native_blocks(bytes: &[u8], track_changes: TrackChanges) -> Vec<Block> {
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    options.native_features = true;
    crate::convert::read_docx(bytes, &options, &mut native())
        .unwrap()
        .blocks
}

fn native_body_row_count(bytes: &[u8], track_changes: TrackChanges) -> usize {
    let blocks = read_native_blocks(bytes, track_changes);
    let [Block::Table(tbl)] = blocks.as_slice() else {
        panic!("expected one table, got {blocks:?}");
    };
    tbl.bodies[0].body.len()
}

#[test]
fn marked_table_rows_emit_trpr_change_marks_and_native_accept_reject_drops_rows() {
    for (a, b) in [("3", "4"), ("", "")] {
        let added = doc(vec![two_col_table(
            ("a", "b"),
            vec![
                two_col_row(None, "1", "2"),
                two_col_row(Some("insertion"), a, b),
            ],
        )]);
        let added_bytes = write_native(&added);
        let added_xml = document_xml(&added_bytes);
        assert!(
            added_xml.contains("<w:trPr><w:ins "),
            "expected <w:trPr><w:ins .../> on added row ({a},{b}):\n{added_xml}"
        );
        assert_eq!(
            native_body_row_count(&added_bytes, TrackChanges::RejectChanges),
            1
        );
        assert_eq!(
            native_body_row_count(&added_bytes, TrackChanges::AcceptChanges),
            2
        );

        let removed = doc(vec![two_col_table(
            ("a", "b"),
            vec![
                two_col_row(None, "1", "2"),
                two_col_row(Some("deletion"), a, b),
            ],
        )]);
        let removed_bytes = write_native(&removed);
        let removed_xml = document_xml(&removed_bytes);
        assert!(
            removed_xml.contains("<w:trPr><w:del "),
            "expected <w:trPr><w:del .../> on deleted row ({a},{b}):\n{removed_xml}"
        );
        assert_eq!(
            native_body_row_count(&removed_bytes, TrackChanges::AcceptChanges),
            1
        );
        assert_eq!(
            native_body_row_count(&removed_bytes, TrackChanges::RejectChanges),
            2
        );
    }

    let only_para = doc(vec![para("after")]);
    let del_table_diff = diff_documents(
        &doc(vec![
            two_col_table(("a", "b"), vec![two_col_row(None, "1", "2")]),
            para("after"),
        ]),
        &only_para,
        &DiffOptions::default(),
    )
    .document;
    let del_table_bytes = write_native(&del_table_diff);
    let del_table_xml = document_xml(&del_table_bytes);
    assert!(
        del_table_xml.contains(r#"<w:trPr><w:tblHeader w:val="on" /><w:del "#),
        "expected tblHeader before w:del on deleted header row:\n{del_table_xml}"
    );
    let accepted = read_native_blocks(&del_table_bytes, TrackChanges::AcceptChanges);
    assert!(
        !accepted.iter().any(|b| matches!(b, Block::Table(_))),
        "accepting a deleted table must leave no empty table: {accepted:?}"
    );
}

#[test]
fn clearing_or_filling_every_cell_in_existing_row_keeps_row_on_accept_and_reject() {
    let full = doc(vec![two_col_table(
        ("H1", "H2"),
        vec![two_col_row(None, "A", "B"), two_col_row(None, "C", "D")],
    )]);
    let blank = doc(vec![two_col_table(
        ("H1", "H2"),
        vec![two_col_row(None, "A", "B"), two_col_row(None, "", "")],
    )]);

    let cleared = diff_documents(&full, &blank, &DiffOptions::default()).document;
    let cleared_bytes = write_native(&cleared);
    let cleared_xml = document_xml(&cleared_bytes);
    assert!(
        !cleared_xml.contains("<w:trPr><w:del ") && !cleared_xml.contains("<w:trPr><w:ins "),
        "clearing cells in an existing row must not emit row deletion mark:\n{cleared_xml}"
    );
    assert_eq!(
        native_body_row_count(&cleared_bytes, TrackChanges::AcceptChanges),
        2
    );
    assert_eq!(
        native_body_row_count(&cleared_bytes, TrackChanges::RejectChanges),
        2
    );

    let filled = diff_documents(&blank, &full, &DiffOptions::default()).document;
    let filled_bytes = write_native(&filled);
    let filled_xml = document_xml(&filled_bytes);
    assert!(
        !filled_xml.contains("<w:trPr><w:ins ") && !filled_xml.contains("<w:trPr><w:del "),
        "filling cells in an existing row must not emit row insertion mark:\n{filled_xml}"
    );
    assert_eq!(
        native_body_row_count(&filled_bytes, TrackChanges::AcceptChanges),
        2
    );
    assert_eq!(
        native_body_row_count(&filled_bytes, TrackChanges::RejectChanges),
        2
    );
}
