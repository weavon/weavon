//! The parts that `weavon_docx::edit` finds through the relationships of a
//! package.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::collections::BTreeMap;

use edit_support::{content_types, paragraph, relationship_part, xml_part, zip};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_docx::edit::{
    EditScope, EditTarget, FillOptions, TemplateValue, TextEdit, edit_docx_text,
    fill_docx_template, index_docx, lint_docx_template,
};

const MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const HEADER_META: &str = "<meta><w:hdr>not a story";

fn relocated() -> Vec<u8> {
    let types = content_types(&[
        (
            "/word/document2.xml".to_owned(),
            format!("{MAIN}.document.main+xml"),
        ),
        (
            "/word/headers/header1.xml".to_owned(),
            format!("{MAIN}.header+xml"),
        ),
    ]);
    let rels =
        |id: &str, kind: &str, target: &str| (id.to_owned(), kind.to_owned(), target.to_owned());
    let package_rels = relationship_part(&[rels("rId1", "officeDocument", "word/document2.xml")]);
    let main_rels = relationship_part(&[rels("rId7", "header", "headers/header1.xml")]);
    let document = xml_part(
        "document",
        &format!(
            r#"<w:body>{}<w:sectPr><w:headerReference w:type="default" r:id="rId7"/></w:sectPr></w:body>"#,
            paragraph("00000001", "Hello {{name}}")
        ),
    );
    let header = xml_part("hdr", &paragraph("00000001", "Head {{name}}"));
    zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", package_rels.as_bytes()),
        ("word/document2.xml", document.as_bytes()),
        ("word/_rels/document2.xml.rels", main_rels.as_bytes()),
        ("word/headers/header1.xml", header.as_bytes()),
        ("word/header_meta.xml", HEADER_META.as_bytes()),
    ])
}

fn entry(bytes: &[u8], name: &str) -> (Vec<u8>, Vec<u8>) {
    let archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let at = (0..archive.len())
        .find(|&at| archive.raw_entry(at).unwrap().name() == name.as_bytes())
        .unwrap();
    let raw = archive.raw_entry(at).unwrap();
    (raw.local_header().to_vec(), raw.data().to_vec())
}

#[test]
fn the_index_follows_the_relationships_to_the_main_part_and_its_stories() {
    let bytes = relocated();
    let index = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap();
    let rows: Vec<_> = index
        .paragraphs
        .iter()
        .map(|p| (p.part_path.as_str(), p.locator.to_string(), p.text.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "word/document2.xml",
                "deal.docx#b1".to_owned(),
                "Hello {{name}}"
            ),
            (
                "word/headers/header1.xml",
                "deal.docx/word/headers/header1.xml#b1".to_owned(),
                "Head {{name}}"
            ),
        ]
    );
    assert_eq!(index.duplicate_para_ids(), [1]);
    let lint = lint_docx_template(&bytes, ArchiveLimits::default()).unwrap();
    assert!(lint.is_valid(), "{:?}", lint.issues);
}

#[test]
fn an_edit_and_a_fill_change_the_related_parts_and_copy_the_rest() {
    let bytes = relocated();
    let edited = edit_docx_text(
        &bytes,
        "deal.docx",
        &TextEdit::new(
            EditTarget::WholeDocument(EditScope::BodyHeadersFooters),
            "Head",
            "Top",
        ),
        ArchiveLimits::default(),
    )
    .unwrap();
    assert_eq!(edited.modified_parts, ["word/headers/header1.xml"]);
    let body = edit_docx_text(
        &bytes,
        "deal.docx",
        &TextEdit::new(EditTarget::Block(1.try_into().unwrap()), "Hello", "Hi"),
        ArchiveLimits::default(),
    )
    .unwrap();
    assert_eq!(body.modified_parts, ["word/document2.xml"]);
    let data = BTreeMap::from([("name".to_owned(), TemplateValue::Text("Ada".to_owned()))]);
    let filled = fill_docx_template(
        &bytes,
        "deal.docx",
        &data,
        &FillOptions::default(),
        ArchiveLimits::default(),
    )
    .unwrap();
    assert_eq!(
        filled.modified_parts,
        ["word/document2.xml", "word/headers/header1.xml"]
    );
    let texts: Vec<_> = index_docx(&filled.bytes, "deal.docx", ArchiveLimits::default())
        .unwrap()
        .paragraphs
        .into_iter()
        .map(|p| p.text)
        .collect();
    assert_eq!(texts, ["Hello Ada", "Head Ada"]);
    for output in [&edited.bytes, &body.bytes, &filled.bytes] {
        assert_eq!(
            entry(output, "word/header_meta.xml"),
            entry(&bytes, "word/header_meta.xml")
        );
    }
}
