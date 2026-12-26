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

fn encode_utf16(text: &str, big_endian: bool, bom: bool) -> Vec<u8> {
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
}

fn build_package(mimetype: &[u8], parts: &[(&str, &[u8])]) -> Option<Vec<u8>> {
    let mut zip = ArchiveWriter::new();
    zip.write_stored("mimetype", mimetype).ok()?;
    for &(name, data) in parts {
        zip.write_deflated(name, data).ok()?;
    }
    zip.finish().ok()
}

fn read_format(format: &str, bytes: &[u8]) -> weavon_core::Result<weavon_ast::Pandoc> {
    let Some(Reader::Binary(reader)) = weavon_odt::reader(format) else {
        return Err(weavon_core::Error::UnknownReader(format.into()));
    };
    let mut ctx = Context::pure().with_compat(weavon_core::CompatMode::Native);
    reader.read(bytes, &ReaderOptions::default(), &mut ctx)
}

#[test]
fn odt_and_ods_respect_latin1_utf8_bytes_ascii_errors_and_bomless_utf16_comments() {
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {ONS}><office:styles/></office:document-styles>"#
    );
    let make_body = |fmt: &str, text: &str| {
        if fmt == "ods" {
            format!(
                r#"<office:spreadsheet><table:table table:name="Main"><table:table-row><table:table-cell office:value-type="string"><text:p>{text}</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet>"#
            )
        } else {
            format!(r#"<office:text><text:p>{text}</text:p></office:text>"#)
        }
    };
    let mime = |fmt: &str| {
        if fmt == "ods" {
            b"application/vnd.oasis.opendocument.spreadsheet".as_slice()
        } else {
            b"application/vnd.oasis.opendocument.text".as_slice()
        }
    };

    for fmt in ["odt", "ods"] {
        let mut latin1_utf8_pair = format!(
            r#"<?xml version="1.0" encoding="ISO-8859-1"?><office:document-content {ONS}><office:body>"#
        )
        .into_bytes();
        let body = make_body(fmt, "\x01");
        let (before, after) = body.split_once('\x01').unwrap();
        latin1_utf8_pair.extend_from_slice(before.as_bytes());
        latin1_utf8_pair.extend_from_slice(&[0xC3, 0xA9]);
        latin1_utf8_pair.extend_from_slice(after.as_bytes());
        latin1_utf8_pair.extend_from_slice(b"</office:body></office:document-content>");
        let bytes = build_package(
            mime(fmt),
            &[
                ("content.xml", &latin1_utf8_pair),
                ("styles.xml", styles.as_bytes()),
            ],
        )
        .unwrap();
        let doc = read_format(fmt, &bytes).unwrap_or_else(|e| panic!("{fmt} latin1 pair: {e}"));
        let text = weavon_core::shared::stringify_blocks(&doc.blocks);
        assert!(
            text.contains("\u{00c3}\u{00a9}"),
            "{fmt}: ISO-8859-1 C3 A9 must decode as two Latin-1 chars, got {text:?}"
        );

        let ascii_utf8 = format!(
            r#"<?xml version="1.0" encoding="US-ASCII"?><office:document-content {ONS}><office:body>{}</office:body></office:document-content>"#,
            make_body(fmt, "caf\u{00e9}")
        );
        let ascii_bytes = build_package(
            mime(fmt),
            &[
                ("content.xml", ascii_utf8.as_bytes()),
                ("styles.xml", styles.as_bytes()),
            ],
        )
        .unwrap();
        assert!(
            read_format(fmt, &ascii_bytes).is_err(),
            "{fmt}: US-ASCII with non-ASCII bytes must return an error"
        );

        let jp_comment = "日本語の文書。".repeat(32);
        for (big_endian, decl) in [(false, "UTF-16LE"), (true, "UTF-16BE")] {
            let xml = format!(
                r#"<?xml version="1.0" encoding="{decl}"?><!--{jp_comment}--><office:document-content {ONS}><office:body>{}</office:body></office:document-content>"#,
                make_body(fmt, "caf\u{00e9}")
            );
            let encoded = encode_utf16(&xml, big_endian, false);
            let pkg = build_package(
                mime(fmt),
                &[("content.xml", &encoded), ("styles.xml", styles.as_bytes())],
            )
            .unwrap();
            let doc =
                read_format(fmt, &pkg).unwrap_or_else(|e| panic!("{fmt} {decl} comment: {e}"));
            let text = weavon_core::shared::stringify_blocks(&doc.blocks);
            assert!(
                text.contains("caf\u{00e9}"),
                "{fmt} {decl}: expected café, got {text:?}"
            );
        }
    }
}

#[test]
fn odt_reader_decodes_non_utf8_embedded_formula_parts() {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {ONS} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text><text:p>Formula <draw:frame><draw:object xlink:href="./Formula-0" xlink:type="simple"/></draw:frame> end</text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {ONS}><office:styles/></office:document-styles>"#
    );
    let math_utf16 = r#"<?xml version="1.0" encoding="UTF-16"?><math xmlns="http://www.w3.org/1998/Math/MathML"><mrow><mi>é</mi><mo>+</mo><mi>b</mi></mrow></math>"#;
    let utf16_bytes = encode_utf16(math_utf16, false, true);
    let mut math_latin1 =
        br#"<?xml version="1.0" encoding="ISO-8859-1"?><math xmlns="http://www.w3.org/1998/Math/MathML"><mrow><mi>"#
            .to_vec();
    math_latin1.push(0xE9);
    math_latin1.extend_from_slice(b"</mi><mo>+</mo><mi>b</mi></mrow></math>");

    for (label, formula_bytes) in [("utf16", utf16_bytes), ("latin1", math_latin1)] {
        let pkg = build_package(
            b"application/vnd.oasis.opendocument.text",
            &[
                ("content.xml", content.as_bytes()),
                ("styles.xml", styles.as_bytes()),
                ("Formula-0/content.xml", &formula_bytes),
            ],
        )
        .unwrap();
        let doc = read_format("odt", &pkg).unwrap_or_else(|e| panic!("formula {label}: {e}"));
        let rendered = format!("{doc:?}");
        assert!(
            rendered.contains("Math") && rendered.contains('\u{00e9}'),
            "formula {label} was silently lost: {rendered}"
        );
    }
}
