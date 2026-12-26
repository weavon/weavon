use super::*;

fn zipped_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ArchiveWriter::new();
    for (name, data) in parts {
        zip.write_deflated(name, data).unwrap();
    }
    zip.finish().unwrap()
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

#[test]
fn pptx_reader_decodes_utf16_and_iso8859_1_slides() {
    let slide_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>héllo</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    let root_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="ppt/presentation.xml" /></Relationships>"#
    );
    let pres = format!(
        r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId1" /></p:sldIdLst></p:presentation>"#
    );
    let pres_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/slide" Target="slides/slide1.xml" /></Relationships>"#
    );
    for (big_endian, bom) in [(false, true), (true, true), (false, false), (true, false)] {
        let slide = encode_utf16(&slide_xml, big_endian, bom);
        let bytes = zipped_bytes(&[
            ("_rels/.rels", root_rels.as_bytes()),
            ("ppt/presentation.xml", pres.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
            ("ppt/slides/slide1.xml", &slide),
        ]);
        let doc = read("pptx", &bytes, &mut native()).expect("UTF-16 PPTX slide");
        assert!(
            doc.blocks
                .contains(&Block::Para(vec![Inline::Str("héllo".into())]))
        );
    }

    let mut latin1 = format!(
        r#"<?xml version="1.0" encoding="ISO-8859-1"?><p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>h"#
    )
    .into_bytes();
    latin1.push(0xE9);
    latin1
        .extend_from_slice(b"llo</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>");
    let bytes = zipped_bytes(&[
        ("_rels/.rels", root_rels.as_bytes()),
        ("ppt/presentation.xml", pres.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
        ("ppt/slides/slide1.xml", &latin1),
    ]);
    let doc = read("pptx", &bytes, &mut native()).expect("ISO-8859-1 PPTX slide");
    assert!(
        doc.blocks
            .contains(&Block::Para(vec![Inline::Str("héllo".into())]))
    );
}

#[test]
fn xlsx_reader_decodes_utf16_and_iso8859_1_sheets_and_shared_strings() {
    let root_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml" /></Relationships>"#
    );
    let wb = format!(
        r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="S1" r:id="rId1" /></sheets></workbook>"#
    );
    let wb_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml" /><Relationship Id="rId2" Type="{R}/sharedStrings" Target="sharedStrings.xml" /></Relationships>"#
    );
    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><worksheet xmlns="{S}"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData></worksheet>"#
    );
    let sst_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><sst xmlns="{S}"><si><t>héllo</t></si></sst>"#
    );
    for (big_endian, bom) in [(false, true), (true, true), (false, false), (true, false)] {
        let sheet = encode_utf16(&sheet_xml, big_endian, bom);
        let sst = encode_utf16(&sst_xml, big_endian, bom);
        let bytes = zipped_bytes(&[
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", wb.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", &sheet),
            ("xl/sharedStrings.xml", &sst),
        ]);
        let doc = read("xlsx", &bytes, &mut native()).expect("UTF-16 XLSX");
        assert!(format!("{doc:?}").contains("héllo"));
    }

    let mut latin1_sst =
        format!(r#"<?xml version="1.0" encoding="ISO-8859-1"?><sst xmlns="{S}"><si><t>h"#)
            .into_bytes();
    latin1_sst.extend_from_slice(&[0xE9, b'l', b'l', b'o', b' ', 0xC3, 0xA9]);
    latin1_sst.extend_from_slice(b"</t></si></sst>");
    let bytes = zipped_bytes(&[
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", wb.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                r#"<worksheet xmlns="{S}"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData></worksheet>"#
            )
            .as_bytes(),
        ),
        ("xl/sharedStrings.xml", &latin1_sst),
    ]);
    let doc = read("xlsx", &bytes, &mut native()).expect("ISO-8859-1 XLSX");
    let rendered = format!("{doc:?}");
    assert!(rendered.contains("héllo"));
    assert!(rendered.contains("Ã©"));
}

#[test]
fn pptx_and_xlsx_decode_bomless_utf16_with_non_ascii_prolog_comment() {
    let jp_comment = "日本語の文書。".repeat(32);
    let pptx_root_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="ppt/presentation.xml" /></Relationships>"#
    );
    let pres = format!(
        r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId1" /></p:sldIdLst></p:presentation>"#
    );
    let pres_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/slide" Target="slides/slide1.xml" /></Relationships>"#
    );
    let xlsx_root_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="xl/workbook.xml" /></Relationships>"#
    );
    let wb = format!(
        r#"<workbook xmlns="{S}" xmlns:r="{R}"><sheets><sheet name="S1" r:id="rId1" /></sheets></workbook>"#
    );
    let wb_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/worksheet" Target="worksheets/sheet1.xml" /><Relationship Id="rId2" Type="{R}/sharedStrings" Target="sharedStrings.xml" /></Relationships>"#
    );
    let sheet_xml = format!(
        r#"<worksheet xmlns="{S}"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData></worksheet>"#
    );

    for (big_endian, decl) in [(false, "UTF-16LE"), (true, "UTF-16BE")] {
        let slide_xml = format!(
            r#"<?xml version="1.0" encoding="{decl}"?><!--{jp_comment}--><p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>café</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        );
        let pptx_bytes = zipped_bytes(&[
            ("_rels/.rels", pptx_root_rels.as_bytes()),
            ("ppt/presentation.xml", pres.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
            (
                "ppt/slides/slide1.xml",
                &encode_utf16(&slide_xml, big_endian, false),
            ),
        ]);
        let pptx_doc =
            read("pptx", &pptx_bytes, &mut native()).unwrap_or_else(|e| panic!("PPTX {decl}: {e}"));
        assert!(format!("{pptx_doc:?}").contains("café"), "PPTX {decl}");

        let sst_xml = format!(
            r#"<?xml version="1.0" encoding="{decl}"?><!--{jp_comment}--><sst xmlns="{S}"><si><t>café</t></si></sst>"#
        );
        let xlsx_bytes = zipped_bytes(&[
            ("_rels/.rels", xlsx_root_rels.as_bytes()),
            ("xl/workbook.xml", wb.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
            (
                "xl/sharedStrings.xml",
                &encode_utf16(&sst_xml, big_endian, false),
            ),
        ]);
        let xlsx_doc =
            read("xlsx", &xlsx_bytes, &mut native()).unwrap_or_else(|e| panic!("XLSX {decl}: {e}"));
        assert!(format!("{xlsx_doc:?}").contains("café"), "XLSX {decl}");
    }
}
