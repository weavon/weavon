use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, LeakPlace, Limit, ObjRef, RedactOptions, redact_pdf,
    verify_redaction,
};

use crate::common::{Pdf, no_repair, zlib};
use crate::redact::{places, redacted, report, text_target};

/// One page that shows `Hello` and refers to `count` Flate streams of
/// `len` zero bytes each from its `/PieceInfo`.
fn page_with_zeros(count: u32, len: usize) -> Vec<u8> {
    let zeros = zlib(&vec![0; len]);
    let refs: Vec<String> = (0..count)
        .map(|index| format!("{} 0 R", 10 + index))
        .collect();
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            &format!(
                "<</Type /Page /Parent 2 0 R /Contents 4 0 R /PieceInfo [{}] \
                 /Resources <</Font <</F1 5 0 R>>>>>>",
                refs.join(" ")
            ),
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    for index in 0..count {
        pdf.stream(10 + index, "/Filter /FlateDecode", &zeros);
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

const TERM: &str = "Q9Z7";

#[test]
fn a_stream_past_16_mib_is_unchecked_by_default() {
    let bytes = page_with_zeros(1, (16 << 20) + 1);
    let found = verify_redaction(
        &SliceSource(bytes.as_slice()),
        &[text_target(TERM)],
        no_repair(),
    )
    .unwrap();
    assert!(!found.clean, "{found:?}");
    assert_eq!(found.unchecked, [ObjRef::new(10, 0)], "{found:?}");
}

#[test]
fn the_default_limits_cap_one_stream_at_16_mib_and_all_streams_at_64_mib() {
    let limits = CosLimits::default();
    assert_eq!(limits.max_decoded_len, 16 << 20);
    assert_eq!(limits.max_total_decoded_len, 64 << 20);
}

#[test]
fn streams_past_the_total_stop_the_check_and_the_redaction() {
    let limits = CosLimits {
        max_decoded_len: 1 << 20,
        max_total_decoded_len: 4 << 20,
        ..no_repair()
    };
    let check =
        |bytes: &[u8]| verify_redaction(&SliceSource(bytes), &[text_target(TERM)], limits.clone());
    let five = page_with_zeros(5, 1 << 20);
    let error = check(&five).unwrap_err();
    assert!(
        matches!(error, CosError::Limit(Limit::TotalDecodedLen)),
        "{error:?}"
    );
    let source = SliceSource(five.as_slice());
    let doc = CosDoc::open(&source, limits.clone()).unwrap();
    let options = RedactOptions::default();
    let error = redact_pdf(&doc, &[text_target(TERM)], &options, &mut Vec::new()).unwrap_err();
    assert!(
        matches!(error, CosError::Limit(Limit::TotalDecodedLen)),
        "{error:?}"
    );
    let found = check(&page_with_zeros(3, 1 << 20)).unwrap();
    assert!(found.clean, "{found:?}");
}

fn page_with_inline_zeros(count: usize, len: usize) -> Vec<u8> {
    let zeros = zlib(&vec![0; len]);
    let mut content = b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET".to_vec();
    for _ in 0..count {
        content.extend_from_slice(
            b" q 10 0 0 10 72 600 cm BI /W 1024 /H 1024 /CS /G /BPC 8 /F /Fl ID ",
        );
        content.extend_from_slice(&zeros);
        content.extend_from_slice(b" EI Q");
    }
    page_with_content(&content)
}

#[test]
fn inline_images_past_the_total_stop_the_check_and_the_redaction() {
    let limits = CosLimits {
        max_decoded_len: 1 << 20,
        max_total_decoded_len: 4 << 20,
        ..no_repair()
    };
    let five = page_with_inline_zeros(5, 1 << 20);
    let found = verify_redaction(
        &SliceSource(five.as_slice()),
        &[text_target(TERM)],
        limits.clone(),
    );
    assert!(
        matches!(found, Err(CosError::Limit(Limit::TotalDecodedLen))),
        "{found:?}"
    );
    let source = SliceSource(five.as_slice());
    let doc = CosDoc::open(&source, limits.clone()).unwrap();
    let options = RedactOptions::default();
    let result = redact_pdf(&doc, &[text_target(TERM)], &options, &mut Vec::new());
    assert!(
        matches!(result, Err(CosError::Limit(Limit::TotalDecodedLen))),
        "{result:?}"
    );
    let three = page_with_inline_zeros(3, 1 << 20);
    let found =
        verify_redaction(&SliceSource(three.as_slice()), &[text_target(TERM)], limits).unwrap();
    assert!(found.clean, "{found:?}");
}

/// A page that draws form 10, where each form of `levels` draws the next
/// form two times. With `shift`, one copy moves and the other grows, so
/// each path through the forms has its own matrix.
fn form_fan_out(levels: u32, shift: bool, leaf: &str) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R \
             /Resources <</Font <</F1 5 0 R>> /XObject <</N 10 0 R>>>>>>",
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET /N Do")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    let twice: &[u8] = match shift {
        true => b"q 1 0 0 1 1 0 cm /N Do Q q 2 0 0 2 0 0 cm /N Do Q",
        false => b"/N Do /N Do",
    };
    let leaf = format!("BT /F1 1 Tf ({leaf}) Tj ET");
    for level in 0..levels {
        let num = 10 + level;
        let (data, xobjects) = match level + 1 == levels {
            true => (leaf.as_bytes(), String::new()),
            false => (twice, format!("/XObject <</N {} 0 R>>", num + 1)),
        };
        pdf.stream(
            num,
            &format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 612 792] \
                 /Resources <</Font <</F1 5 0 R>> {xobjects}>>"
            ),
            data,
        );
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn forms_that_draw_each_other_many_times_stop_at_the_content_limit() {
    let limits = CosLimits {
        max_content_ops: 1 << 14,
        ..no_repair()
    };
    for shift in [false, true] {
        let bytes = form_fan_out(25, shift, "x");
        let found = verify_redaction(
            &SliceSource(bytes.as_slice()),
            &[text_target(TERM)],
            limits.clone(),
        );
        assert!(
            matches!(found, Err(CosError::Limit(Limit::ContentOps))),
            "{found:?}"
        );
    }
    let bytes = form_fan_out(25, true, "x");
    let source = SliceSource(bytes.as_slice());
    let doc = CosDoc::open(&source, limits.clone()).unwrap();
    let options = RedactOptions::default();
    let result = redact_pdf(&doc, &[text_target("Hello")], &options, &mut Vec::new());
    assert!(
        matches!(result, Err(CosError::Limit(Limit::ContentOps))),
        "{result:?}"
    );
    let small = form_fan_out(10, true, "x");
    let found =
        verify_redaction(&SliceSource(small.as_slice()), &[text_target(TERM)], limits).unwrap();
    assert!(found.clean, "{found:?}");
    assert_eq!(CosLimits::default().max_content_ops, 1 << 19);
}

