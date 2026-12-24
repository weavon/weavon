use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, Dict, LeakPlace, Name, ObjRef, RedactOptions, RedactStats, RedactionReport,
};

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
        .stream(4, "/Filter /FlateDecode", &shows(page));
    composite_font(pdf, cmap_dict, cmap);
}

fn composite_font(pdf: &mut Pdf, cmap_dict: &str, cmap: &[u8]) {
    pdf.object(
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

fn metadata_after_redaction(attributes: &str, properties: &str, term: &str) -> String {
    let packet = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"{attributes}>{properties}</rdf:Description>\
         </rdf:RDF></x:xmpmeta>"
    );
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Metadata 40 0 R>>")
        .object(2, NO_PAGES)
        .stream(40, "/Type /Metadata /Subtype /XML", packet.as_bytes())
        .object(41, "<</CreationDate (D:20260501103000Z) /Title (Zebra42)>>");
    pdf.xref_table("/Root 1 0 R /Info 41 0 R");
    let (out, _) = redacted(&pdf.bytes, &[text_target(term)], &RedactOptions::default());
    String::from_utf8(stream_data(&out, &[b"Metadata"])).unwrap()
}

#[test]
fn a_redaction_keeps_the_markup_of_the_xmp_metadata() {
    let title = |text: &str| {
        format!(
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt></dc:title>"
        )
    };
    let creator = |name: &str| {
        format!(
            "<dc:creator><rdf:Seq><rdf:li>{name}</rdf:li><rdf:li>Bo</rdf:li></rdf:Seq></dc:creator>"
        )
    };
    let date = "<xmp:CreateDate>2026-05-01T10:30:00Z</xmp:CreateDate>";
    let format = "<dc:format>application/pdf</dc:format>";
    for (before, term, after) in [
        (title("The Title page"), "title", title("The  page")),
        (title("A default page"), "default", title("A  page")),
        (creator("Ann Lee"), "Ann Lee", creator("")),
        (creator("R&#38;D"), "R&D", creator("")),
        (format!("{date}{format}"), "-05-01", format.to_owned()),
        (format!("{date}{format}"), "T10:30", format.to_owned()),
        (
            format!("{date}{format}"),
            "application/pdf",
            date.to_owned(),
        ),
        (
            format!("{date}<dc:source>b<!-- Ann --></dc:source>"),
            "Ann",
            format!("{date}<dc:source>b</dc:source>"),
        ),
        (
            format!("{date}<xmp:Rating><!-- Ann -->3</xmp:Rating>"),
            "Ann",
            format!("{date}<xmp:Rating>3</xmp:Rating>"),
        ),
        (
            format!("{date}<ex:Ann xmlns:ex=\"http://example.org/\">x</ex:Ann>"),
            "Ann",
            date.to_owned(),
        ),
    ] {
        let found = metadata_after_redaction("", &before, term);
        let (_, found) = found.split_once("pdf/1.3/\">").unwrap_or_default();
        let found = found.split_once("</rdf:Description>").unwrap_or_default().0;
        assert_eq!(found, after, "{before} {term}");
    }

    let keywords = metadata_after_redaction(" pdf:Keywords=\"a Ann b\"", date, "Ann");
    assert!(keywords.contains(" pdf:Keywords=\"a  b\""), "{keywords}");
    let outside = "</rdf:Description><!-- Ann --><rdf:Description rdf:about=\"Ann\">";
    let outside = metadata_after_redaction("", outside, "Ann");
    assert!(
        outside.contains("</rdf:Description><rdf:Description rdf:about=\"\">"),
        "{outside}"
    );
    let namespace = metadata_after_redaction(" xmlns:ex=\"http://ann.example/\"", date, "ann");
    assert_eq!(namespace, "");
}

#[test]
fn a_redaction_removes_a_date_that_holds_the_term() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Lang (en-GB)>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 99 99]>>",
        )
        .object(3, "<</Type /Page /Parent 2 0 R /Annots [4 0 R]>>")
        .object(
            4,
            "<</Type /Annot /Subtype /Text /Rect [1 1 9 9] /M (D:20260501) /Contents (Kept)>>",
        )
        .object(
            5,
            "<</CreationDate (D:20260501103000Z) /ModDate (D:20270101) /Title (Kept 0501)>>",
        );
    pdf.xref_table("/Root 1 0 R /Info 5 0 R");
    let targets = [text_target("0501"), text_target("GB")];
    let (out, _) = redacted(&pdf.bytes, &targets, &RedactOptions::default());
    for gone in [&b"/M "[..], b"/CreationDate", b"/Lang"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(&out));
    }
    for kept in [
        &b"/Contents (Kept)"[..],
        b"/ModDate (D:20270101)",
        b"/Title (Kept )",
    ] {
        assert!(contains(&out, kept), "{}", String::from_utf8_lossy(&out));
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
fn a_name_that_the_file_chooses_loses_the_term_and_keeps_its_object() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(2, PAGE_TREE)
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</AcmeFont 5 0 R>> \
             /XObject <</AcmeLogo 6 0 R>> /Pattern <</Tile 7 0 R>>>>>>",
        )
        .stream(
            4,
            "",
            b"/AcmeTag BMC /AcmeLogo Do EMC BT /AcmeFont 12 Tf 72 700 Td (Shown) Tj ET",
        )
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /ABCDEF+AcmeSans \
             /Encoding <</Type /Encoding /Differences [65 /acme]>>>>",
        )
        .stream(
            6,
            "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
            b"0 0 9 9 re f",
        )
        .stream(
            7,
            "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] \
             /XStep 9 /YStep 9 /Resources <</XObject <</AcmeLogo 6 0 R>>>>",
            b"/AcmeLogo Do",
        );
    pdf.xref_table("/Root 1 0 R");
    let (out, _) = redacted(
        &pdf.bytes,
        &[text_target("Acme")],
        &RedactOptions::default(),
    );
    assert!(contains(&out, b"/acme]"), "the glyph name stays");
    let source = SliceSource(out.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let page = &doc.pages().unwrap()[0];
    let resources = page.dict.get(b"Resources").unwrap().as_dict().unwrap();
    let content = crate::common::contents(&doc, page);
    assert!(!contains(&content, b"Acme"));
    assert!(contains(&content, b"BMC"));

    let first = |dict: &Dict, key: &[u8]| {
        let names = dict.get(key).unwrap().as_dict().unwrap();
        names.iter().next().unwrap().0.clone()
    };
    let named = |name: &Name| [b"/", name.as_bytes(), b" "].concat();
    for key in [&b"Font"[..], b"XObject"] {
        let name = first(resources, key);
        assert!(!contains(name.as_bytes(), b"Acme"));
        assert!(contains(&content, &named(&name)));
    }
    let patterns = resources.get(b"Pattern").unwrap().as_dict().unwrap();
    let tile = doc.resolve(patterns.get(b"Tile").unwrap()).unwrap();
    let tile = tile.as_stream().unwrap();
    let own = tile.dict.get(b"Resources").unwrap().as_dict().unwrap();
    let drawn = doc.decode_stream(tile).unwrap();
    assert!(contains(&drawn, &named(&first(own, b"XObject"))));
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
    let full: Vec<u8> = "SECRET_JPEG_COM"
        .chars()
        .flat_map(|c| (c as u32).to_le_bytes())
        .collect();
    let xmp = jpeg(&[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), &full].concat());
    let mut tail = jpeg(b"kept");
    tail.extend(b"SECRET_JPEG_COM");
    for data in [data, exif, xmp, tail] {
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

#[test]
fn a_stream_that_is_no_character_map_keeps_no_term() {
    for data in [
        "<p>begincmap</p><meta name=\"client\" content=\"HYPERION\">",
        "begincmap: a < b, so HYPERION wins",
        "begincmap card 4111111111111111 HYPERION",
    ] {
        for (dict, stored) in [
            ("/Filter /FlateDecode", zlib(data.as_bytes())),
            ("", data.as_bytes().to_vec()),
        ] {
            let mut pdf = Pdf::new();
            pdf.object(1, "<</Type /Catalog /Pages 2 0 R /Notes 9 0 R>>")
                .object(2, NO_PAGES)
                .stream(9, dict, &stored);
            pdf.xref_table("/Root 1 0 R");
            assert!(finds(&report(&pdf.bytes, &["hyperion"]), 9), "{data}");
            let (out, _) = clean_after_redaction(&pdf.bytes, "hyperion");
            assert!(stream_data(&out, &[b"Notes"]).is_empty(), "{data}");
        }
    }
}

#[test]
fn text_in_a_map_that_is_no_character_code_fails_the_check() {
    let cmap = to_unicode("", "");
    for part in ["<HYPERION>", "4111111111111111"] {
        let term = part.trim_matches(['<', '>']);
        let held = cmap.replace("endcmap", &format!("{part} endcmap"));
        let base = composite_pdf("Public", "/Filter /FlateDecode", &zlib(held.as_bytes()));
        assert!(finds(&report(&base, &[term]), 8), "{part}");
        let (out, _) = clean_after_redaction(&base, term);
        let kept = stream_data(&out, &[b"Map"]);
        assert!(contains(&kept, b"endbfrange"), "{part}");
    }
    let array = "1 beginbfrange\n<0100> <0101> [<00660069> <006C0065>]\nendbfrange\nendcmap";
    let held = cmap.replace("endcmap", array);
    let base = composite_pdf("Public", "/Filter /FlateDecode", &zlib(held.as_bytes()));
    let (out, stats) = clean_after_redaction(&base, "file");
    assert_eq!(stats.streams, 0, "{stats:?}");
    assert_eq!(stream_data(&out, &[b"Map"]), held.as_bytes());
}

#[test]
fn a_second_redaction_gives_each_name_its_own_new_name() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Dests <</Client#20Alpha [3 0 R /Fit] \
         /Client#20Beta [3 0 R /FitB] /~2 [3 0 R /FitH 1]>>>>",
    )
    .object(2, PAGE_TREE)
    .object(3, "<</Type /Page /Parent 2 0 R>>");
    pdf.xref_table("/Root 1 0 R");
    let (once, _) = clean_after_redaction(&pdf.bytes, "Client Alpha");
    let (twice, _) = clean_after_redaction(&once, "Client Beta");
    let source = SliceSource(twice.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let dests = catalog.dict().unwrap().get(b"Dests").unwrap();
    assert_eq!(dests.as_dict().unwrap().len(), 3, "{dests:?}");
}

