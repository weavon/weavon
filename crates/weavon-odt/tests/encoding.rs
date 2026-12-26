//! Integration tests for OpenDocument UTF-16 and ISO-8859-1 XML part decoding.

use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Block, Inline};
use weavon_core::{Context, Reader, ReaderOptions};

const ONS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" office:version="1.2""#;

#[test]
fn odt_reader_decodes_utf16_and_iso8859_1_parts() {
    let encode_utf16 = |text: &str, big_endian: bool, bom: bool| -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() * 2 + 2);
        if bom {
            out.extend_from_slice(if big_endian {
                &[0xFE, 0xFF]
            } else {
                &[0xFF, 0xFE]
            });
        }
        for unit in text.encode_utf16() {
            out.extend_from_slice(&if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        out
    };
    let build_odt = |content: &[u8], styles: &[u8]| -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        zip.write_stored("mimetype", b"application/vnd.oasis.opendocument.text")
            .unwrap();
        zip.write_deflated("content.xml", content).unwrap();
        zip.write_deflated("styles.xml", styles).unwrap();
        zip.finish().unwrap()
    };
    let read_odt = |bytes: &[u8]| -> weavon_core::Result<weavon_ast::Pandoc> {
        let Reader::Binary(reader) = weavon_odt::reader("odt").unwrap() else {
            panic!("odt binary reader");
        };
        let mut ctx = Context::pure();
        reader.read(bytes, &ReaderOptions::default(), &mut ctx)
    };

    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><office:document-content {ONS}><office:body><office:text><text:p>héllo</text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><office:document-styles {ONS}><office:styles/></office:document-styles>"#
    );
    for (big_endian, bom) in [(false, true), (true, true), (false, false), (true, false)] {
        let bytes = build_odt(
            &encode_utf16(&content, big_endian, bom),
            &encode_utf16(&styles, big_endian, bom),
        );
        let doc = read_odt(&bytes).expect("UTF-16 ODT should parse");
        assert_eq!(
            doc.blocks,
            vec![Block::Para(vec![Inline::Str("héllo".into())])]
        );
    }

    let mut latin1_content = format!(
        r#"<?xml version="1.0" encoding="ISO-8859-1"?><office:document-content {ONS}><office:body><office:text><text:p>h"#
    )
    .into_bytes();
    latin1_content.push(0xE9);
    latin1_content
        .extend_from_slice(b"llo</text:p></office:text></office:body></office:document-content>");
    let styles_utf8 = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {ONS}><office:styles/></office:document-styles>"#
    );
    let bytes = build_odt(&latin1_content, styles_utf8.as_bytes());
    let doc = read_odt(&bytes).expect("ISO-8859-1 ODT should parse");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("héllo".into())])]
    );

    let ods_content = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><office:document-content {ONS}><office:body><office:spreadsheet><table:table table:name="Sheet1"><table:table-row><table:table-cell><text:p>héllo</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#
    );
    let mut zip = ArchiveWriter::new();
    zip.write_stored(
        "mimetype",
        b"application/vnd.oasis.opendocument.spreadsheet",
    )
    .unwrap();
    zip.write_deflated("content.xml", &encode_utf16(&ods_content, false, true))
        .unwrap();
    let ods_bytes = zip.finish().unwrap();
    let sheets = weavon_odt::sheet_cells(&ods_bytes, &Context::pure()).expect("UTF-16 ODS");
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].1[0].1, "héllo");
}
