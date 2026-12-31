pub mod support;

use support::*;
use weavon_base::{
    Fuel,
    deflate::{Encoding, encode_raw},
};
use weavon_safe_output::{
    AcceptResult, ActiveActionCode, ActiveCoverRef, GrammarId, GrammarId::*, PreservationVerdict,
    accept, accept_recursive, verify_preservation,
};

fn assert_rejected(g: GrammarId, bytes: &[u8], reason: &str) {
    for (label, f) in [
        ("accept", accept as fn(GrammarId, &[u8], &mut Fuel) -> _),
        ("accept_recursive", accept_recursive),
    ] {
        let mut budget = fuel();
        let res = f(g, bytes, &mut budget).expect("unexpected budget error");
        assert!(
            matches!(res, AcceptResult::Rejected { .. }),
            "{label}({g:?}) unexpectedly ACCEPTED ({reason}): {res:?}"
        );
    }
}

fn sum_be32(bytes: &[u8]) -> u32 {
    bytes
        .chunks(4)
        .map(|chunk| {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .fold(0u32, u32::wrapping_add)
}

fn build_sfnt(otto: bool, mut tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let level = n.ilog2() as u16;
    let range = 16u16 << level;
    let mut out = if otto {
        b"OTTO".to_vec()
    } else {
        vec![0, 1, 0, 0]
    };
    for v in [n, range, level, n * 16 - range] {
        out.extend(v.to_be_bytes());
    }
    let mut body = vec![];
    let mut adj = 0;
    for (tag, bytes) in tables {
        let offset = 12 + n as usize * 16 + body.len();
        if tag == b"head" {
            adj = offset + 8;
        }
        let mut sum_bytes = bytes.clone();
        if tag == b"head" && sum_bytes.len() >= 12 {
            sum_bytes[8..12].fill(0);
        }
        out.extend(tag);
        out.extend(sum_be32(&sum_bytes).to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((bytes.len() as u32).to_be_bytes());
        body.extend(bytes);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    out.extend(body);
    let fix = 0xb1b0afbau32.wrapping_sub(sum_be32(&out));
    out[adj..adj + 4].copy_from_slice(&fix.to_be_bytes());
    out
}

fn valid_head() -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[..4].copy_from_slice(&65536u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5f0f3cf5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head
}

fn valid_hhea() -> Vec<u8> {
    let mut hhea = vec![0u8; 36];
    hhea[1] = 1;
    hhea[35] = 1;
    hhea
}

fn adler32(data: &[u8]) -> [u8; 4] {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    ((b << 16) | a).to_be_bytes()
}

fn deflate_with_covert_padding_bits(payload: &[u8], covert_5bit_chunks: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for &bits5 in covert_5bit_chunks {
        out.push((bits5 & 0x1F) << 3);
        out.extend([0x00, 0x00, 0xFF, 0xFF]);
    }
    out.push(0x01 | (0x15 << 3));
    let len = payload.len() as u16;
    out.extend(len.to_le_bytes());
    out.extend((!len).to_le_bytes());
    out.extend(payload);
    out
}

fn zlib_with_covert_padding_bits(payload: &[u8], covert_5bit_chunks: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    out.extend(deflate_with_covert_padding_bits(
        payload,
        covert_5bit_chunks,
    ));
    out.extend(adler32(payload));
    out
}

fn zip_with_custom_headers(
    members: &[Member],
    version_made_by: u16,
    mod_time_date: u32,
    ext_attrs: u32,
    flags: u16,
    override_raw_body: Option<(usize, Vec<u8>)>,
) -> Vec<u8> {
    let mut out = vec![];
    let mut central = vec![];
    for (idx, (name, bytes, compressed)) in members.iter().enumerate() {
        let start = out.len() as u32;
        let body = if let Some((target_idx, ref raw)) = override_raw_body
            && target_idx == idx
        {
            raw.clone()
        } else if *compressed {
            encode_raw(bytes, Encoding::Fixed, &mut fuel()).unwrap()
        } else {
            bytes.clone()
        };
        let mut header = vec![];
        header.extend(20u16.to_le_bytes());
        header.extend(flags.to_le_bytes());
        header.extend((if *compressed { 8u16 } else { 0u16 }).to_le_bytes());
        header.extend(mod_time_date.to_le_bytes());
        header.extend(crc(bytes).to_le_bytes());
        header.extend((body.len() as u32).to_le_bytes());
        header.extend((bytes.len() as u32).to_le_bytes());
        header.extend((name.len() as u16).to_le_bytes());
        header.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&header);
        out.extend(name.as_bytes());
        out.extend(body);
        central.extend(b"PK\x01\x02");
        central.extend(version_made_by.to_le_bytes());
        central.extend(&header);
        central.extend([0; 6]);
        central.extend(ext_attrs.to_le_bytes());
        central.extend(start.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    let len = central.len() as u32;
    out.extend(central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 {
        out.extend((members.len() as u16).to_le_bytes());
    }
    out.extend(len.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

fn make_cff_font(cs: &[u8]) -> Vec<u8> {
    let mut cff = vec![
        1,
        0,
        4,
        1,
        0,
        1,
        1,
        1,
        2,
        b'A',
        0,
        1,
        1,
        1,
        3,
        160,
        17,
        0,
        0,
        0,
        0,
        0,
        1,
        1,
        1,
        (cs.len() + 1) as u8,
    ];
    cff.extend(cs);
    build_sfnt(
        true,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", vec![0, 0, 80, 0, 0, 1]),
            (b"hmtx", vec![1, 244, 0, 0]),
            (b"cmap", vec![0; 12]),
            (b"CFF ", cff),
        ],
    )
}

#[test]
fn repro_pdf_01_unbounded_header_binary_comment_smuggling() {
    let mut smuggled = b"%PDF-1.7\n%".to_vec();
    smuggled.extend(vec![0xAAu8; 4096]);
    smuggled.push(b'\n');
    let objs = objects(&jpeg(), &sfnt(false, None, false), false);
    let mut offsets = vec![];
    for (i, obj) in objs.iter().enumerate() {
        offsets.push(smuggled.len());
        smuggled.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        smuggled.extend(obj);
        smuggled.extend(b"\nendobj\n");
    }
    let start = smuggled.len();
    let size = objs.len() + 1;
    smuggled.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for off in offsets {
        smuggled.extend(format!("{off:010} 00000 n \n").as_bytes());
    }
    smuggled.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    assert_rejected(
        SafePdfV1,
        &smuggled,
        "4096-byte covert high-byte payload in PDF header comment line",
    );
}

#[test]
fn repro_pdf_02_invisible_text_render_mode_and_invalid_alpha() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    objs.push(b"<< /Type /ExtGState /CA -5 /ca 0 >>".to_vec());
    objs[2] = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << /Font << /F1 6 0 R >> /XObject << /Im1 5 0 R >> /ExtGState << /GS1 9 0 R >> >> /Contents 4 0 R >>".to_vec();
    objs[3] = pdf_stream(
        "",
        b"/GS1 gs BT /F1 10 Tf (Do ) Tj 3 Tr (not ) Tj 99 Tr (pay.) Tj ET",
    );
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "invisible text mode (3 Tr), invalid render mode (99 Tr), and zero/negative ExtGState alpha",
    );
}

#[test]
fn repro_pdf_03_unbounded_q_stack_depth_bypasses_fuel_depth() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    let mut stream = Vec::new();
    for _ in 0..128 {
        stream.extend(b"q ");
    }
    for _ in 0..128 {
        stream.extend(b"Q ");
    }
    objs[3] = pdf_stream("", &stream);
    let candidate = pdf_with(&objs, "");
    let mut tight_depth = Fuel::new(16_000_000, 64_000_000, 8);
    let res = accept(SafePdfV1, &candidate, &mut tight_depth);
    assert!(
        !matches!(res, Ok(AcceptResult::Accepted { .. })),
        "128 nested q/Q bypassed both ISO 32000 stack limit and Fuel depth limit 8: {res:?}"
    );
}

#[test]
fn repro_pdf_04_missing_required_mediabox_and_form_bbox() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    objs[4] = pdf_stream("/Type /XObject /Subtype /Form", b"q Q");
    objs[2] = b"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 6 0 R >> /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>".to_vec();
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "Page without /MediaBox and Form XObject without required /BBox or /FormType",
    );
}

#[test]
fn repro_pdf_05_uninvoked_xobject_raw_payload_smuggling() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    let covert = vec![0x42u8; 1024];
    objs.push(pdf_stream(
        "/Type /XObject /Subtype /Image /Width 1024 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray",
        &covert,
    ));
    objs[2] = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << /Font << /F1 6 0 R >> /XObject << /Im1 5 0 R /Im2 9 0 R >> >> /Contents 4 0 R >>".to_vec();
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "uninvoked 1024-byte Image XObject /Im2 declared in Resources but never drawn by Do",
    );
}