#[test]
fn each_draw_of_a_redacted_form_counts_against_the_content_limit() {
    let limits = CosLimits {
        max_content_ops: 1 << 10,
        ..no_repair()
    };
    for shift in [false, true] {
        let bytes = form_fan_out(16, shift, TERM);
        let source = SliceSource(bytes.as_slice());
        let doc = CosDoc::open(&source, limits.clone()).unwrap();
        let options = RedactOptions::default();
        let result = redact_pdf(&doc, &[text_target(TERM)], &options, &mut Vec::new());
        assert!(
            matches!(result, Err(CosError::Limit(Limit::ContentOps))),
            "shift {shift}: {result:?}"
        );
    }
    let (out, _) = redacted(
        &form_fan_out(4, false, TERM),
        &[text_target(TERM)],
        &RedactOptions::default(),
    );
    let found =
        verify_redaction(&SliceSource(out.as_slice()), &[text_target(TERM)], limits).unwrap();
    assert!(found.clean, "{found:?}");
}

#[test]
fn the_glyphs_of_each_form_run_count_against_the_form_glyph_limit() {
    let limits = CosLimits {
        max_form_glyphs: 1 << 14,
        ..no_repair()
    };
    let leaf = "x".repeat(1000);
    for shift in [false, true] {
        let bytes = form_fan_out(8, shift, &leaf);
        let found = verify_redaction(
            &SliceSource(bytes.as_slice()),
            &[text_target(TERM)],
            limits.clone(),
        );
        assert!(
            matches!(found, Err(CosError::Limit(Limit::FormGlyphs))),
            "shift {shift}: {found:?}"
        );
        let source = SliceSource(bytes.as_slice());
        let doc = CosDoc::open(&source, limits.clone()).unwrap();
        let options = RedactOptions::default();
        let result = redact_pdf(&doc, &[text_target(TERM)], &options, &mut Vec::new());
        assert!(
            matches!(result, Err(CosError::Limit(Limit::FormGlyphs))),
            "shift {shift}: {result:?}"
        );
    }
    let small = form_fan_out(3, true, &leaf);
    let found =
        verify_redaction(&SliceSource(small.as_slice()), &[text_target(TERM)], limits).unwrap();
    assert!(found.clean, "{found:?}");
    assert_eq!(CosLimits::default().max_form_glyphs, 1 << 16);
}

