use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, LeakPlace, ObjRef, RedactOptions, RedactStats, RedactionReport};

use crate::common::{Pdf, contains, no_repair, zlib};
use crate::poppler::pdftotext;
use crate::redact::{one_page, places, redacted, report, text_target};

const PAGE_TREE: &str = "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>";
const PAGE: &str =
    "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>";
const NO_PAGES: &str = "<</Type /Pages /Kids [] /Count 0>>";

fn clean_after_redaction(base: &[u8], term: &str) -> (Vec<u8>, RedactStats) {
    let (out, stats) = redacted(base, &[text_target(term)], &RedactOptions::default());
    let after = report(&out, &[term]);
    assert!(after.clean, "{term}: {after:?}");
    (out, stats)
}

fn finds(found: &RedactionReport, num: u32) -> bool {
    let r = ObjRef::new(num, 0);
    places(found).contains(&LeakPlace::Stream(r))
}

fn stream_data(bytes: &[u8], path: &[&[u8]]) -> Vec<u8> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let mut at = doc.get_object(doc.root().unwrap()).unwrap();
    for key in path {
        at = doc.resolve(at.dict().unwrap().get(key).unwrap()).unwrap();
    }
    doc.decode_stream(at.as_stream().unwrap()).unwrap()
}

/// The glyph codes of the composite font are not the codes of the text, so
/// only the `/ToUnicode` map shows what the page says.
fn codes(text: &str) -> String {
    text.chars()
        .map(|c| match c as u32 {
            code @ 0x20..=0x7E => format!("{:04X}", code - 0x1F),
            code => format!("{:04X}", code ^ 0x0F0F),
        })
        .collect()
}

fn shows(text: &str) -> Vec<u8> {
    zlib(format!("BT /F1 12 Tf 72 700 Td <{}> Tj ET", codes(text)).as_bytes())
}

fn to_unicode(text: &str, comment: &str) -> String {
    let wide: String = text
        .chars()
        .filter(|c| !c.is_ascii())
        .map(|c| format!("<{:04X}> <{:04X}>\n", c as u32 ^ 0x0F0F, c as u32))
        .collect();
    let count = wide.lines().count();
    let chars = match count {
        0 => String::new(),
        _ => format!("{count} beginbfchar\n{wide}endbfchar\n"),
    };
    format!(
        "{comment}/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo <</Registry (Adobe) /Ordering (UCS) /Supplement 0>> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
         1 beginbfrange\n<0001> <005F> <0020>\nendbfrange\n{chars}\
         endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
    )
}

fn composite(pdf: &mut Pdf, page: &str, cmap_dict: &str, cmap: &[u8]) {
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Map 8 0 R>>")
        .object(2, PAGE_TREE)
        .object(3, PAGE)
        .stream(4, "/Filter /FlateDecode", &shows(page))
        .object(
            5,
            "<</Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Sub /Encoding /Identity-H \
             /DescendantFonts [6 0 R] /ToUnicode 8 0 R>>",
        )
        .object(
            6,
            "<</Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Sub /DW 600 \
             /CIDSystemInfo <</Registry (Adobe) /Ordering (Identity) /Supplement 0>> \
             /FontDescriptor 7 0 R>>",
        )
        .object(
            7,
            "<</Type /FontDescriptor /FontName /ABCDEF+Sub /Flags 4 /FontBBox [0 0 1000 1000] \
             /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80>>",
        )
        .stream(8, cmap_dict, cmap);
}