#[test]
fn only_a_destination_name_gets_a_new_name_under_the_key_of_a_destination() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Dests <</SecretAlpha [3 0 R /Fit]>> \
         /OpenAction <</S /GoTo /D 6 0 R>> /Spaces <</D /DeviceRGB>>>>",
    )
    .object(2, PAGE_TREE)
    .object(3, "<</Type /Page /Parent 2 0 R>>")
    .object(6, "/SecretAlpha");
    pdf.xref_table("/Root 1 0 R");
    for term in ["Device RGB", "Secret Alpha"] {
        let (out, _) = clean_after_redaction(&pdf.bytes, term);
        assert!(contains(&out, b"/D /DeviceRGB"), "{term}");
        assert!(contains(&out, b"/SecretAlpha ["), "{term}");
    }
}

#[test]
fn text_in_a_soft_mask_or_a_tiling_pattern_fails_the_check_and_leaves_with_the_redaction() {
    let term = "HYPERION_VAULT_9941";
    let cmap = to_unicode("", "");
    for (resources, use_it, dict) in [
        (
            "/ExtGState <</G1 <</SMask <</S /Luminosity /G 10 0 R>>>>>>",
            "/G1 gs",
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
        ),
        (
            "/Pattern <</P1 10 0 R>>",
            "/Pattern cs /P1 scn",
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 99 99] /XStep 99 /YStep 99",
        ),
    ] {
        let mut pdf = Pdf::new();
        composite_font(&mut pdf, "", cmap.as_bytes());
        let font = "/Font <</F1 5 0 R>>";
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, PAGE_TREE)
            .object(3, &PAGE.replace(font, &format!("{font} {resources}")))
            .stream(4, "", format!("{use_it} 0 0 9 9 re f").as_bytes())
            .stream(
                10,
                &format!("{dict} /Filter /FlateDecode /Resources <<{font}>>"),
                &shows(&format!("Kept {term}")),
            );
        pdf.xref_table("/Root 1 0 R");
        let found = report(&pdf.bytes, &[term]);
        assert!(finds(&found, 10), "{use_it}: {found:?}");
        let (out, stats) = clean_after_redaction(&pdf.bytes, term);
        assert_eq!(stats.glyphs, term.len() as u64, "{use_it}");
        assert!(!report(&out, &["Kept"]).clean, "{use_it}");
    }
}