#[test]
fn repro_pdf_06a_zero_page_pdf_accepted() {
    let empty_pages = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
    ];
    assert_rejected(SafePdfV1, &pdf_with(&empty_pages, ""), "0-page PDF");
}

#[test]
fn repro_pdf_06b_type1_font_with_fontfile2_and_mismatched_widths() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    objs[5] = b"<< /Type /Font /Subtype /Type1 /BaseFont /A /FirstChar 65 /LastChar 65 /Widths [1 2 3 4 5] /FontDescriptor 7 0 R >>".to_vec();
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "Type1 font with TrueType FontFile2 and mismatched /Widths array",
    );
}

#[test]
fn repro_pdf_07_nested_smuggled_jpeg_and_font_inside_pdf() {
    let mut bad_jpeg = jpeg();
    let eoi = bad_jpeg.len() - 2;
    bad_jpeg.splice(eoi..eoi, vec![0x41u8; 1024]);

    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 1;
    let mut glyf = vec![0u8; 12];
    glyf.extend(vec![0x5Au8; 1024]);
    let loca = ((glyf.len() / 2) as u16).to_be_bytes();
    let bad_font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", vec![0x42]),
            (b"maxp", maxp),
            (b"hmtx", vec![0x42]),
            (b"cmap", vec![0xDE, 0xAD, 0xBE, 0xEF]),
            (b"loca", vec![0, 0, loca[0], loca[1]]),
            (b"glyf", glyf),
        ],
    );

    let objs = objects(&bad_jpeg, &bad_font, true);
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "PDF embedding smuggled JPEG entropy payload and corrupted/smuggled Flate TrueType FontFile2",
    );
}