fn composite_pdf(page: &str, cmap_dict: &str, cmap: &[u8]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    composite(&mut pdf, page, cmap_dict, cmap);
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn a_term_that_is_a_word_of_the_cmap_syntax_keeps_the_text_of_the_font() {
    let cmap = to_unicode("", "");
    let compressed = zlib(cmap.as_bytes());
    for term in ["range", "char", "space", "begin", "CMapName"] {
        for (dict, data) in [
            ("/Filter /FlateDecode", compressed.as_slice()),
            ("", cmap.as_bytes()),
        ] {
            let base = composite_pdf("The map shows revenue", dict, data);
            let (out, stats) = clean_after_redaction(&base, term);
            assert_eq!(stats.streams, 0, "{term}: {stats:?}");
            assert_eq!(
                stream_data(&out, &[b"Map"]),
                cmap.as_bytes(),
                "{term} {dict}"
            );
            if let Some(text) = pdftotext(&out) {
                assert!(text.contains("The map shows revenue"), "{term}: {text:?}");
            }
        }
    }
}

#[test]
fn a_comment_a_string_or_a_mapping_of_a_cmap_hides_no_term() {
    let named = to_unicode("", "").replace("(UCS)", "(Zebra42)");
    let long = "<005A006500620072006100340032>";
    let mapped = to_unicode("", "").replace(
        "1 beginbfrange",
        &format!("1 beginbfchar\n<0100> {long}\nendbfchar\n1 beginbfrange"),
    );
    for cmap in [to_unicode("", "% made for Zebra42\n"), named, mapped] {
        let base = composite_pdf(
            "The map shows revenue",
            "/Filter /FlateDecode",
            &zlib(cmap.as_bytes()),
        );
        let found = report(&base, &["zebra42"]);
        assert!(finds(&found, 8), "{found:?}\n{cmap}");
        let (out, stats) = clean_after_redaction(&base, "zebra42");
        assert_eq!(stats.streams, 1, "{stats:?}");
        let kept = String::from_utf8(stream_data(&out, &[b"Map"])).unwrap();
        assert!(
            !kept.contains("Zebra42") && !kept.contains(long) && kept.contains("endbfrange"),
            "{kept}"
        );
        if let Some(text) = pdftotext(&out) {
            assert!(text.contains("The map shows revenue"), "{text:?}");
        }
    }
}

#[test]
fn text_of_a_composite_font_in_an_earlier_revision_fails_the_check() {
    for term in ["HYPERION_VAULT_9941", "機密番号九八七六"] {
        let cmap = to_unicode(term, "");
        let page = format!("Codename {term} here");
        let mut pdf = Pdf::new();
        composite(
            &mut pdf,
            &page,
            "/Filter /FlateDecode",
            &zlib(cmap.as_bytes()),
        );
        pdf.xref_table("/Root 1 0 R");
        let first = report(&pdf.bytes, &[term]);
        assert_eq!(places(&first), [LeakPlace::PageText { page: 1 }], "{term}");

        pdf.stream(4, "", b"");
        pdf.xref_table("/Root 1 0 R");
        pdf.object(2, &PAGE_TREE.replace("612", "600"));
        pdf.xref_table("/Root 1 0 R");
        let found = report(&pdf.bytes, &[term]);
        assert!(finds(&found, 4), "{term}: {found:?}");
        assert!(found.unchecked.is_empty(), "{term}: {found:?}");
        let other = report(&pdf.bytes, &["Absent term"]);
        assert!(other.clean, "{other:?}");
        clean_after_redaction(&pdf.bytes, term);
    }
}

#[test]
fn earlier_text_that_only_a_changed_font_resource_or_object_stream_shows_fails_the_check() {
    let term = "HYPERION_VAULT_9941";
    let cmap = to_unicode("", "");
    let mut pdf = Pdf::new();
    composite(&mut pdf, term, "", cmap.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    pdf.stream(8, "", cmap.replace("<0020>", "<0420>").as_bytes());
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &[term]);
    assert!(finds(&found, 4), "{found:?}");

    let mut pdf = Pdf::new();
    composite(&mut pdf, term, "", cmap.as_bytes());
    pdf.object_stream(20, &[(3, PAGE)]);
    pdf.xref_stream(21, "/Root 1 0 R", false);
    pdf.stream(22, "", b"").object_stream(
        20,
        &[(3, &PAGE.replace("/Contents 4 0 R", "/Contents 22 0 R"))],
    );
    pdf.xref_stream(21, "/Root 1 0 R", false);
    let found = report(&pdf.bytes, &[term]);
    assert!(finds(&found, 4), "{found:?}");
}

#[test]
fn text_of_a_page_that_an_update_removes_from_the_page_tree_fails_the_check() {
    let cmap = to_unicode("", "");
    let mut pdf = Pdf::new();
    composite(&mut pdf, "HYPERION_VAULT_9941", "", cmap.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    pdf.object(2, NO_PAGES);
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["HYPERION_VAULT_9941"]);
    assert_eq!(places(&found), [LeakPlace::Stream(ObjRef::new(4, 0))]);
    assert!(report(&pdf.bytes, &["Absent term"]).clean);
}

#[test]
fn replaced_page_text_that_no_revision_of_the_chain_shows_is_unchecked() {
    let cmap = to_unicode("", "");
    let mut pdf = Pdf::new();
    composite(&mut pdf, "HYPERION_VAULT_9941", "", cmap.as_bytes());
    composite(&mut pdf, "Public", "", cmap.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["HYPERION_VAULT_9941"]);
    assert!(!found.clean, "{found:?}");
    assert_eq!(found.unchecked, [ObjRef::new(4, 0)], "{found:?}");
    clean_after_redaction(&pdf.bytes, "HYPERION_VAULT_9941");
}

#[test]
fn the_check_and_the_redaction_read_xmp_in_each_unicode_encoding() {
    let term = "秘密案件SECRET_XMP";
    let packet = |bom: &str| {
        format!(
            "{bom}<x:xmpmeta xmlns:x='adobe:ns:meta/'><dc:title>Kept</dc:title>\
             <dc:description>秘密案件SECRET_XMP</dc:description></x:xmpmeta>"
        )
    };
    type Encode = fn(&str) -> Vec<u8>;
    let encodings: [(&str, Encode); 5] = [
        ("UTF-8", |text| text.as_bytes().to_vec()),
        ("UTF-16BE", |text| {
            text.encode_utf16().flat_map(u16::to_be_bytes).collect()
        }),
        ("UTF-16LE", |text| {
            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
        }),
        ("UTF-32BE", |text| {
            text.chars()
                .flat_map(|c| (c as u32).to_be_bytes())
                .collect()
        }),
        ("UTF-32LE", |text| {
            text.chars()
                .flat_map(|c| (c as u32).to_le_bytes())
                .collect()
        }),
    ];
    for (name, encode) in encodings {
        for bom in ["\u{FEFF}", ""] {
            for flate in [false, true] {
                let data = encode(&packet(bom));
                let (dict, stored) = match flate {
                    true => ("/Type /Metadata /Filter /FlateDecode", zlib(&data)),
                    false => ("/Type /Metadata", data),
                };
                let mut pdf = Pdf::new();
                pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Metadata 40 0 R>>")
                    .object(2, NO_PAGES)
                    .stream(40, dict, &stored);
                pdf.xref_table("/Root 1 0 R");
                for term in [term, "secret_xmp", "秘密案件"] {
                    let found = report(&pdf.bytes, &[term]);
                    assert!(finds(&found, 40), "{name} {term}: {found:?}");
                }
                let (out, stats) = clean_after_redaction(&pdf.bytes, term);
                assert_eq!(stats.streams, 1, "{name}: {stats:?}");
                assert_eq!(
                    stream_data(&out, &[b"Metadata"]),
                    encode(&packet(bom).replace(term, "")),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn a_little_endian_string_or_stream_hides_no_term() {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let hex = |text: &str| -> String { wide(text).iter().map(|b| format!("{b:02X}")).collect() };
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Notes 9 0 R /Odd 10 0 R>>",
    )
    .object(2, NO_PAGES)
    .stream(9, "/Filter /FlateDecode", &zlib(&wide("Notes on Zebra42")))
    .stream(
        10,
        "/Filter /FlateDecode",
        &zlib(&[b"x".as_slice(), &wide("Zebra42")].concat()),
    )
    .object(11, &format!("<</Title <FFFE{}>>>", hex("About Zebra42")));
    pdf.xref_table("/Root 1 0 R /Info 11 0 R");
    let found = report(&pdf.bytes, &["zebra42"]);
    assert!(finds(&found, 9) && finds(&found, 10), "{found:?}");
    assert!(
        places(&found).contains(&LeakPlace::Object(ObjRef::new(11, 0))),
        "{found:?}"
    );
    let (out, _) = clean_after_redaction(&pdf.bytes, "zebra42");
    assert!(
        contains(&out, b"(About )"),
        "{}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn a_name_with_an_escape_hides_no_term() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Dests <</SECRET#20ALPHA [3 0 R /Fit] /Kept [3 0 R /Fit]>> \
         /OpenAction <</S /GoTo /D /SECRET#20ALPHA>>>>",
    )
    .object(2, PAGE_TREE)
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>> \
         /ExtGState <</Secret#20Alpha 6 0 R>>>>>>",
    )
    .stream(
        4,
        "/Filter /FlateDecode",
        &zlib(b"/Secret#20Alpha gs BT /F1 12 Tf 72 700 Td (Shown) Tj ET"),
    )
    .object(5, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>")
    .object(6, "<</Type /ExtGState /CA 1>>");
    pdf.xref_table("/Root 1 0 R");
    for term in ["SECRET ALPHA", "secretalpha"] {
        let found = report(&pdf.bytes, &[term]);
        for num in [1, 3] {
            let place = LeakPlace::Object(ObjRef::new(num, 0));
            assert!(places(&found).contains(&place), "{term}: {found:?}");
        }
        assert!(finds(&found, 4), "{term}: {found:?}");

        let (out, _) = clean_after_redaction(&pdf.bytes, term);
        assert!(!contains(&out, b"ALPHA") && contains(&out, b"/Kept"));
        let source = SliceSource(out.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let catalog = doc.get_object(doc.root().unwrap()).unwrap();
        let catalog = catalog.dict().unwrap();
        let action = catalog.get(b"OpenAction").unwrap().as_dict().unwrap();
        let dests = catalog.get(b"Dests").unwrap().as_dict().unwrap();
        let dest = action.get_name(b"D").unwrap();
        assert!(dests.get(dest.as_bytes()).is_some(), "{catalog:?}");

        let page = &doc.pages().unwrap()[0];
        let resources = page.dict.get(b"Resources").unwrap().as_dict().unwrap();
        let states = resources.get(b"ExtGState").unwrap().as_dict().unwrap();
        let (state, _) = states.iter().next().unwrap();
        let mut operation = b"/".to_vec();
        operation.extend_from_slice(state.as_bytes());
        operation.extend_from_slice(b" gs");
        let content = crate::common::contents(&doc, page);
        assert!(
            contains(&content, &operation),
            "{}",
            String::from_utf8_lossy(&content)
        );
    }
}

#[test]
fn a_destination_name_with_no_escape_leaves_and_the_syntax_names_stay() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Dests 7 0 R /OpenAction <</S /GoTo /D /Secret>>>>",
    )
    .object(2, PAGE_TREE)
    .object(3, "<</Type /Page /Parent 2 0 R /Annots [8 0 R]>>")
    .object(7, "<</Secret [3 0 R /Fit] /S#65cret2 [3 0 R /Fit]>>")
    .object(
        8,
        "<</Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest /Secret2>>",
    );
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["secret2"]);
    let place = LeakPlace::Object(ObjRef::new(7, 0));
    assert!(places(&found).contains(&place), "{found:?}");
    let (out, _) = clean_after_redaction(&pdf.bytes, "secret");
    let source = SliceSource(out.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let catalog = catalog.dict().unwrap();
    let dests = doc.resolve(catalog.get(b"Dests").unwrap()).unwrap();
    let dests = dests.dict().unwrap();
    assert_eq!(dests.len(), 2);
    let action = catalog.get(b"OpenAction").unwrap().as_dict().unwrap();
    let dest = action.get_name(b"D").unwrap();
    assert!(dests.get(dest.as_bytes()).is_some(), "{dests:?}");

    let found = report(&pdf.bytes, &["Media Box"]);
    assert!(found.clean, "{found:?}");
    let (out, _) = clean_after_redaction(&pdf.bytes, "Media Box");
    assert!(contains(&out, b"/MediaBox"));
}

fn jpeg(comment: &[u8]) -> Vec<u8> {
    let mut data = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec();
    data.extend(b"\xFF\xFE");
    data.extend((comment.len() as u16 + 2).to_be_bytes());
    data.extend(comment);
    data.extend(b"\xFF\xC0\x00\x0B\x08\0\x01\0\x01\x01\x01\x11\0");
    data.extend(b"\xFF\xDA\x00\x08\x01\x01\0\0\x3F\0\x12\xFF\x00\x34\xFF\xD0\x56\xFF\xD9");
    data
}

fn image_pdf(filter: &str, data: &[u8]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Image 9 0 R>>")
        .object(2, NO_PAGES)
        .stream(
            9,
            &format!(
                "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
                 /BitsPerComponent 8 {filter}"
            ),
            data,
        )
        .object(10, "/FlateDecode");
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

#[test]
fn a_comment_of_a_compressed_jpeg_image_fails_the_check_and_leaves_with_the_redaction() {
    let data = jpeg(b"SECRET_JPEG_COM");
    let mut wide = b"Exif\0\0".to_vec();
    wide.extend("SECRET_JPEG_COM".encode_utf16().flat_map(u16::to_le_bytes));
    let exif = jpeg(&wide);
    let mut tail = jpeg(b"kept");
    tail.extend(b"SECRET_JPEG_COM");
    for data in [data, exif, tail] {
        for (filter, stored) in [
            ("/Filter [/FlateDecode /DCTDecode]", zlib(&data)),
            (
                "/Filter [10 0 R /DCTDecode] /DecodeParms [null <</ColorTransform 0>>]",
                zlib(&data),
            ),
            ("/Filter /DCTDecode", data.clone()),
        ] {
            let base = image_pdf(filter, &stored);
            let found = report(&base, &["secret_jpeg_com"]);
            assert!(finds(&found, 9), "{filter}: {found:?}");
            let (out, stats) = clean_after_redaction(&base, "secret_jpeg_com");
            assert_eq!((stats.streams, stats.unchecked), (1, 0), "{filter}");
            assert!(
                contains(&out, b"\xFF\xC0\x00\x0B\x08") && contains(&out, b"\x56\xFF\xD9"),
                "{filter}"
            );
            assert!(!contains(&out, b"FlateDecode"), "{filter}");
            assert_eq!(
                contains(&out, b"ColorTransform"),
                filter.contains("ColorTransform")
            );
        }
        let base = image_pdf("/Filter [/FlateDecode /DCTDecode]", &zlib(&data));
        for term in ["absent", "JFIF"] {
            let (_, stats) = redacted(&base, &[text_target(term)], &RedactOptions::default());
            assert_eq!((stats.streams, stats.unchecked), (0, 0), "{term}");
        }
        assert!(report(&base, &["absent"]).clean);
    }
}

#[test]
fn a_comment_of_a_compressed_inline_jpeg_image_fails_the_check() {
    let hex: String = jpeg(b"SECRET_JPEG_COM")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    for (data, clean) in [(format!("{hex}>"), true), ("zz>".to_owned(), false)] {
        let content = format!("q BI /W 1 /H 1 /CS /G /BPC 8 /F [/AHx /DCT] ID {data}\nEI Q");
        let base = one_page(content.as_bytes());
        assert_eq!(report(&base, &["absent"]).clean, clean, "{data}");
        let found = report(&base, &["secret_jpeg_com"]);
        assert!(!found.clean && finds(&found, 4) == clean, "{found:?}");
    }
}

#[test]
fn an_image_that_the_redaction_cannot_change_is_not_clean() {
    let text = b"\x00\x00\x00\x0CjP  SECRET_IMAGE";
    for codec in ["JPXDecode", "JBIG2Decode", "CCITTFaxDecode", "DCTDecode"] {
        let base = image_pdf(&format!("/Filter [/FlateDecode /{codec}]"), &zlib(text));
        let (out, stats) = redacted(
            &base,
            &[text_target("SECRET_IMAGE")],
            &RedactOptions::default(),
        );
        assert_eq!(stats.unchecked, 1, "{codec}: {stats:?}");
        assert!(finds(&report(&base, &["SECRET_IMAGE"]), 9), "{codec}");
        assert!(!report(&out, &["SECRET_IMAGE"]).clean, "{codec}");
        assert!(report(&base, &["absent"]).clean, "{codec}");

        let base = image_pdf(&format!("/Filter [/FlateDecode /{codec}]"), b"not zlib");
        let found = report(&base, &["absent"]);
        assert_eq!(found.unchecked, [ObjRef::new(9, 0)], "{codec}: {found:?}");
    }
}