#[test]
fn a_term_with_an_accent_hides_in_no_single_byte_text() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /Notes 9 0 R /Cell 10 0 R>>",
    )
    .object(2, NO_PAGES)
    .stream(9, "/Filter /FlateDecode", &zlib(b"Notes on M\xFCller"))
    .stream(
        10,
        "/PatternType 1 /Filter /FlateDecode /Resources <</Font <</M#FCller 5 0 R>>>>",
        &zlib(b"BT /M#FCller 12 Tf (Shown) Tj ET"),
    )
    .object(5, "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>");
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["m\u{FC}ller"]);
    assert!(finds(&found, 9) && finds(&found, 10), "{found:?}");
    let (out, _) = clean_after_redaction(&pdf.bytes, "M\u{FC}ller");
    assert!(stream_data(&out, &[b"Notes"]).is_empty());
    let content = String::from_utf8(stream_data(&out, &[b"Cell"])).unwrap();
    let name = content
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    assert!(
        name.starts_with('/') && content.contains("(Shown) Tj"),
        "{content}"
    );
    assert!(contains(&out, format!("{name} ").as_bytes()), "{content}");
}

#[test]
fn an_attached_pdf_file_with_no_compression_is_no_content_of_the_document() {
    let inner = one_page(b"BT /F1 12 Tf 72 700 Td (Attached) Tj ET");
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R /File 9 0 R>>")
        .object(2, NO_PAGES)
        .stream(9, "/Type /EmbeddedFile", &inner);
    pdf.xref_table("/Root 1 0 R");
    assert!(report(&pdf.bytes, &["absent"]).clean);
    assert!(finds(&report(&pdf.bytes, &["attached"]), 9));
}