#[test]
fn a_form_that_inherits_another_font_through_a_second_form_is_redacted_there() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R \
             /Resources <</Font <</F1 5 0 R>> /XObject <</Fm1 6 0 R /FmW 7 0 R>>>>>>",
        )
        .stream(4, "", b"/Fm1 Do /FmW Do")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        )
        .stream(
            6,
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
            b"BT /F1 12 Tf 72 700 Td (ABC) Tj ET",
        )
        .stream(
            7,
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792] \
             /Resources <</Font <</F1 8 0 R>> /XObject <</Fm1 6 0 R>>>>",
            b"/Fm1 Do",
        )
        .object(
            8,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding <</Type /Encoding \
             /BaseEncoding /WinAnsiEncoding /Differences [65 /S 66 /E 67 /C]>>>>",
        );
    pdf.xref_table("/Root 1 0 R");
    let before = verify_redaction(
        &SliceSource(pdf.bytes.as_slice()),
        &[text_target("SEC")],
        no_repair(),
    )
    .unwrap();
    assert!(!before.clean, "{before:?}");
    let (out, stats) = redacted(&pdf.bytes, &[text_target("SEC")], &RedactOptions::default());
    assert_eq!(stats.glyphs, 3, "{stats:?}");
    let after = verify_redaction(
        &SliceSource(out.as_slice()),
        &[text_target("SEC")],
        no_repair(),
    )
    .unwrap();
    assert!(after.clean, "{after:?}");
    let abc = verify_redaction(
        &SliceSource(out.as_slice()),
        &[text_target("ABC")],
        no_repair(),
    )
    .unwrap();
    assert!(!abc.clean, "the direct draw keeps its text: {abc:?}");
}

#[test]
fn a_term_in_an_inline_image_behind_any_filter_fails_the_check_and_leaves_with_the_image() {
    let a85 = b";0?SaF<GX9@rc.&~>";
    let hex: String = zlib(b"CANARY_AHX_9")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let lzw = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
    let cases: [(&str, Vec<u8>, &str); 4] = [
        ("/Fl", zlib(b"CANARY_FL_7"), "CANARY_FL_7"),
        ("/A85", a85.to_vec(), "Quiet secret"),
        ("[/AHx /Fl]", format!("{hex}>").into_bytes(), "CANARY_AHX_9"),
        ("/LZW", lzw.to_vec(), "-----A---B"),
    ];
    for (filter, data, term) in cases {
        let mut content = b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET q 10 0 0 10 72 600 cm BI /W 1 \
                            /H 1 /CS /G /BPC 8 /F "
            .to_vec();
        content.extend_from_slice(filter.as_bytes());
        content.extend_from_slice(b" ID ");
        content.extend_from_slice(&data);
        content.extend_from_slice(b" EI Q");
        let bytes = page_with_content(&content);
        let found = verify_redaction(
            &SliceSource(bytes.as_slice()),
            &[text_target(term)],
            no_repair(),
        )
        .unwrap();
        assert!(!found.clean, "{filter}: {found:?}");
        let (out, stats) = redacted(&bytes, &[text_target(term)], &RedactOptions::default());
        assert_eq!(
            (stats.images, stats.unchecked),
            (1, 0),
            "{filter}: {stats:?}"
        );
        let found = verify_redaction(
            &SliceSource(out.as_slice()),
            &[text_target(term)],
            no_repair(),
        )
        .unwrap();
        assert!(found.clean, "{filter}: {found:?}");
        let hello = verify_redaction(
            &SliceSource(out.as_slice()),
            &[text_target("Hello")],
            no_repair(),
        )
        .unwrap();
        assert!(!hello.clean, "{filter}: the text stays");
    }
}

