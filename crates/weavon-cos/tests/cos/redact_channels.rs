use std::time::{Duration, Instant};

use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosLimits, RedactOptions, RemainingText, redact_pdf, remaining_text, verify_redaction,
};

use crate::common::{Pdf, contains, no_repair, zlib};
use crate::redact::{redacted, report, text_target};

const TERM: &str = "PAT_SECRET_101";
const PAGE_TREE: &str = "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>";

/// A page with the content of object 4 and the font F1. The last object
/// that this function writes is 5.
fn page(catalog: &str, content: &[u8], resources: &str) -> Pdf {
    let mut pdf = Pdf::new();
    pdf.object(1, &format!("<</Type /Catalog /Pages 2 0 R {catalog}>>"))
        .object(2, PAGE_TREE)
        .object(
            3,
            &format!(
                "<</Type /Page /Parent 2 0 R /Contents 4 0 R \
                 /Resources <</Font <</F1 5 0 R>> {resources}>>>>"
            ),
        )
        .stream(4, "/Filter /FlateDecode", &zlib(content))
        .object(
            5,
            "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>",
        );
    pdf
}

fn finish(mut pdf: Pdf) -> Vec<u8> {
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn with_stream(catalog: &str, dict: &str, data: &[u8]) -> Vec<u8> {
    let mut pdf = page(catalog, b"0 0 m", "");
    pdf.stream(9, &format!("{dict} /Filter /FlateDecode"), &zlib(data));
    finish(pdf)
}

fn remaining(bytes: &[u8], terms: &[&str]) -> RemainingText {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let targets: Vec<_> = terms.iter().map(|term| text_target(term)).collect();
    remaining_text(&doc, &targets).unwrap()
}

/// A JPEG file with one application segment and one comment.
fn jpeg(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut data = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xFF".to_vec();
    data.push(marker);
    data.extend((body.len() as u16 + 2).to_be_bytes());
    data.extend(body);
    data.extend(b"\xFF\xC0\x00\x0B\x08\0\x01\0\x01\x01\x01\x11\0");
    data.extend(b"\xFF\xDA\x00\x08\x01\x01\0\0\x3F\0\x12\xFF\x00\x34\xFF\xD0\x56\xFF\xD9");
    data
}

const IMAGE: &str = "/Type /XObject /Subtype /Image /Width 1 /Height 1 \
    /ColorSpace /DeviceGray /BitsPerComponent 8";

fn with_image(data: &[u8]) -> Vec<u8> {
    let mut pdf = page("", b"/Im0 Do", "/XObject <</Im0 9 0 R>>");
    pdf.stream(9, &format!("{IMAGE} /Filter /DCTDecode"), data);
    finish(pdf)
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn channels() -> Vec<(&'static str, Vec<u8>)> {
    let script = format!("app.alert('{TERM}');");
    let form = format!("<xdp:xdp xmlns:xdp=\"x\"><name>{TERM}</name></xdp:xdp>");
    let entity = "<data><name>PAT&#95;SECRET_<!-- - -->101</name></data>";
    let packet = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><v>{TERM}</v></x:xmpmeta>");
    let comment = format!("q % {TERM}\n0 0 9 9 re f Q");
    let exif = [b"Exif\0\0II*\0", TERM.as_bytes(), b"\0"].concat();
    let wide_exif = [b"Exif\0\0II*\0".to_vec(), wide(TERM)].concat();

    let mut parts = page(
        "/AcroForm <</Fields [] /XFA [(template) 9 0 R (datasets) 10 0 R]>>",
        b"0 0 m",
        "",
    );
    parts
        .stream(9, "", b"<template/>")
        .stream(10, "/Filter /FlateDecode", &zlib(form.as_bytes()));
    let mut attached = page(
        "/Names <</EmbeddedFiles <</Names [(a) 8 0 R]>>>>",
        b"0 0 m",
        "",
    );
    attached
        .object(8, "<</Type /Filespec /F (a.txt) /EF <</F 9 0 R>>>>")
        .stream(9, "/Filter /FlateDecode", &zlib(script.as_bytes()));
    let mut of_form = page("", b"/Fm0 Do", "/XObject <</Fm0 9 0 R>>");
    of_form.stream(
        9,
        "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Filter /FlateDecode",
        &zlib(comment.as_bytes()),
    );
    let mut of_glyph = page(
        "",
        b"BT /F2 9 Tf (a) Tj ET",
        "/ExtGState <</GS0 <</Font [8 0 R 9]>>>>",
    );
    of_glyph
        .object(
            8,
            "<</Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] \
             /FirstChar 97 /LastChar 97 /Widths [9] /Encoding <</Differences [97 /a]>> \
             /CharProcs <</a 9 0 R>>>>",
        )
        .stream(
            9,
            "/Filter /FlateDecode",
            &zlib(format!("9 0 0 0 9 9 d1 % {TERM}\n0 0 9 9 re f").as_bytes()),
        );
    let mut of_pattern = page("", b"0 0 m", "/Pattern <</P0 9 0 R>>");
    of_pattern.stream(
        9,
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
         /Resources <<>> /Filter /FlateDecode",
        &zlib(comment.as_bytes()),
    );
    let inline = [
        &b"BI /W 1 /H 1 /CS /G /BPC 8 /F /DCT ID "[..],
        &jpeg(0xFE, TERM.as_bytes()),
        b"\nEI",
    ]
    .concat();
    vec![
        (
            "a name value",
            finish(page(&format!("/PieceInfo <</Key /{TERM}>>"), b"", "")),
        ),
        (
            "a name key",
            finish(page(&format!("/PieceInfo <</{TERM} 1>>"), b"", "")),
        ),
        (
            "a name of the content",
            finish(page("", format!("/{TERM} MP").as_bytes(), "")),
        ),
        (
            "an XFA stream",
            with_stream(
                "/AcroForm <</Fields [] /XFA 9 0 R>>",
                "",
                form.as_bytes(),
            ),
        ),
        ("an XFA array", finish(parts)),
        (
            "an XFA value with references",
            with_stream(
                "/AcroForm <</Fields [] /XFA 9 0 R>>",
                "",
                entity.as_bytes(),
            ),
        ),
        ("an attached file", finish(attached)),
        (
            "an attached file in UTF-16",
            with_stream(
                "/AF [<</Type /Filespec /F (a) /EF <</F 9 0 R>>>>]",
                "/Type /EmbeddedFile",
                &wide(&script),
            ),
        ),
        (
            "an attached binary file",
            with_stream(
                "/AF [<</Type /Filespec /F (a) /EF <</F 9 0 R>>>>]",
                "/Type /EmbeddedFile",
                &[b"\x00\x01\xFE", TERM.as_bytes(), b"\xFF\x00"].concat(),
            ),
        ),
        (
            "a script",
            with_stream(
                "/OpenAction <</S /JavaScript /JS 9 0 R>>",
                "",
                script.as_bytes(),
            ),
        ),
        (
            "metadata with no type",
            with_stream("/Metadata 9 0 R", "", packet.as_bytes()),
        ),
        (
            "metadata under another key",
            with_stream(
                "/Other 9 0 R",
                "",
                format!("<?xpacket begin=\"\"?>{packet}").as_bytes(),
            ),
        ),
        (
            "a comment of a page",
            finish(page("", comment.as_bytes(), "")),
        ),
        ("a comment of a form", finish(of_form)),
        ("a comment of a glyph", finish(of_glyph)),
        ("a comment of a pattern", finish(of_pattern)),
        ("a JPEG comment", with_image(&jpeg(0xFE, TERM.as_bytes()))),
        ("a JPEG Exif text", with_image(&jpeg(0xE1, &exif))),
        ("a wide JPEG Exif text", with_image(&jpeg(0xE1, &wide_exif))),
        ("an inline JPEG comment", finish(page("", &inline, ""))),
    ]
}

#[test]
fn the_remaining_text_holds_the_text_of_each_hidden_place() {
    for (place, bytes) in channels() {
        let found = remaining(&bytes, &[]);
        assert!(
            found.texts.iter().any(|text| text.contains(TERM)),
            "{place}: {:?}",
            found.texts
        );
        assert!(remaining(&bytes, &[TERM]).holds_target, "{place}");
        assert!(!report(&bytes, &[TERM]).clean, "{place}");
    }
}

#[test]
fn a_redaction_leaves_no_term_in_a_hidden_place() {
    for (place, bytes) in channels() {
        let targets = [text_target(TERM)];
        let (out, _) = redacted(&bytes, &targets, &RedactOptions::default());
        let found = report(&out, &[TERM, "SECRET_"]);
        assert!(found.clean, "{place}: {found:?}");
        let after = remaining(&out, &[TERM]);
        assert!(!after.holds_target, "{place}");
        assert!(
            !after.texts.iter().any(|text| text.contains("SECRET")),
            "{place}: {:?}",
            after.texts
        );
    }
}

#[test]
fn the_numbers_of_a_drawing_and_the_words_of_the_syntax_are_no_text() {
    let mut pdf = page("", b"555 010 9999 0 m /F1 9 Tf", "/Pattern <</P0 9 0 R>>");
    pdf.stream(
        9,
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
         /Resources <<>>",
        b"555 010 9999 0 m",
    );
    let found = remaining(&finish(pdf), &[]);
    let shown: Vec<&String> = found.texts.iter().filter(|text| !text.is_empty()).collect();
    assert_eq!(shown, Vec::<&String>::new());
}

fn packet(body: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\">{body}</rdf:Description></rdf:RDF>\
         </x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}

fn metadata_after(body: &str, term: &str) -> String {
    let base = with_stream(
        "/Metadata 9 0 R",
        "/Type /Metadata /Subtype /XML",
        packet(body).as_bytes(),
    );
    assert!(!report(&base, &[term]).clean, "{body} {term}");
    assert!(remaining(&base, &[term]).holds_target, "{body} {term}");
    let (out, _) = redacted(&base, &[text_target(term)], &RedactOptions::default());
    let found = report(&out, &[term]);
    assert!(found.clean, "{body} {term}: {found:?}");
    let rest = remaining(&out, &[term]);
    assert!(!rest.holds_target, "{body} {term}: {:?}", rest.texts);
    let source = SliceSource(out.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let metadata = catalog.dict().unwrap().get(b"Metadata").unwrap();
    let metadata = doc.resolve(metadata).unwrap();
    String::from_utf8(doc.decode_stream(metadata.as_stream().unwrap()).unwrap()).unwrap()
}

#[test]
fn a_comment_or_a_character_data_section_hides_no_term_of_the_metadata() {
    let source = |text: &str| format!("<dc:source>{text}</dc:source>");
    for (text, term, after) in [
        ("a SECRET_<!--x-->TOKEN_88 b", "SECRET_TOKEN_88", "a  b"),
        ("a SECRET_<!--x--><!--y-->TOKEN_88 b", "SECRET_TOKEN_88", "a  b"),
        ("a SEC&#82;ET_<!--x-->TOKEN_88 b", "SECRET_TOKEN_88", "a  b"),
        ("a <!-- SECRET_TOKEN_88 --> b", "SECRET_TOKEN_88", "a  b"),
        (
            "a <!-- secret W5M0MpCehiHzreSzNTczkc9d --> b",
            "W5M0MpCehiHzreSzNTczkc9d",
            "a  b",
        ),
        ("a <!-- xpacket --> b", "xpacket", "a  b"),
    ] {
        let found = metadata_after(&source(text), term);
        assert!(found.contains(&source(after)), "{text}: {found}");
        assert!(!found.contains("<!--"), "{text}: {found}");
    }
    for text in ["SECRET_<![CDATA[TOKEN_88]]>", "SECRET_<?x y?>TOKEN_88"] {
        let found = metadata_after(&source(text), "SECRET_TOKEN_88");
        assert!(!found.contains("TOKEN_88"), "{found}");
    }
}

fn case_variants(count: usize) -> String {
    let letters = 15;
    (0..count)
        .map(|number| {
            let letter = |bit: usize| if number >> bit & 1 == 1 { 'A' } else { 'a' };
            let name: String = (0..letters).map(letter).collect();
            format!("/{name} ")
        })
        .collect()
}

#[test]
fn many_names_with_the_same_clean_text_get_their_new_names_in_time() {
    let mut pdf = page("/PieceInfo 9 0 R", b"", "");
    pdf.object(9, &format!("[{}]", case_variants(12_000)));
    let bytes = finish(pdf);
    let limits = CosLimits {
        deadline: Some(Instant::now() + Duration::from_secs(20)),
        ..no_repair()
    };
    let source = SliceSource(bytes.as_slice());
    let doc = CosDoc::open(&source, limits).unwrap();
    let targets = [text_target(&"a".repeat(15))];
    let mut out = Vec::new();
    redact_pdf(&doc, &targets, &RedactOptions::default(), &mut out).unwrap();
    for number in [1, 2, 11_999, 12_000] {
        let name = format!("/~{number}");
        assert!(contains(&out, name.as_bytes()), "{name}");
    }
    assert!(verify_redaction(&SliceSource(&out[..]), &targets, no_repair()).unwrap().clean);
}