#[test]
fn repro_zip_01_unicode_case_duplicate_part_names() {
    let mut m = parts(SafeDocxV1);
    replace(&mut m[0].1, "one.png", "\u{00e9}.png");
    replace(
        &mut m[0].1,
        "</Types>",
        r#"<Override PartName="/word/media/É.png" ContentType="image/png"/></Types>"#,
    );
    replace(&mut m[3].1, "one.png", "\u{00e9}.png");
    replace(
        &mut m[3].1,
        "</Relationships>",
        &format!(
            r#"<Relationship Id="rId3" Type="{R}/image" Target="media/É.png"/></Relationships>"#
        ),
    );
    m[4].0 = "word/media/\u{00e9}.png".into();
    m.push(("word/media/\u{00c9}.png".into(), png(), false));
    let archive = zip_with_custom_headers(&m, 20, 0x0021_0000, 0, 2048, None);
    assert_rejected(
        SafeDocxV1,
        &archive,
        "Unicode case-equivalent duplicate OPC part names word/media/é.png and word/media/É.png",
    );
}

#[test]
fn repro_zip_02_unchecked_zip_metadata_and_setuid_attrs() {
    let m = parts(SafeDocxV1);
    let archive = zip_with_custom_headers(&m, 0xFFFF, 0xFFFF_FFFF, 0x8FFF_000E, 0, None);
    assert_rejected(
        SafeDocxV1,
        &archive,
        "unchecked version_made_by (0xFFFF), invalid MS-DOS date (0xFFFF_FFFF), and setuid+volume-label attrs (0x8FFF_000E)",
    );
}

#[test]
fn repro_zip_03_empty_stem_hidden_part_name() {
    let mut m = parts(SafeDocxV1);
    replace(&mut m[0].1, "one.png", ".png");
    replace(&mut m[3].1, "one.png", ".png");
    m[4].0 = "word/media/.png".into();
    assert_rejected(
        SafeDocxV1,
        &zip(&m),
        "empty-stem hidden filename word/media/.png",
    );
}

