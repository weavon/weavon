//! A DOCX or XLSX reader puts the page setup of its source in the context, and
//! the PDF writer takes the page from there.

#![allow(clippy::panic, clippy::unwrap_used, reason = "test fixtures")]

use std::sync::Arc;

use weavon::formats::reader_with_mode;
use weavon::parts::SceneContext as _;
use weavon::{CompatMode, Context, Reader, ReaderOptions};
use weavon_archive::zip::ArchiveWriter;
use weavon_pdf::{EmbeddedPdfOptions, write_embedded_pdf};

const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const LETTER: &str = "/MediaBox [0 0 612 792]";

fn package(main: &str, parts: &[(&str, String)]) -> Vec<u8> {
    let root = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{OFFICE}/officeDocument" Target="{main}"/></Relationships>"#
    );
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("_rels/.rels", root.as_bytes()).unwrap();
    for (name, text) in parts {
        zip.write_deflated(name, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

/// A page of 300 by 500 points.
fn docx() -> Vec<u8> {
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Text.</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="6000" w:h="10000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr></w:body></w:document>"#;
    package(
        "word/document.xml",
        &[("word/document.xml", document.to_owned())],
    )
}

/// One sheet on A5 paper.
fn xlsx() -> Vec<u8> {
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    package(
        "xl/workbook.xml",
        &[
            (
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{main}" xmlns:r="{OFFICE}"><sheets><sheet name="Data" sheetId="1" r:id="r1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{OFFICE}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><pageSetup paperSize="11"/></worksheet>"#
                ),
            ),
        ],
    )
}

fn read(format: &str, bytes: &[u8], context: &mut Context) -> weavon::ast::Pandoc {
    let Some(Reader::Binary(reader)) = reader_with_mode(format, context.compat_mode()) else {
        panic!("{format} has a binary reader");
    };
    reader
        .read(bytes, &ReaderOptions::default(), context)
        .unwrap()
}

fn pdf(doc: &weavon::ast::Pandoc, context: &mut Context) -> String {
    let pdf = write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), context).unwrap();
    String::from_utf8_lossy(&pdf).into_owned()
}

fn capturing() -> Context {
    let mut context = Context::pure().with_compat(CompatMode::Native);
    context.set_capture_scene(true);
    context
}

#[test]
fn the_page_of_an_office_source_reaches_the_pdf() {
    for (format, bytes, page) in [
        ("docx", docx(), "/MediaBox [0 0 300 500]"),
        ("xlsx", xlsx(), "/MediaBox [0 0 419.53 595.28]"),
    ] {
        let mut context = capturing();
        let doc = read(format, &bytes, &mut context);
        let pdf = pdf(&doc, &mut context);
        assert!(pdf.contains(page), "{format}: {pdf}");
    }
}

#[test]
fn a_reused_context_drops_the_page_of_the_document_before() {
    let mut context = capturing();
    let first = read("docx", &docx(), &mut context);
    assert!(pdf(&first, &mut context).contains("/MediaBox [0 0 300 500]"));
    let shared = context.scene_arc().unwrap();

    context.set_scene(None);
    assert_eq!(Arc::strong_count(&shared), 1);
    context.set_capture_scene(false);
    let second = read("docx", &docx(), &mut context);
    assert!(context.scene().is_none());
    assert!(pdf(&second, &mut context).contains(LETTER));
}

#[test]
fn compat_mode_ignores_the_page_of_the_source() {
    let mut context = capturing();
    let doc = read("docx", &docx(), &mut context);
    context.set_compat_mode(CompatMode::Pandoc);
    assert!(context.scene().is_some());
    assert!(pdf(&doc, &mut context).contains(LETTER));
}
