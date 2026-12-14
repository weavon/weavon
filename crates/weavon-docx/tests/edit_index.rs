//! The paragraph index of `weavon_docx::edit`.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use edit_support::{Story, docx, paragraph};
use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;
use weavon_docx::edit::{DocxEditError, ParaIdMatch, SEGMENTATION_VERSION, index_docx};

#[test]
fn the_index_lists_each_text_part_in_canonical_order() {
    let bytes = docx(
        &format!(
            "{}<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>",
            paragraph("00000001", "Body"),
            paragraph("00000002", "Cell"),
        ),
        &[
            Story::Footnotes(
                r#"<w:footnote w:id="1"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:footnote>"#,
            ),
            Story::Footer(&paragraph("00000004", "Footer")),
            Story::Header(&paragraph("00000003", "Header one")),
            Story::Header("<w:p><w:r><w:t>Header two</w:t></w:r></w:p>"),
        ],
    );
    let index = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap();
    let rows: Vec<_> = index
        .paragraphs
        .iter()
        .map(|p| (p.locator.to_string(), p.para_id, p.text.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("deal.docx#b1".to_owned(), Some(1), "Body"),
            ("deal.docx#b2".to_owned(), Some(2), "Cell"),
            (
                "deal.docx/word/header1.xml#b1".to_owned(),
                Some(3),
                "Header one"
            ),
            (
                "deal.docx/word/header2.xml#b1".to_owned(),
                None,
                "Header two"
            ),
            (
                "deal.docx/word/footer1.xml#b1".to_owned(),
                Some(4),
                "Footer"
            ),
            ("deal.docx/word/footnotes.xml#b1".to_owned(), None, "Note"),
        ]
    );
    assert_eq!(index.revision.source_id, "deal.docx");
    assert_eq!(index.revision.digest, Sha256Digest::of(&bytes));
    assert_eq!(
        index.revision.analysis.segmentation_version,
        SEGMENTATION_VERSION
    );
    let body = &index.paragraphs[0];
    assert_eq!(body.text_sha256, Sha256Digest::of(b"Body"));
    let document = weavon_archive::zip::Archive::open(&bytes, ArchiveLimits::default())
        .unwrap()
        .read("word/document.xml")
        .unwrap()
        .unwrap();
    let xml = std::str::from_utf8(&document[body.xml_range.clone()]).unwrap();
    assert!(xml.starts_with(r#"<w:p w14:paraId="00000001""#) && xml.ends_with("</w:p>"));
}

#[test]
fn a_duplicate_para_id_keeps_each_paragraph() {
    let bytes = docx(
        &[
            paragraph("000000A1", "Notice shall be given in writing."),
            paragraph("000000A2", "Notice shall be given in writing."),
            paragraph("000000A1", "A copy."),
        ]
        .concat(),
        &[],
    );
    let index = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap();
    assert_eq!(index.duplicate_para_ids(), vec![0xA1]);
    let ParaIdMatch::Duplicate(found) = index.para_id(0xA1) else {
        panic!("0xA1 is a duplicate");
    };
    let blocks: Vec<_> = found.iter().map(|p| p.block_number.get()).collect();
    assert_eq!(blocks, vec![1, 3]);
    assert!(matches!(index.para_id(0xA2), ParaIdMatch::Unique(p) if p.block_number.get() == 2));
    assert_eq!(index.para_id(0xA3), ParaIdMatch::Missing);
}

#[test]
fn a_package_with_no_main_document_is_an_error() {
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    writer
        .write_deflated("word/styles.xml", b"<w:styles/>")
        .unwrap();
    let bytes = writer.finish().unwrap();
    let error = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap_err();
    assert!(matches!(error, DocxEditError::MissingPart { part } if part == "word/document.xml"));
}

#[test]
fn a_malformed_text_part_is_an_error_and_an_empty_source_id_is_refused() {
    let bytes = docx("<w:p><w:r></w:p>", &[]);
    let error = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap_err();
    assert!(
        matches!(error, DocxEditError::MalformedPart { ref part, .. } if part == "word/document.xml")
    );
    let good = docx("<w:p/>", &[]);
    let error = index_docx(&good, "", ArchiveLimits::default()).unwrap_err();
    assert!(matches!(error, DocxEditError::SourceId(_)));
}

#[test]
fn markup_outside_paragraphs_that_xml_forbids_is_a_malformed_part() {
    for body in [
        "\u{1}<w:p/>",
        "a & b<w:p/>",
        "a ]]> b<w:p/>",
        r#"<w:p/><w:tbl a="<"/>"#,
    ] {
        let bytes = docx(body, &[]);
        let error = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap_err();
        assert!(
            matches!(&error, DocxEditError::MalformedPart { part, .. } if part == "word/document.xml"),
            "{body:?}: {error:?}"
        );
        let error =
            weavon_docx::edit::lint_docx_template(&bytes, ArchiveLimits::default()).unwrap_err();
        assert!(
            matches!(&error, DocxEditError::MalformedPart { .. }),
            "{body:?}: {error:?}"
        );
    }
}

#[test]
fn references_in_namespace_and_para_id_values_are_decoded() {
    let bytes = docx(
        concat!(
            r#"<x:p xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/m&#97;in" "#,
            r#"w14:paraId="&#x30;00000A1"><x:r><x:t>Decoded</x:t></x:r></x:p>"#,
        ),
        &[],
    );
    let index = index_docx(&bytes, "deal.docx", ArchiveLimits::default()).unwrap();
    let rows: Vec<_> = index
        .paragraphs
        .iter()
        .map(|p| (p.para_id, p.text.as_str()))
        .collect();
    assert_eq!(rows, [(Some(0xA1), "Decoded")]);
}