#[test]
fn repro_ooxml_01_xlsx_formula_cached_type_spoofing_and_noncanonical_val() {
    let mut m = parts(SafeXlsxV1);
    replace(
        &mut m[4].1,
        r#"<c r="A1"><f>2*3</f><v>6</v></c>"#,
        r#"<c r="A1" t="s"><f>000+000</f><v>+000</v></c><c r="A1"><v>999</v></c>"#,
    );
    assert_rejected(
        SafeXlsxV1,
        &zip(&m),
        "XLSX formula cell spoofed with t=\"s\" (shared string), non-canonical +000 value, and duplicate A1 cell",
    );
}

#[test]
fn repro_ooxml_02_xlsx_dual_namespace_prefix_aliasing() {
    let mut m = parts(SafeXlsxV1);
    m[4].1 = format!(
        r#"<worksheet xmlns="{NS}/spreadsheetml/2006/main" xmlns:x="{NS}/spreadsheetml/2006/main"><x:sheetData><t>hidden_text_outside_cell</t><row r="1"><c r="A1"><f>2*3</f><v>6</v></c></row></x:sheetData></worksheet>"#
    )
    .into_bytes();
    assert_rejected(
        SafeXlsxV1,
        &zip(&m),
        "XLSX dual-prefix namespace aliasing (default + x:) and <t> text outside rows/cells",
    );
}

#[test]
fn repro_ooxml_03_unvalidated_element_hierarchy_and_attr_binding() {
    let mut m = parts(SafeDocxV1);
    replace(
        &mut m[2].1,
        "<w:p><w:r><w:t>Do not pay.</w:t></w:r></w:p>",
        r#"<w:p><w:pPr><w:t xml:space="covert_value">hidden_in_pPr</w:t></w:pPr><w:hyperlink w:anchor="https://example.invalid"/><w:r><w:t>Do pay.</w:t></w:r></w:p>"#,
    );
    assert_rejected(
        SafeDocxV1,
        &zip(&m),
        "DOCX <w:t> nested inside <w:pPr>, unvalidated w:anchor URL, and bogus xml:space value",
    );
}

#[test]
fn repro_ooxml_04_unreferenced_rels_and_misbound_rel_target() {
    let mut m = parts(SafeDocxV1);
    replace(
        &mut m[2].1,
        "</w:body>",
        r#"<w:p><w:hyperlink r:id="rId1"/></w:p></w:body>"#,
    );
    assert_rejected(
        SafeDocxV1,
        &zip(&m),
        "w:hyperlink bound to an image relationship and unreferenced font relationship in .rels",
    );
}

#[test]
fn repro_ooxml_05_xml_bom_and_standalone_no() {
    let mut m = parts(SafeDocxV1);
    let mut bom_xml = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>"
        .as_bytes()
        .to_vec();
    bom_xml.extend(&m[2].1);
    m[2].1 = bom_xml;
    assert_rejected(
        SafeDocxV1,
        &zip(&m),
        "UTF-8 BOM and standalone=\"no\" XML declaration in word/document.xml",
    );
}

#[test]
fn repro_img_01a_jpeg_entropy_arbitrary_smuggling() {
    let mut smuggled = jpeg();
    let eoi = smuggled.len() - 2;
    smuggled.splice(eoi..eoi, vec![0x41u8; 4096]);
    assert_rejected(
        SafeImageV1,
        &smuggled,
        "4096 bytes of arbitrary covert data inside 1x1 JPEG entropy scan",
    );
}

#[test]
fn repro_img_01b_jpeg_invalid_undecodable_huffman_stream() {
    let mut invalid = jpeg();
    let eoi = invalid.len() - 2;
    invalid.splice(eoi - 1..eoi, [0xFF, 0x00]);
    assert_rejected(
        SafeImageV1,
        &invalid,
        "undecodable invalid Huffman code inside JPEG entropy scan",
    );
}

#[test]
fn repro_img_02_jpeg_trailing_unused_dqt_dht_dri_after_scan() {
    let mut out = jpeg();
    let eoi = out.len() - 2;
    out.truncate(eoi);
    let mut dqt = vec![0u8];
    dqt.extend(vec![0x55u8; 64]);
    marker(&mut out, 219, &dqt);
    marker(&mut out, 221, &[0x12, 0x34]);
    out.extend([255, 217]);
    assert_rejected(
        SafeImageV1,
        &out,
        "unused DQT and DRI segments appended after final JPEG scan before EOI",
    );
}