fn page_with_content(content: &[u8]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>",
        )
        .stream(4, "", content)
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn a_term_in_a_live_font_program_fails_the_check_and_the_redaction_counts_it() {
    let program = zlib(b"\x00\x01\x00\x00PADCANARY_FONTFILE_SECRET_9911END");
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>",
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /TrueType /BaseFont /Demo /FirstChar 72 /LastChar 111 \
             /Widths [500] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R>>",
        )
        .object(
            6,
            "<</Type /FontDescriptor /FontName /Demo /Flags 32 /FontBBox [0 0 1000 1000] \
             /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 7 0 R>>",
        )
        .stream(7, "/Filter /FlateDecode", &program);
    pdf.xref_table("/Root 1 0 R");
    let term = [text_target("CANARY_FONTFILE_SECRET_9911")];
    let found = verify_redaction(&SliceSource(pdf.bytes.as_slice()), &term, no_repair()).unwrap();
    assert_eq!(
        found
            .leaks
            .iter()
            .map(|leak| leak.place)
            .collect::<Vec<_>>(),
        [LeakPlace::Stream(ObjRef::new(7, 0))],
        "{found:?}"
    );
    let source = SliceSource(pdf.bytes.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let stats = redact_pdf(&doc, &term, &RedactOptions::default(), &mut Vec::new()).unwrap();
    assert_eq!(stats.unchecked, 1, "{stats:?}");
    let hello = verify_redaction(
        &SliceSource(pdf.bytes.as_slice()),
        &[text_target("Hello")],
        no_repair(),
    )
    .unwrap();
    let program = LeakPlace::Stream(ObjRef::new(7, 0));
    assert!(
        !hello.leaks.iter().any(|leak| leak.place == program),
        "{hello:?}"
    );
}

#[test]
fn a_font_program_of_a_direct_font_descriptor_is_not_emptied() {
    let program = zlib(b"\x00\x01\x00\x00PADCANARY_INLINE_FD_4242END");
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>",
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /TrueType /BaseFont /Demo /FirstChar 72 /LastChar 111 \
             /Widths [500] /Encoding /WinAnsiEncoding /FontDescriptor <</Type /FontDescriptor \
             /FontName /Demo /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
             /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 6 0 R>>>>",
        )
        .stream(6, "/Filter /FlateDecode", &program);
    pdf.xref_table("/Root 1 0 R");
    let term = [text_target("CANARY_INLINE_FD_4242")];
    let source = SliceSource(pdf.bytes.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let stats = redact_pdf(&doc, &term, &RedactOptions::default(), &mut Vec::new()).unwrap();
    assert_eq!((stats.unchecked, stats.streams), (1, 0), "{stats:?}");
}

#[test]
fn a_term_under_a_predefined_unicode_cmap_fails_the_check_and_leaves_the_text() {
    let cases: [(&str, &str, &str, &str); 3] = [
        ("UniGB-UCS2-H", "公开机密文件", "机密", "公开"),
        ("UniJIS-UTF16-H", "日本語𠀋テスト", "語𠀋", "テスト"),
        ("UniKS-UTF32-H", "한국어 비밀", "비밀", "한국어"),
    ];
    for (cmap, text, term, kept) in cases {
        let units: Vec<u8> = match cmap {
            "UniGB-UCS2-H" | "UniJIS-UTF16-H" => {
                text.encode_utf16().flat_map(u16::to_be_bytes).collect()
            }
            _ => text
                .chars()
                .flat_map(|c| u32::from(c).to_be_bytes())
                .collect(),
        };
        let hex: String = units.iter().map(|b| format!("{b:02X}")).collect();
        let content = format!("BT /F1 12 Tf 72 700 Td <{hex}> Tj ET");
        let mut pdf = Pdf::new();
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(
                2,
                "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
            )
            .object(
                3,
                "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>",
            )
            .stream(4, "/Filter /FlateDecode", &zlib(content.as_bytes()))
            .object(
                5,
                &format!(
                    "<</Type /Font /Subtype /Type0 /BaseFont /CJK /Encoding /{cmap} \
                     /DescendantFonts [6 0 R]>>"
                ),
            )
            .object(
                6,
                "<</Type /Font /Subtype /CIDFontType0 /BaseFont /CJK /DW 1000 \
                 /CIDSystemInfo <</Registry (Adobe) /Ordering (GB1) /Supplement 2>>>>",
            );
        pdf.xref_table("/Root 1 0 R");
        assert_eq!(
            places(&report(&pdf.bytes, &[term])),
            [LeakPlace::PageText { page: 1 }],
            "{cmap}"
        );
        let (out, stats) = redacted(&pdf.bytes, &[text_target(term)], &RedactOptions::default());
        assert_eq!((stats.unchecked, stats.glyphs), (0, 2), "{cmap} {stats:?}");
        assert!(report(&out, &[term]).leaks.is_empty(), "{cmap}");
        assert_eq!(
            places(&report(&out, &[kept])),
            [LeakPlace::PageText { page: 1 }],
            "{cmap}"
        );
    }
}
