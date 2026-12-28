use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, LeakPlace, Rect, RedactOptions, RedactTarget, count_text_matches, remaining_text,
    verify_redaction,
};

use crate::common::{Pdf, no_repair};
use crate::poppler::pdftotext;
use crate::redact::{one_page, places, redacted, report, text_target};

fn font_page(glyph_names: &[&str], to_unicode: Option<&[&str]>) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let diffs: String = glyph_names.iter().map(|name| format!("/{name}")).collect();
    let codes: String = (0..glyph_names.len())
        .map(|i| char::from(b'A' + i as u8))
        .collect();
    let to_u_entry = if to_unicode.is_some() {
        " /ToUnicode 7 0 R"
    } else {
        ""
    };
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F2 6 0 R>>>>>>",
        )
        .stream(
            4,
            "",
            format!("BT /F2 12 Tf 72 700 Td ({codes}) Tj ET").as_bytes(),
        )
        .object(
            6,
            &format!(
                "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica \
                 /Encoding <</Differences [65{diffs}]>>{to_u_entry}>>"
            ),
        );
    if let Some(entries) = to_unicode {
        let mut cmap = format!(
            "begincmap 1 begincodespacerange <00><FF> endcodespacerange {} beginbfchar\n",
            entries.len()
        );
        for (i, text) in entries.iter().enumerate() {
            let hex: String = text
                .encode_utf16()
                .map(|unit| format!("{unit:04X}"))
                .collect();
            cmap.push_str(&format!("<{:02X}><{hex}>\n", 65 + i));
        }
        cmap.push_str("endbfchar endcmap");
        pdf.stream(7, "", cmap.as_bytes());
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn annot_utf16_page(body: &str) -> Vec<u8> {
    let hex: String = body
        .encode_utf16()
        .map(|unit| format!("{unit:04X}"))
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
                "<</Type /Page /Parent 2 0 R /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>>>> \
                 /Annots [<</Type /Annot /Subtype /Text /Rect [10 10 50 50] /Contents <FEFF{hex}>>>]>>"
            ),
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (hi) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn line_end_hyphenated_names_are_detected_and_redacted() {
    let cases: [(&str, Vec<u8>, &str); 5] = [
        (
            "capitals across T*",
            one_page(b"BT /F1 12 Tf 14 TL 500 700 Td (the SECRET-) Tj T* (CODE end) Tj ET"),
            "SECRETCODE",
        ),
        (
            "ascii hyphen across T*",
            one_page(b"BT /F1 12 Tf 14 TL 500 700 Td (the Zanzi-) Tj T* (bar deal) Tj ET"),
            "Zanzibar",
        ),
        (
            "winansi soft hyphen across T*",
            one_page(b"BT /F1 12 Tf 14 TL 500 700 Td (the Zanzi\\255) Tj T* (bar deal) Tj ET"),
            "Zanzibar",
        ),
        (
            "actualtext soft hyphen across separate BT lines",
            one_page(
                b"BT /F1 11 Tf 72 661.92 Td (representative Con) Tj ET\n\
                  BT 538.71 661.92 Td /Span <</ActualText <FEFF00AD>>> BDC /F1 11 Tf (-) Tj EMC ET\n\
                  BT /F1 11 Tf 72 646.52 Td (stantinopoulos shall receive) Tj ET",
            ),
            "Constantinopoulos",
        ),
        (
            "unicode U+2010 hyphen across lines",
            {
                let mut pdf = Pdf::new();
                let cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange \
                    1 beginbfchar\n<2D><2010>\nendbfchar endcmap";
                pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
                    .object(
                        2,
                        "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
                    )
                    .object(
                        3,
                        "<</Type /Page /Parent 2 0 R /Contents 4 0 R \
                         /Resources <</Font <</F1 5 0 R>>>>>>",
                    )
                    .stream(
                        4,
                        "",
                        b"BT /F1 12 Tf 14 TL 500 700 Td (the Zanzi-) Tj T* (bar deal) Tj ET",
                    )
                    .object(
                        5,
                        "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica \
                         /Encoding /WinAnsiEncoding /ToUnicode 6 0 R>>",
                    )
                    .stream(6, "", cmap.as_bytes());
                pdf.xref_table("/Root 1 0 R");
                pdf.bytes
            },
            "Zanzibar",
        ),
    ];

    for (label, base, term) in cases {
        let before = report(&base, &[term]);
        assert!(
            !before.clean && places(&before).contains(&LeakPlace::PageText { page: 1 }),
            "{label}: verify-redaction before redaction must fail: {before:?}"
        );

        let (out, stats) = redacted(&base, &[text_target(term)], &RedactOptions::default());
        assert!(stats.glyphs >= term.len() as u64, "{label}: {stats:?}");
        let after = report(&out, &[term]);
        assert!(
            after.clean,
            "{label}: after redaction must be clean: {after:?}"
        );
        if let Some(text) = pdftotext(&out) {
            let joined = text.to_lowercase().replace("-\n", "").replace('\n', "");
            assert!(
                !joined.contains(&term.to_lowercase()),
                "{label}: pdftotext still contains {term}: {text:?}"
            );
        }
    }

    let compound = one_page(b"BT /F1 12 Tf 14 TL 500 700 Td (a well-) Tj T* (known fact) Tj ET");
    let before = report(&compound, &["well-known"]);
    assert!(
        !before.clean,
        "compound hyphenated term must fail before: {before:?}"
    );
    let (out, _) = redacted(
        &compound,
        &[text_target("well-known")],
        &RedactOptions::default(),
    );
    assert!(report(&out, &["well-known"]).clean);
}

#[test]
fn glyph_name_and_unicode_ligatures_are_detected_and_redacted() {
    let cases: [(&str, Vec<u8>, &str); 15] = [
        (
            "ffi glyph name",
            font_page(&["G", "r", "i", "ffi", "n"], None),
            "Griffin",
        ),
        (
            "f_f_i glyph name",
            font_page(&["G", "r", "i", "f_f_i", "n"], None),
            "Griffin",
        ),
        (
            "ff glyph name",
            font_page(&["G", "r", "i", "ff", "i", "n"], None),
            "Griffin",
        ),
        (
            "fi glyph name",
            font_page(&["G", "r", "i", "f", "fi", "n"], None),
            "Griffin",
        ),
        (
            "fl glyph name",
            font_page(&["W", "a", "f", "fl", "e"], None),
            "Waffle",
        ),
        (
            "ffl glyph name",
            font_page(&["W", "a", "ffl", "e"], None),
            "Waffle",
        ),
        ("st glyph name", font_page(&["C", "a", "st"], None), "Cast"),
        ("ct glyph name", font_page(&["F", "a", "ct"], None), "Fact"),
        (
            "ToUnicode U+FB00",
            font_page(
                &["W", "a", "x", "l", "e"],
                Some(&["W", "a", "\u{FB00}", "l", "e"]),
            ),
            "Waffle",
        ),
        (
            "ToUnicode U+FB01",
            font_page(
                &["G", "r", "i", "f", "x", "n"],
                Some(&["G", "r", "i", "f", "\u{FB01}", "n"]),
            ),
            "Griffin",
        ),
        (
            "ToUnicode U+FB02",
            font_page(
                &["W", "a", "f", "x", "e"],
                Some(&["W", "a", "f", "\u{FB02}", "e"]),
            ),
            "Waffle",
        ),
        (
            "ToUnicode U+FB03",
            font_page(
                &["G", "r", "i", "x", "n"],
                Some(&["G", "r", "i", "\u{FB03}", "n"]),
            ),
            "Griffin",
        ),
        (
            "ToUnicode U+FB04",
            font_page(&["W", "a", "x", "e"], Some(&["W", "a", "\u{FB04}", "e"])),
            "Waffle",
        ),
        (
            "ToUnicode U+FB05",
            font_page(&["C", "a", "x"], Some(&["C", "a", "\u{FB05}"])),
            "Cast",
        ),
        (
            "ToUnicode U+FB06",
            font_page(&["C", "a", "x"], Some(&["C", "a", "\u{FB06}"])),
            "Cast",
        ),
    ];

    for (label, base, term) in cases {
        let before = report(&base, &[term]);
        assert!(
            !before.clean && places(&before).contains(&LeakPlace::PageText { page: 1 }),
            "{label}: verify-redaction before must fail: {before:?}"
        );
        let (out, stats) = redacted(&base, &[text_target(term)], &RedactOptions::default());
        assert!(stats.glyphs >= 3, "{label}: {stats:?}");
        let after = report(&out, &[term]);
        assert!(after.clean, "{label}: after must be clean: {after:?}");
        if let Some(text) = pdftotext(&out) {
            assert!(text.trim().is_empty(), "{label}: leaked {text:?}");
        }
    }

    let annot = annot_utf16_page("Gri\u{FB03}n");
    assert!(!report(&annot, &["Griffin"]).clean);
    let (out, _) = redacted(&annot, &[text_target("Griffin")], &RedactOptions::default());
    assert!(report(&out, &["Griffin"]).clean);
}

#[test]
fn unicode_equivalent_forms_are_detected_and_redacted() {
    let cases: [(&str, Vec<u8>, &str); 13] = [
        (
            "NFD text vs NFC term",
            font_page(&["J", "o", "s", "x"], Some(&["J", "o", "s", "e\u{0301}"])),
            "Jos\u{00E9}",
        ),
        (
            "split-glyph NFD text vs NFC term",
            font_page(
                &["J", "o", "s", "x", "y"],
                Some(&["J", "o", "s", "e", "\u{0301}"]),
            ),
            "Jos\u{00E9}",
        ),
        (
            "NFC text vs NFD term",
            font_page(&["J", "o", "s", "eacute"], None),
            "Jose\u{0301}",
        ),
        (
            "ZWJ inside word",
            font_page(&["Z", "a", "x", "n"], Some(&["Z", "a", "\u{200D}", "n"])),
            "Zan",
        ),
        (
            "ZWNJ inside word",
            font_page(&["Z", "a", "x", "n"], Some(&["Z", "a", "\u{200C}", "n"])),
            "Zan",
        ),
        (
            "soft hyphen inside word",
            font_page(&["Z", "a", "x", "n"], Some(&["Z", "a", "\u{00AD}", "n"])),
            "Zan",
        ),
        (
            "word joiner inside word",
            font_page(&["Z", "a", "x", "n"], Some(&["Z", "a", "\u{2060}", "n"])),
            "Zan",
        ),
        (
            "fullwidth ASCII",
            font_page(
                &["x", "y", "z"],
                Some(&["\u{FF3A}", "\u{FF41}", "\u{FF4E}"]),
            ),
            "Zan",
        ),
        (
            "curly apostrophe vs straight",
            font_page(&["O", "quoteright", "N", "e", "i", "l", "l"], None),
            "O'Neill",
        ),
        (
            "en dash vs hyphen",
            font_page(&["A", "endash", "B", "one"], None),
            "A-B1",
        ),
        (
            "sharp s vs SS case folding",
            font_page(&["S", "t", "r", "a", "germandbls", "e"], None),
            "STRASSE",
        ),
        ("annot NFD", annot_utf16_page("Jose\u{0301}"), "Jos\u{00E9}"),
        (
            "annot soft hyphen and ZWJ",
            annot_utf16_page("Zan\u{00AD}\u{200D}zibar"),
            "Zanzibar",
        ),
    ];

    for (label, base, term) in cases {
        let before = report(&base, &[term]);
        assert!(
            !before.clean,
            "{label}: verify-redaction before must fail: {before:?}"
        );
        let source = SliceSource(base.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let rest_before = remaining_text(
            &doc,
            &[RedactTarget::Text {
                text: term.to_owned(),
                ignore_case: true,
            }],
        )
        .unwrap();
        assert!(
            rest_before.holds_target,
            "{label}: remaining_text must report holds_target before redaction"
        );

        let (out, _) = redacted(&base, &[text_target(term)], &RedactOptions::default());
        let after = report(&out, &[term]);
        assert!(
            after.clean,
            "{label}: after redaction must be clean: {after:?}"
        );
        if !label.starts_with("annot")
            && let Some(text) = pdftotext(&out)
        {
            assert!(text.trim().is_empty(), "{label}: leaked {text:?}");
        }
    }
}

fn xmp_desc_page(desc_body: &str) -> Vec<u8> {
    let xmp = format!(
        "<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
         <dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{desc_body}</rdf:li></rdf:Alt></dc:description>\
         </rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    );
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Metadata 6 0 R>>")
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
             /Resources <</Font <</F1 5 0 R>>>>>>",
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello world) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        )
        .stream(6, "/Type /Metadata /Subtype /XML", xmp.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn uri_link_page(uri_obj: &str) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            3,
            &format!(
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>>>> \
                 /Annots [<</Type /Annot /Subtype /Link /Rect [10 10 50 50] \
                 /A <</S /URI /URI {uri_obj}>>>>]>>"
            ),
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Hello world) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn escaped_xmp_markup_and_percent_encoded_uris_are_detected_and_redacted() {
    let xmp_cases = [
        ("xmpbr", "Zan&lt;br/&gt;zibar"),
        ("xmpbr2", "Zan&lt;br&gt;&lt;/br&gt;zibar"),
        ("xmpwbr", "Zan&lt;wbr&gt;zibar"),
        ("xmpbi", "&lt;b&gt;Zan&lt;/b&gt;zibar"),
        ("xmpdblent", "Zan&amp;#122;ibar"),
        ("xmpdblent_hex", "Zan&amp;#x7a;ibar"),
        ("xmpshy", "Zan&#173;zibar"),
        ("xmp_keep_around", "keep Zan&lt;br/&gt;zibar safe"),
    ];
    for (label, body) in xmp_cases {
        let base = xmp_desc_page(body);
        let before = report(&base, &["Zanzibar"]);
        assert!(
            !before.clean,
            "{label}: verify-redaction before must fail: {before:?}"
        );
        let source = SliceSource(base.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let rest_before = remaining_text(&doc, &[text_target("Zanzibar")]).unwrap();
        assert!(
            rest_before.holds_target,
            "{label}: remaining_text must report holds_target before redaction"
        );
        let (out, _) = redacted(&base, &[text_target("Zanzibar")], &RedactOptions::default());
        let after = report(&out, &["Zanzibar"]);
        assert!(
            after.clean,
            "{label}: after redaction must be clean: {after:?}"
        );
        let out_src = SliceSource(out.as_slice());
        let out_doc = CosDoc::open(&out_src, no_repair()).unwrap();
        let rest_after = remaining_text(&out_doc, &[text_target("Zanzibar")]).unwrap();
        assert!(
            !rest_after.holds_target,
            "{label}: remaining_text after redaction must not hold target: {:?}",
            rest_after.texts
        );
        let joined_after = rest_after.texts.join("\n").to_ascii_lowercase();
        assert!(
            !joined_after.contains("zibar") && !joined_after.contains("ibar"),
            "{label}: fragment leaked in remaining text: {joined_after:?}"
        );
        if label == "xmp_keep_around" {
            assert!(
                joined_after.contains("keep") && joined_after.contains("safe"),
                "{label}: surrounding clean XMP text should be preserved: {joined_after:?}"
            );
        }
    }

    let uri_cases = [
        (
            "annotURIpct",
            "(https://x.example/%5A%61nzibar)",
            "Zanzibar",
        ),
        (
            "annotURIpct_utf16",
            "<FEFF00680074007400700073003A002F002F0078002E006500780061006D0070006C0065002F002500350041002500360031006E007A0069006200610072>",
            "Zanzibar",
        ),
        (
            "annotURIpct_utf8",
            "(https://x.example/Jos%C3%A9)",
            "Jos\u{00E9}",
        ),
    ];
    for (label, uri_obj, term) in uri_cases {
        let base = uri_link_page(uri_obj);
        let before = report(&base, &[term]);
        assert!(
            !before.clean,
            "{label}: verify-redaction before must fail: {before:?}"
        );
        let source = SliceSource(base.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let rest_before = remaining_text(&doc, &[text_target(term)]).unwrap();
        assert!(
            rest_before.holds_target,
            "{label}: remaining_text must report holds_target before redaction"
        );
        let (out, _) = redacted(&base, &[text_target(term)], &RedactOptions::default());
        let after = report(&out, &[term]);
        assert!(
            after.clean,
            "{label}: after redaction must be clean: {after:?}"
        );
        let out_src = SliceSource(out.as_slice());
        let out_doc = CosDoc::open(&out_src, no_repair()).unwrap();
        let rest_after = remaining_text(&out_doc, &[text_target(term)]).unwrap();
        assert!(
            !rest_after.holds_target,
            "{label}: remaining_text after redaction must not hold target: {:?}",
            rest_after.texts
        );
        let joined_after = rest_after.texts.join("\n").to_ascii_lowercase();
        assert!(
            !joined_after.contains("nzibar") && !joined_after.contains("%5a"),
            "{label}: URI fragment leaked: {joined_after:?}"
        );
    }
}

fn tiling_pattern_page(page_content: &[u8]) -> Vec<u8> {
    let pattern_stream =
        b"BT /F1 12 Tf 200 400 Td (SECRETX) Tj ET\nBT /F1 12 Tf 200 600 Td (KEEPME) Tj ET\n";
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
             /Resources <</Font <</F1 5 0 R>> /Pattern <</P0 6 0 R>>>>>>",
        )
        .stream(4, "", page_content)
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        )
        .stream(
            6,
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 \
             /BBox [0 0 612 792] /XStep 612 /YStep 792 /Resources <</Font <</F1 5 0 R>>>>",
            pattern_stream,
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn tiling_pattern_rect_redaction_purges_pattern_stream_and_verifies() {
    let base = tiling_pattern_page(b"/Pattern cs /P0 scn 190 390 100 30 re f");
    let secret_region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(190.0, 390.0, 280.0, 420.0).unwrap(),
    };
    let unpainted_region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(190.0, 590.0, 280.0, 620.0).unwrap(),
    };

    let before = verify_redaction(
        &SliceSource(base.as_slice()),
        std::slice::from_ref(&secret_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        !before.clean,
        "verify-redaction --rect must detect tiling pattern text inside region: {before:?}"
    );
    assert!(
        before
            .leaks
            .iter()
            .any(|leak| leak.place == LeakPlace::Area { page: 1 }),
        "expected Area leak on page 1: {before:?}"
    );

    let unpainted = verify_redaction(
        &SliceSource(base.as_slice()),
        std::slice::from_ref(&unpainted_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        unpainted.clean,
        "unpainted part of tiling pattern cell must not trigger Area leak: {unpainted:?}"
    );

    let (out, _) = redacted(
        &base,
        std::slice::from_ref(&secret_region),
        &RedactOptions::default(),
    );
    let after = verify_redaction(
        &SliceSource(out.as_slice()),
        std::slice::from_ref(&secret_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        after.clean,
        "after region redaction verify-redaction must be clean: {after:?}"
    );
    assert!(
        !out.windows(b"SECRETX".len()).any(|w| w == b"SECRETX"),
        "SECRETX raw bytes leaked into output PDF"
    );
    let probe_result = report(&out, &["SECRETX"]);
    assert!(
        probe_result.clean,
        "SECRETX survived in pattern stream after region redaction: {probe_result:?}"
    );
}

#[test]
fn partially_kept_tiling_pattern_redacts_secret_and_keeps_outside_text() {
    let base = tiling_pattern_page(b"/Pattern cs /P0 scn 190 390 100 30 re f 190 590 100 30 re f");
    let secret_region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(190.0, 390.0, 280.0, 420.0).unwrap(),
    };
    let keep_region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(190.0, 590.0, 280.0, 620.0).unwrap(),
    };

    let before = verify_redaction(
        &SliceSource(base.as_slice()),
        std::slice::from_ref(&secret_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        !before.clean,
        "verify-redaction --rect must fail before redaction: {before:?}"
    );

    let (out, _) = redacted(
        &base,
        std::slice::from_ref(&secret_region),
        &RedactOptions::default(),
    );
    let after = verify_redaction(
        &SliceSource(out.as_slice()),
        std::slice::from_ref(&secret_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        after.clean,
        "after region redaction verify-redaction --rect must be clean: {after:?}"
    );
    let probe_result = report(&out, &["SECRETX"]);
    assert!(
        probe_result.clean,
        "SECRETX survived in partially kept tiling pattern stream: {probe_result:?}"
    );
    let keep_check = verify_redaction(
        &SliceSource(out.as_slice()),
        std::slice::from_ref(&keep_region),
        no_repair(),
    )
    .unwrap();
    assert!(
        !keep_check.clean,
        "KEEPME painted outside the redacted rect should remain painted: {keep_check:?}"
    );
}

fn colored_tiling_pdf(two: bool, stroke: bool, step: i32) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let pat_dict = format!(
        "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 \
         /BBox [0 0 100 100] /XStep {step} /YStep {step} /Resources <</Font <</F1 5 0 R>>>>"
    );
    let page_ops = match (two, stroke) {
        (false, false) => "/Pattern cs /P0 scn 10 10 50 50 re f 110 10 50 50 re f",
        (true, false) => "/Pattern cs /P0 scn 10 10 50 50 re f /P1 scn 110 10 50 50 re f",
        (false, true) => "/Pattern CS /P0 SCN 10 10 50 50 re S 110 10 50 50 re S",
        (true, true) => "/Pattern CS /P0 SCN 10 10 50 50 re S /P1 SCN 110 10 50 50 re S",
    };
    let pat_res = if two {
        "/Pattern <</P0 6 0 R /P1 7 0 R>>"
    } else {
        "/Pattern <</P0 6 0 R>>"
    };
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
        .object(
            3,
            &format!(
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>> {pat_res}>>>>"
            ),
        )
        .stream(4, "", page_ops.as_bytes())
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        )
        .stream(6, &pat_dict, b"1 0 0 rg 20 20 30 30 re f");
    if two {
        pdf.stream(7, &pat_dict, b"0 0 1 rg 20 20 30 30 re f");
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn page_content_bytes(bytes: &[u8]) -> (Vec<u8>, weavon_cos::Dict) {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let page = doc.pages().unwrap().into_iter().next().unwrap();
    let contents = page.dict.get(b"Contents").unwrap();
    let mut joined = Vec::new();
    match doc.resolve(contents).unwrap() {
        weavon_cos::Indirect::Stream(stream) => {
            joined.extend_from_slice(&doc.decode_stream(&stream).unwrap());
        }
        weavon_cos::Indirect::Object(weavon_cos::Object::Array(refs)) => {
            for item in refs {
                if let weavon_cos::Indirect::Stream(stream) = doc.resolve(&item).unwrap() {
                    joined.extend_from_slice(&doc.decode_stream(&stream).unwrap());
                    joined.push(b'\n');
                }
            }
        }
        other => panic!("unexpected page Contents: {other:?}"),
    }
    let resources = match doc.resolve(page.get(b"Resources").unwrap()).unwrap() {
        weavon_cos::Indirect::Object(weavon_cos::Object::Dict(dict)) => dict,
        other => panic!("unexpected page Resources: {other:?}"),
    };
    (joined, resources)
}

#[test]
fn shared_tiling_pattern_keeps_unselected_shape_for_positive_and_negative_steps() {
    let region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(10.0, 10.0, 60.0, 60.0).unwrap(),
    };
    for step in [100, -100] {
        let base = colored_tiling_pdf(false, false, step);
        let (out, _) = redacted(
            &base,
            std::slice::from_ref(&region),
            &RedactOptions::default(),
        );
        let after = verify_redaction(
            &SliceSource(out.as_slice()),
            std::slice::from_ref(&region),
            no_repair(),
        )
        .unwrap();
        assert!(after.clean, "step={step}: {after:?}");

        let source = SliceSource(out.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let (_, resources) = page_content_bytes(&out);
        let patterns = match doc.resolve(resources.get(b"Pattern").unwrap()).unwrap() {
            weavon_cos::Indirect::Object(weavon_cos::Object::Dict(dict)) => dict,
            other => panic!("step={step}: expected Pattern dict, got {other:?}"),
        };
        let pat_stream = match doc.resolve(patterns.get(b"P0").unwrap()).unwrap() {
            weavon_cos::Indirect::Stream(stream) => doc.decode_stream(&stream).unwrap(),
            other => panic!("step={step}: expected P0 stream, got {other:?}"),
        };
        let pat_text = String::from_utf8_lossy(&pat_stream);
        assert!(
            pat_text.contains("20 20 30 30 re"),
            "step={step}: shared tiling pattern cell lost its drawing used outside the redacted rect: {pat_text:?}"
        );
    }
}

#[test]
fn removing_one_tiling_pattern_preserves_color_space_for_following_fill_and_stroke_patterns() {
    let region = RedactTarget::Region {
        page: 1,
        rect: Rect::new(10.0, 10.0, 60.0, 60.0).unwrap(),
    };
    for (label, stroke, bad_op, next_op) in [
        ("fill", false, "0 g\n", "/P1 scn"),
        ("stroke", true, "0 G\n", "/P1 SCN"),
    ] {
        let base = colored_tiling_pdf(true, stroke, 100);
        let (out, _) = redacted(
            &base,
            std::slice::from_ref(&region),
            &RedactOptions::default(),
        );
        let after = verify_redaction(
            &SliceSource(out.as_slice()),
            std::slice::from_ref(&region),
            no_repair(),
        )
        .unwrap();
        assert!(after.clean, "{label}: {after:?}");

        let (content, resources) = page_content_bytes(&out);
        let content_str = String::from_utf8_lossy(&content);
        let next_pos = content_str
            .find(next_op)
            .unwrap_or_else(|| panic!("{label}: missing {next_op} in {content_str:?}"));
        let before_next = &content_str[..next_pos];
        assert!(
            !before_next.contains(bad_op),
            "{label}: removing /P0 injected {bad_op:?} before {next_op}, clobbering /Pattern color space: {content_str:?}"
        );
        assert!(
            !before_next.contains("/P0"),
            "{label}: /P0 selection still present in {content_str:?}"
        );

        let source = SliceSource(out.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let patterns = match doc.resolve(resources.get(b"Pattern").unwrap()).unwrap() {
            weavon_cos::Indirect::Object(weavon_cos::Object::Dict(dict)) => dict,
            other => panic!("{label}: expected Pattern dict, got {other:?}"),
        };
        assert!(
            patterns.get(b"P0").is_none(),
            "{label}: pruned /P0 stayed in /Resources /Pattern"
        );
        assert!(
            patterns.get(b"P1").is_some(),
            "{label}: kept /P1 missing from /Resources /Pattern"
        );
    }
}

#[test]
fn xmp_percent_encoded_uri_redacts_only_matched_term_and_keeps_surrounding_text() {
    let cases = [
        (
            "percent_encoded_uri",
            "Caf\u{00E9} before https://example.org/Jos%C3%A9 after \u{65E5}\u{672C}",
            "Caf\u{00E9} before https://example.org/ after \u{65E5}\u{672C}",
        ),
        (
            "xml_escaped_percent_uri",
            "Caf\u{00E9} &amp; https://example.org/Jos&#x25;C3%A9 after \u{65E5}\u{672C}",
            "Caf\u{00E9} &amp; https://example.org/ after \u{65E5}\u{672C}",
        ),
    ];
    for (label, body, expected) in cases {
        let base = xmp_desc_page(body);
        assert!(
            !report(&base, &["Jos\u{00E9}"]).clean,
            "{label}: verify before must fail"
        );
        let (out, _) = redacted(
            &base,
            &[text_target("Jos\u{00E9}")],
            &RedactOptions::default(),
        );
        assert!(
            report(&out, &["Jos\u{00E9}"]).clean,
            "{label}: verify after must pass"
        );
        let source = SliceSource(out.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let audit = weavon_cos::audit_text(&doc).unwrap();
        let (_, packet) = audit
            .packets
            .first()
            .unwrap_or_else(|| panic!("{label}: missing XMP packet"));
        let xml = String::from_utf8_lossy(packet);
        assert!(
            xml.contains(expected),
            "{label}: surrounding XMP text was lost; expected {expected:?} inside {xml:?}"
        );
    }
}

#[test]
fn clean_annotation_with_separate_ligatures_does_not_create_phantom_phrase() {
    let base = annot_utf16_page("\u{FB01}rst ordinary \u{FB02}oor");
    let source = SliceSource(base.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    for ignore_case in [false, true] {
        let target = RedactTarget::Text {
            text: "first floor".to_owned(),
            ignore_case,
        };
        let rest = remaining_text(&doc, std::slice::from_ref(&target)).unwrap();
        assert!(
            !rest.holds_target,
            "ignore_case={ignore_case}: clean annotation falsely matched 'first floor': {:?}",
            rest.texts
        );
        assert!(
            !rest.texts.iter().any(|text| text == "first floor"),
            "ignore_case={ignore_case}: phantom phrase 'first floor' leaked into texts: {:?}",
            rest.texts
        );
    }

    let adjacent = annot_utf16_page("\u{FB01}rst \u{FB02}oor");
    let adj_src = SliceSource(adjacent.as_slice());
    let adj_doc = CosDoc::open(&adj_src, no_repair()).unwrap();
    let target = RedactTarget::Text {
        text: "first floor".to_owned(),
        ignore_case: false,
    };
    assert!(
        remaining_text(&adj_doc, std::slice::from_ref(&target))
            .unwrap()
            .holds_target,
        "adjacent ligature phrase must still match"
    );
    let (out, _) = redacted(
        &adjacent,
        std::slice::from_ref(&target),
        &RedactOptions::default(),
    );
    assert!(report(&out, &["first floor"]).clean);
}

#[test]
fn case_sensitive_sharp_s_does_not_match_ss_while_ignore_case_folds() {
    let sizes = one_page(b"BT /F1 12 Tf 72 700 Td (Ma\\337e) Tj ET");
    let weights = one_page(b"BT /F1 12 Tf 72 700 Td (Masse) Tj ET");
    let upper_sharp = annot_utf16_page("MA\u{1E9E}E");

    for (label, pdf_bytes, term) in [
        ("sizes vs exact Masse", sizes.as_slice(), "Masse"),
        ("sizes vs exact MASSE", sizes.as_slice(), "MASSE"),
        ("weights vs exact Maße", weights.as_slice(), "Ma\u{00DF}e"),
        ("MAẞE vs exact MASSE", upper_sharp.as_slice(), "MASSE"),
    ] {
        let target = RedactTarget::Text {
            text: term.to_owned(),
            ignore_case: false,
        };
        let source = SliceSource(pdf_bytes);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let rest = remaining_text(&doc, std::slice::from_ref(&target)).unwrap();
        assert!(
            !rest.holds_target,
            "{label}: case-sensitive remaining_text must not match: {:?}",
            rest.texts
        );
        let (out, stats) = redacted(
            pdf_bytes,
            std::slice::from_ref(&target),
            &RedactOptions::default(),
        );
        assert_eq!(
            stats.glyphs, 0,
            "{label}: case-sensitive redact must remove 0 glyphs: {stats:?}"
        );
        assert_eq!(
            stats.strings, 0,
            "{label}: case-sensitive redact must touch 0 strings: {stats:?}"
        );
        let out_src = SliceSource(out.as_slice());
        let out_doc = CosDoc::open(&out_src, no_repair()).unwrap();
        let out_rest = remaining_text(&out_doc, &[]).unwrap();
        assert!(
            !out_rest.texts.iter().all(String::is_empty),
            "{label}: original text disappeared"
        );
    }

    for (label, pdf_bytes, term, expected_glyphs) in [
        ("sizes vs fold Masse", sizes.as_slice(), "Masse", 4),
        ("sizes vs fold MASSE", sizes.as_slice(), "MASSE", 4),
        ("weights vs fold Maße", weights.as_slice(), "Ma\u{00DF}e", 5),
        ("MAẞE vs fold MASSE", upper_sharp.as_slice(), "MASSE", 0),
    ] {
        let target = RedactTarget::Text {
            text: term.to_owned(),
            ignore_case: true,
        };
        let source = SliceSource(pdf_bytes);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        assert!(
            remaining_text(&doc, std::slice::from_ref(&target))
                .unwrap()
                .holds_target,
            "{label}: case-insensitive remaining_text must match"
        );
        let (out, stats) = redacted(
            pdf_bytes,
            std::slice::from_ref(&target),
            &RedactOptions::default(),
        );
        assert_eq!(stats.glyphs, expected_glyphs, "{label}: {stats:?}");
        assert!(report(&out, &[term]).clean, "{label}: leaked after fold");
    }
}

#[test]
fn compound_hyphens_and_numeric_ranges_are_not_stripped_at_line_breaks() {
    let compound_break = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (well-) Tj T* (known) Tj ET");
    let compound_inline = one_page(b"BT /F1 12 Tf 20 160 Td (well-known) Tj ET");
    let numeric_range = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (2024-) Tj T* (2025) Tj ET");
    let two_names = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (Smith-) Tj T* (Jones) Tj ET");
    let ten_year_old = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (10-year-) Tj T* (old) Tj ET");
    let five_a_side = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (5-a-) Tj T* (side) Tj ET");
    let multi_ascii = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (state-of-) Tj T* (the-art) Tj ET");
    let multi_u2010 = {
        let mut pdf = Pdf::new();
        let cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange \
            1 beginbfchar\n<2D><2010>\nendbfchar endcmap";
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
            .object(
                3,
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>>>>>>",
            )
            .stream(
                4,
                "",
                b"BT /F1 12 Tf 14 TL 20 160 Td (mother-in-) Tj T* (law) Tj ET",
            )
            .object(
                5,
                "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica \
                 /Encoding /WinAnsiEncoding /ToUnicode 6 0 R>>",
            )
            .stream(6, "", cmap.as_bytes());
        pdf.xref_table("/Root 1 0 R");
        pdf.bytes
    };

    for (label, pdf_bytes, false_term) in [
        (
            "compound line break",
            compound_break.as_slice(),
            "wellknown",
        ),
        ("compound mid-line", compound_inline.as_slice(), "wellknown"),
        ("numeric range", numeric_range.as_slice(), "20242025"),
        ("two names", two_names.as_slice(), "SmithJones"),
        ("10-year-old", ten_year_old.as_slice(), "10-yearold"),
        ("5-a-side", five_a_side.as_slice(), "5-aside"),
        (
            "state-of-the-art",
            multi_ascii.as_slice(),
            "state-ofthe-art",
        ),
        (
            "mother-in-law U+2010",
            multi_u2010.as_slice(),
            "mother-inlaw",
        ),
    ] {
        let source = SliceSource(pdf_bytes);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let exact = RedactTarget::Text {
            text: false_term.to_owned(),
            ignore_case: false,
        };
        let rest = remaining_text(&doc, std::slice::from_ref(&exact)).unwrap();
        assert!(
            !rest.holds_target,
            "{label}: remaining_text falsely matched {false_term:?}: {:?}",
            rest.texts
        );
        let (_, stats) = redacted(
            pdf_bytes,
            std::slice::from_ref(&exact),
            &RedactOptions::default(),
        );
        assert_eq!(
            stats.glyphs, 0,
            "{label}: redact falsely removed glyphs for {false_term:?}: {stats:?}"
        );
        let check = report(pdf_bytes, &[false_term]);
        assert!(
            check.clean,
            "{label}: verify_redaction falsely matched {false_term:?}: {check:?}"
        );
    }

    let exact_compound = RedactTarget::Text {
        text: "well-known".to_owned(),
        ignore_case: false,
    };
    let (out, stats) = redacted(
        &compound_break,
        std::slice::from_ref(&exact_compound),
        &RedactOptions::default(),
    );
    assert_eq!(stats.glyphs, 10, "well-known should remove all 10 glyphs");
    assert!(report(&out, &["well-known"]).clean);
}

#[test]
fn tiling_pattern_area_check_counts_only_tiles_intersecting_requested_rect() {
    let tiled_pdf = |width: i32, matrix: &str| {
        let mut pdf = Pdf::new();
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
            .object(
                3,
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>> /Pattern <</P0 6 0 R>>>>>>",
            )
            .stream(
                4,
                "",
                format!("/Pattern cs /P0 scn 1 1 {width} 190 re f").as_bytes(),
            )
            .object(
                5,
                "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
            )
            .stream(
                6,
                &format!(
                    "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 \
                     /BBox [0 0 14 12] /XStep 15 /YStep 13 {matrix} \
                     /Resources <</Font <</F1 5 0 R>>>>"
                ),
                b"BT /F1 3 Tf 2 4 Td (A) Tj ET",
            );
        pdf.xref_table("/Root 1 0 R");
        pdf.bytes
    };

    let blank_gap = RedactTarget::Region {
        page: 1,
        rect: Rect::new(10.0, 10.0, 11.0, 11.0).unwrap(),
    };
    let on_glyph = RedactTarget::Region {
        page: 1,
        rect: Rect::new(1.0, 3.0, 5.0, 7.0).unwrap(),
    };
    let full_fill = RedactTarget::Region {
        page: 1,
        rect: Rect::new(1.0, 1.0, 280.0, 190.0).unwrap(),
    };

    for width in [210, 280] {
        let base = tiled_pdf(width, "");
        let gap_report = verify_redaction(
            &SliceSource(base.as_slice()),
            std::slice::from_ref(&blank_gap),
            no_repair(),
        )
        .unwrap();
        assert!(
            gap_report.clean,
            "width={width}: blank gap outside painted tile glyphs must pass: {gap_report:?}"
        );

        let glyph_report = verify_redaction(
            &SliceSource(base.as_slice()),
            std::slice::from_ref(&on_glyph),
            no_repair(),
        )
        .unwrap();
        assert!(
            !glyph_report.clean
                && glyph_report
                    .leaks
                    .iter()
                    .any(|leak| leak.place == LeakPlace::Area { page: 1 }),
            "width={width}: tile glyph inside rect must fail as confirmed Area leak: {glyph_report:?}"
        );
    }

    let wide = tiled_pdf(280, "");
    let full_report = verify_redaction(
        &SliceSource(wide.as_slice()),
        std::slice::from_ref(&full_fill),
        no_repair(),
    )
    .unwrap();
    assert!(
        !full_report.clean
            && full_report
                .leaks
                .iter()
                .any(|leak| leak.place == LeakPlace::Area { page: 1 }),
        "wide rect over >256 tiles containing glyphs must report confirmed Area leak: {full_report:?}"
    );

    let singular = tiled_pdf(280, "/Matrix [1 2 2 4 0 0]");
    let singular_report = verify_redaction(
        &SliceSource(singular.as_slice()),
        std::slice::from_ref(&blank_gap),
        no_repair(),
    )
    .unwrap();
    assert!(
        !singular_report.clean
            && singular_report.leaks.is_empty()
            && !singular_report.unchecked.is_empty(),
        "undecidable singular tiling pattern must report unchecked, not a confirmed Area leak: {singular_report:?}"
    );
}

#[test]
fn count_text_matches_aligns_with_pdf_text_redaction() {
    let sizes = one_page(b"BT /F1 12 Tf 72 700 Td (Ma\\337e) Tj ET");
    let range = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (2024-) Tj T* (2025) Tj ET");
    let compound = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (well-) Tj T* (known) Tj ET");
    let shadow = annot_utf16_page("\u{FB01}rst ordinary \u{FB02}oor");
    let xmluri =
        xmp_desc_page("Caf\u{00E9} before https://example.org/Jos%C3%A9 after \u{65E5}\u{672C}");
    let u2010 = {
        let mut pdf = Pdf::new();
        let cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange \
            1 beginbfchar\n<2D><2010>\nendbfchar endcmap";
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1>>")
            .object(
                3,
                "<</Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>>>>>>",
            )
            .stream(
                4,
                "",
                b"BT /F1 12 Tf 14 TL 20 160 Td (mother-in-) Tj T* (law) Tj ET",
            )
            .object(
                5,
                "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica \
                 /Encoding /WinAnsiEncoding /ToUnicode 6 0 R>>",
            )
            .stream(6, "", cmap.as_bytes());
        pdf.xref_table("/Root 1 0 R");
        pdf.bytes
    };
    let multi = one_page(b"BT /F1 12 Tf 14 TL 20 160 Td (well-) Tj T* (known Ma\\337e) Tj ET");

    let count = |pdf: &[u8], terms: &[(&str, bool)]| {
        let source = SliceSource(pdf);
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let targets: Vec<RedactTarget> = terms
            .iter()
            .map(|&(text, ignore_case)| RedactTarget::Text {
                text: text.to_owned(),
                ignore_case,
            })
            .collect();
        count_text_matches(&doc, &targets).unwrap()
    };

    assert_eq!(count(&sizes, &[("Masse", true)]), 1);
    assert_eq!(count(&sizes, &[("Masse", false)]), 0);
    assert_eq!(count(&sizes, &[("Ma\u{00DF}e", false)]), 1);
    assert_eq!(count(&range, &[("2024-2025", false)]), 1);
    assert_eq!(count(&range, &[("20242025", false)]), 0);
    assert_eq!(count(&u2010, &[("mother-in-law", false)]), 1);
    assert_eq!(count(&compound, &[("well-known", false)]), 1);
    assert_eq!(count(&compound, &[("wellknown", false)]), 0);
    assert_eq!(count(&shadow, &[("first floor", false)]), 0);
    assert_eq!(count(&xmluri, &[("Jos\u{00E9}", false)]), 1);
    assert_eq!(count(&multi, &[("well-known", true), ("Masse", true)]), 2);
}