#[test]
fn repro_img_03_jpeg_spec_violations_16bit_dqt_mcu_overflow_cmyk_jfif_dup_dht() {
    let mut out = vec![255, 216];
    marker(&mut out, 224, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    let mut dqt16 = vec![0x10];
    for _ in 0..64 {
        dqt16.extend([0x00, 0x01]);
    }
    marker(&mut out, 219, &dqt16);
    marker(
        &mut out,
        192,
        &[
            8, 0, 1, 0, 1, 4, 1, 0x44, 0, 2, 0x44, 0, 3, 0x44, 0, 4, 0x44, 0,
        ],
    );
    let mut dc = [0u8; 19];
    dc[0] = 0x02;
    dc[2] = 2;
    dc[17] = 0;
    dc[18] = 0;
    marker(&mut out, 196, &dc);
    let mut ac = [0u8; 18];
    ac[0] = 0x12;
    ac[1] = 1;
    marker(&mut out, 196, &ac);
    marker(
        &mut out,
        218,
        &[4, 1, 0x22, 2, 0x22, 3, 0x22, 4, 0x22, 0, 63, 0],
    );
    out.extend([63, 255, 217]);
    assert_rejected(
        SafeImageV1,
        &out,
        "16-bit DQT in 8-bit SOF0, DHT ID 2 with duplicate symbols, JFIF+4 components, and 64-block MCU overflow",
    );
}

#[test]
fn repro_img_04_jpeg_progressive_dup_ac_invalid_ahal_and_bogus_restarts() {
    let good = jpeg();
    let sos = good.windows(2).position(|w| w == [255, 218]).unwrap();
    let mut prog = good[..sos].to_vec();
    let sof = prog.windows(2).position(|w| w == [255, 192]).unwrap();
    prog[sof + 1] = 194;
    marker(&mut prog, 221, &[0, 1]);
    marker(&mut prog, 218, &[1, 1, 0, 0, 0, 0]);
    for i in 0..10u8 {
        prog.extend([127, 255, 208 + (i % 8)]);
    }
    prog.push(127);
    for _ in 0..2 {
        marker(&mut prog, 218, &[1, 1, 0, 1, 63, 0x10]);
        prog.push(127);
    }
    prog.extend([255, 217]);
    assert_rejected(
        SafeImageV1,
        &prog,
        "progressive JPEG with 10 excess RST markers on 1x1 image and duplicate invalid Ah=1/Al=0 scans",
    );
}

#[test]
fn repro_img_05a_png_oob_palette_index() {
    let mut indexed = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut indexed,
        b"IHDR",
        &[0, 0, 0, 1, 0, 0, 0, 1, 8, 3, 0, 0, 0],
    );
    chunk(&mut indexed, b"PLTE", &[10, 20, 30]);
    chunk(&mut indexed, b"IDAT", &zlib(&[0, 255]));
    chunk(&mut indexed, b"IEND", &[]);
    assert_rejected(
        SafeImageV1,
        &indexed,
        "indexed PNG scanline referencing out-of-bounds palette index 255 with 1-entry PLTE",
    );
}

#[test]
fn repro_img_05b_png_out_of_range_trns_and_31bit_phys() {
    let mut gray = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut gray, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0]);
    chunk(&mut gray, b"tRNS", &[0xFF, 0xFF]);
    chunk(
        &mut gray,
        b"pHYs",
        &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 1],
    );
    chunk(&mut gray, b"IDAT", &zlib(&[0, 0]));
    chunk(&mut gray, b"IEND", &[]);
    assert_rejected(
        SafeImageV1,
        &gray,
        "1-bit grayscale PNG with tRNS=65535 and pHYs values >= 2^31",
    );
}

#[test]
fn repro_font_01a_glyf_simple_glyph_tail_smuggling() {
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 1;
    let mut glyf = vec![0u8; 12];
    glyf.extend(vec![0x5Au8; 4096]);
    let loca = ((glyf.len() / 2) as u16).to_be_bytes();
    let font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", maxp),
            (b"hmtx", vec![1, 244, 0, 0]),
            (b"cmap", vec![0; 12]),
            (b"loca", vec![0, 0, loca[0], loca[1]]),
            (b"glyf", glyf),
        ],
    );
    assert_rejected(
        SafeFontV1,
        &font,
        "4096 arbitrary covert bytes appended inside glyf simple glyph after instructionLength=0",
    );
}