#[test]
fn an_earlier_page_that_does_not_parse_is_unchecked() {
    let cmap = to_unicode("", "");
    let hidden = format!("BT /F1 12 Tf <{}> Tj ET ]", codes("HYPERION"));
    let mut pdf = Pdf::new();
    composite(&mut pdf, "Public", "", cmap.as_bytes());
    pdf.stream(4, "/Filter /FlateDecode", &zlib(hidden.as_bytes()));
    composite(&mut pdf, "Public", "", cmap.as_bytes());
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["HYPERION"]);
    assert_eq!(found.unchecked, [ObjRef::new(4, 0)], "{found:?}");

    let mut pdf = Pdf::new();
    composite(&mut pdf, "HYPERION", "", cmap.as_bytes());
    let tree = PAGE_TREE.replace("[3 0 R]", "[3 0 R 99 0 R]");
    pdf.object(2, &tree);
    pdf.xref_table("/Root 1 0 R");
    pdf.stream(8, "", cmap.replace("<0020>", "<0420>").as_bytes())
        .object(2, PAGE_TREE);
    pdf.xref_table("/Root 1 0 R");
    let found = report(&pdf.bytes, &["HYPERION"]);
    assert_eq!(found.unchecked, [ObjRef::new(1, 0)], "{found:?}");
}

#[test]
fn a_resource_name_that_is_also_an_annotation_key_hides_no_earlier_text() {
    let cmap = to_unicode("", "");
    let mut pdf = Pdf::new();
    composite(&mut pdf, "HYPERION", "", cmap.as_bytes());
    let fonts = "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font 9 0 R>>>>";
    pdf.object(3, fonts)
        .object(9, "<</Rect 7 0 R /A 5 0 R>>")
        .stream(
            4,
            "/Filter /FlateDecode",
            &zlib(format!("BT /A 12 Tf 72 700 Td <{}> Tj ET", codes("HYPERION")).as_bytes()),
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.stream(8, "", cmap.replace("<0020>", "<0420>").as_bytes());
    pdf.xref_table("/Root 1 0 R");
    assert!(finds(&report(&pdf.bytes, &["HYPERION"]), 4));
}

#[test]
fn a_string_of_the_trailer_fails_the_check() {
    let mut pdf = Pdf::with_catalog();
    pdf.xref_table("/Root 1 0 R /Note (S\\145cret Alpha)");
    assert!(!report(&pdf.bytes, &["Secret Alpha"]).clean);
}