#[test]
fn repro_font_01b_glyf_truncated_simple_glyph_outline() {
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 1;
    let mut glyf = vec![0u8; 14];
    glyf[0..2].copy_from_slice(&1u16.to_be_bytes());
    glyf[10..12].copy_from_slice(&100u16.to_be_bytes());
    glyf[12..14].copy_from_slice(&0u16.to_be_bytes());
    let loca = ((glyf.len() / 2) as u16).to_be_bytes();
    let font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", maxp),
            (b"hmtx", vec![1, 244, 0, 0]),
            (b"cmap", vec![0; 12]),
            (b"loca", vec![0, 0, loca[0], loca[1]]),
            (b"glyf", glyf),
        ],
    );
    assert_rejected(
        SafeFontV1,
        &font,
        "truncated glyf simple glyph claiming 101 points with zero flag/coordinate bytes",
    );
}

#[test]
fn repro_font_02_unvalidated_sfnt_tables_arbitrary_payload_and_corrupt_offsets() {
    let mut head = vec![0u8; 54 + 4096];
    head[54..].fill(0x41);
    let mut maxp = vec![0u8; 32 + 1024];
    maxp[5] = 1;
    maxp[26..28].copy_from_slice(&0xFFFFu16.to_be_bytes());
    let font = build_sfnt(
        false,
        vec![
            (b"head", head),
            (b"hhea", vec![0x42]),
            (b"maxp", maxp),
            (b"hmtx", vec![0x43]),
            (b"cmap", vec![0xDE, 0xAD, 0xBE, 0xEF]),
            (b"name", vec![0x58; 4096]),
            (b"GPOS", vec![0xFF; 64]),
            (b"loca", vec![0, 0, 0, 0]),
            (b"glyf", vec![]),
        ],
    );
    assert_rejected(
        SafeFontV1,
        &font,
        "corrupted head/hhea/hmtx/cmap/GPOS and 9+ KiB arbitrary payload in unvalidated SFNT tables",
    );
}

#[test]
fn repro_font_03a_cff_illegal_rcurveline_10_args_accepted() {
    let mut cs = vec![139, 139, 21];
    cs.extend([139; 10]);
    cs.extend([25, 14]);
    assert_rejected(
        SafeFontV1,
        &make_cff_font(&cs),
        "illegal CFF rcurveline (opcode 25) with 10 arguments (spec requires 6k+2)",
    );
}

#[test]
fn repro_font_03b_cff_valid_rlinecurve_10_args_rejected() {
    let mut cs = vec![139, 139, 21];
    cs.extend([139; 10]);
    cs.extend([24, 14]);
    let res = accept(SafeFontV1, &make_cff_font(&cs), &mut fuel()).unwrap();
    assert!(
        matches!(res, AcceptResult::Accepted { .. }),
        "valid CFF rlinecurve (opcode 24) with 10 arguments (spec allows 2k+6) was falsely REJECTED: {res:?}"
    );
}

#[test]
fn repro_font_04_cff_unsigned_dict_offset_differential() {
    let name_len = 32744usize;
    let mut cff = vec![1, 0, 4, 1, 0, 1, 2];
    cff.extend(1u16.to_be_bytes());
    cff.extend(((name_len + 1) as u16).to_be_bytes());
    cff.extend(vec![b'A'; name_len]);
    cff.extend([0, 1, 1, 1, 5, 28, 0x80, 0x00, 17]);
    cff.extend([0, 0, 0, 0]);
    assert_eq!(cff.len(), 32768);
    cff.extend([0, 1, 1, 1, 2, 14]);
    let font = build_sfnt(
        true,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", vec![0, 0, 80, 0, 0, 1]),
            (b"hmtx", vec![1, 244, 0, 0]),
            (b"cmap", vec![0; 12]),
            (b"CFF ", cff),
        ],
    );
    assert_rejected(
        SafeFontV1,
        &font,
        "CFF Top DICT operator 28 0x80 0x00 is signed -32768 per Adobe TN #5176, not unsigned +32768",
    );
}

#[test]
fn repro_font_05a_glyf_composite_self_cycle_and_zero_padding() {
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 1;
    let mut comp = vec![0xFF, 0xFF];
    comp.extend([0; 8]);
    comp.extend([0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    comp.extend([0u8; 256]);
    let loca = ((comp.len() / 2) as u16).to_be_bytes();
    let font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", maxp),
            (b"hmtx", vec![1, 244, 0, 0]),
            (b"cmap", vec![0; 12]),
            (b"loca", vec![0, 0, loca[0], loca[1]]),
            (b"glyf", comp),
        ],
    );
    assert_rejected(
        SafeFontV1,
        &font,
        "self-recursive TrueType composite glyph (glyph 0 -> glyph 0) with 256 zero padding bytes",
    );
}

#[test]
fn repro_font_05b_tt_zero_numglyphs_accepted() {
    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 0;
    let font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", maxp),
            (b"hmtx", vec![0; 4]),
            (b"cmap", vec![0; 12]),
            (b"loca", vec![0, 0]),
            (b"glyf", vec![]),
        ],
    );
    assert_rejected(SafeFontV1, &font, "TrueType font with maxp.numGlyphs == 0");
}

#[test]
fn repro_deflate_01a_png_nonzero_padding_bits_smuggling() {
    let covert = vec![0x1Fu8; 128];
    let mut png_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut png_bytes,
        b"IHDR",
        &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0],
    );
    chunk(
        &mut png_bytes,
        b"IDAT",
        &zlib_with_covert_padding_bits(&[0, 20, 90, 240], &covert),
    );
    chunk(&mut png_bytes, b"IEND", &[]);
    assert_rejected(
        SafeImageV1,
        &png_bytes,
        "PNG IDAT carrying 640 covert non-zero bits in empty Deflate stored-block padding",
    );
}

#[test]
fn repro_deflate_01b_pdf_nonzero_padding_bits_smuggling() {
    let covert = vec![0x1Fu8; 128];
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    objs[3] = pdf_stream(
        "/Filter /FlateDecode",
        &zlib_with_covert_padding_bits(b"q /Im1 Do Q BT /F1 10 Tf (Do not pay.) Tj ET", &covert),
    );
    assert_rejected(
        SafePdfV1,
        &pdf_with(&objs, ""),
        "PDF FlateDecode stream carrying 640 covert non-zero bits in empty Deflate stored blocks",
    );
}

#[test]
fn repro_deflate_01c_docx_nonzero_padding_bits_smuggling() {
    let covert = vec![0x1Fu8; 128];
    let m = parts(SafeDocxV1);
    let covert_doc = deflate_with_covert_padding_bits(&m[2].1, &covert);
    let archive = zip_with_custom_headers(&m, 20, 0x0021_0000, 0, 0, Some((2, covert_doc)));
    assert_rejected(
        SafeDocxV1,
        &archive,
        "DOCX compressed word/document.xml carrying 640 covert non-zero bits in empty Deflate stored blocks",
    );
}

#[test]
fn repro_preserve_01_zero_page_counts_accepted() {
    let mut f = fuel();
    let v = verify_preservation(&[], &[], &[], &[], &[], &mut f).unwrap();
    assert!(
        matches!(v, PreservationVerdict::InvalidCoverInvariant(_)),
        "RFC 12 requires positive u32 page counts (>= 1), got {v:?}"
    );
}

#[test]
fn repro_preserve_02_refused_disposition_returns_preserved() {
    let atoms = [
        sample_atom("Do", "p1"),
        sample_atom("not", "p1"),
        sample_atom("pay.", "p1"),
    ];
    let covers = [ActiveCoverRef {
        action: ActiveActionCode::Refused,
        covered_keys: &[(1, "not")],
    }];
    let mut f = fuel();
    let v = verify_preservation(&atoms, &atoms, &[3], &[3], &covers, &mut f).unwrap();
    assert!(
        !matches!(v, PreservationVerdict::Preserved { .. }),
        "ActiveActionCode::Refused must NEVER yield PreservationVerdict::Preserved, got {v:?}"
    );
}

#[test]
fn repro_preserve_03_empty_and_non_ascii_multiline_ids_accepted() {
    let bad_atoms = [sample_atom("", ""), sample_atom("line1\n🔥", "owner\tbad")];
    let mut f = fuel();
    let v = verify_preservation(&bad_atoms, &bad_atoms, &[2], &[2], &[], &mut f).unwrap();
    assert!(
        matches!(v, PreservationVerdict::InvalidCoverInvariant(_)),
        "RFC 12 requires non-empty single-line ASCII identifiers, got {v:?}"
    );
}

#[test]
fn control_pdf_hex_name_escapes_and_structural_defenses_rejected() {
    let base_objs = objects(&jpeg(), &sfnt(false, None, false), false);
    for escaped in [
        "/J#53 1",
        "/Open#41ction <<>>",
        "/U#52I (x)",
        "/#41A <<>>",
        "/X#46A 1",
        "/#45mbeddedFiles 1",
    ] {
        let mut o = base_objs.clone();
        o[0] = format!("<< /Type /Catalog /Pages 2 0 R {escaped} >>").into_bytes();
        assert_rejected(SafePdfV1, &pdf_with(&o, ""), escaped);
    }
    for bad_stream in [
        b"BI /W 1 /H 1 /CS /G /BPC 8 ID x EI".as_slice(),
        b"/OC /L1 BDC BT /F1 10 Tf (x) Tj ET EMC",
        b"% comment\nq Q",
    ] {
        let mut o = base_objs.clone();
        o[3] = pdf_stream("", bad_stream);
        assert_rejected(SafePdfV1, &pdf_with(&o, ""), "disallowed PDF content op");
    }
}

#[test]
fn control_zip_and_ooxml_baseline_defenses_rejected() {
    let good = zip(&parts(SafeDocxV1));
    let mut preamble = b"JUNK".to_vec();
    preamble.extend(&good);
    assert_rejected(SafeDocxV1, &preamble, "ZIP preamble");
    let cd = good.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let mut gap = good.clone();
    gap.insert(cd, 0x00);
    assert_rejected(SafeDocxV1, &gap, "ZIP inter-entry gap");
    let mut m = parts(SafeDocxV1);
    replace(&mut m[2].1, "Do not pay.", "<![CDATA[Do not pay.]]>");
    assert_rejected(SafeDocxV1, &zip(&m), "XML CDATA");
    let mut m = parts(SafeDocxV1);
    replace(&mut m[3].1, "Target=", r#"TargetMode="external" Target="#);
    assert_rejected(SafeDocxV1, &zip(&m), "lowercase TargetMode=external");
    let mut m = parts(SafeDocxV1);
    replace(
        &mut m[2].1,
        "</w:body>",
        r#"<w:fldSimple w:instr="TEST"/></w:body>"#,
    );
    assert_rejected(SafeDocxV1, &zip(&m), "w:fldSimple");
    let mut m = parts(SafeDocxV1);
    replace(&mut m[0].1, "one.png", "one.PNG");
    replace(&mut m[3].1, "one.png", "one.PNG");
    m[4].0 = "word/media/one.PNG".into();
    assert_rejected(SafeDocxV1, &zip(&m), "uppercase .PNG");
}

#[test]
fn control_image_and_font_baseline_defenses_rejected() {
    let mut bad_png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut bad_png,
        b"IHDR",
        &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0],
    );
    let z = zlib(&[0, 20, 90, 240]);
    let (a, b) = z.split_at(z.len() / 2);
    chunk(&mut bad_png, b"IDAT", a);
    chunk(&mut bad_png, b"pHYs", &[0, 0, 0, 1, 0, 0, 0, 1, 0]);
    chunk(&mut bad_png, b"IDAT", b);
    chunk(&mut bad_png, b"IEND", &[]);
    assert_rejected(SafeImageV1, &bad_png, "non-contiguous IDAT");

    let mut bad_jpg = jpeg();
    let eoi = bad_jpg.len() - 2;
    bad_jpg.insert(eoi, 0xFF);
    assert_rejected(SafeImageV1, &bad_jpg, "JPEG FF FF fill byte");

    let mut maxp = vec![0u8; 32];
    maxp[1] = 1;
    maxp[5] = 2;
    let mut comp = vec![0xFF, 0xFF];
    comp.extend([0; 8]);
    comp.extend([0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]);
    let loca1 = ((comp.len() / 2) as u16).to_be_bytes();
    let font = build_sfnt(
        false,
        vec![
            (b"head", valid_head()),
            (b"hhea", valid_hhea()),
            (b"maxp", maxp),
            (b"hmtx", vec![0; 8]),
            (b"cmap", vec![0; 12]),
            (b"loca", vec![0, 0, loca1[0], loca1[1], loca1[0], loca1[1]]),
            (b"glyf", comp),
        ],
    );
    assert_rejected(SafeFontV1, &font, "composite WE_HAVE_INSTRUCTIONS");
}
