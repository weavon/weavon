use std::time::{Duration, Instant};

use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosLimits, ObjRef, RedactOptions, RemainingText, StandardClaims, audit_text,
    redact_pdf, remaining_text, verify_redaction,
};

use crate::common::{Pdf, contains, no_repair, zlib};
use crate::redact::{redacted, report, text_target};

pub(crate) const TERM: &str = "PAT_SECRET_101";
const PAGE_TREE: &str = "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>";

/// The last object that this function writes is 5.
pub(crate) fn page(catalog: &str, content: &[u8], resources: &str) -> Pdf {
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

pub(crate) fn finish(mut pdf: Pdf) -> Vec<u8> {
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

pub(crate) fn with_stream(catalog: &str, dict: &str, data: &[u8]) -> Vec<u8> {
    let mut pdf = page(catalog, b"0 0 m", "");
    pdf.stream(9, &format!("{dict} /Filter /FlateDecode"), &zlib(data));
    finish(pdf)
}

pub(crate) fn remaining(bytes: &[u8], terms: &[&str]) -> RemainingText {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let targets: Vec<_> = terms.iter().map(|term| text_target(term)).collect();
    remaining_text(&doc, &targets).unwrap()
}

/// The texts of the file as a reader shows them. In [`RemainingText::texts`], a zero width
/// space stands where a markup divides a text.
pub(crate) fn shown_texts(bytes: &[u8]) -> Vec<String> {
    let texts = remaining(bytes, &[]).texts.into_iter();
    texts.map(|text| text.replace('\u{200B}', "")).collect()
}

pub(crate) fn jpeg(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut data = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xFF".to_vec();
    data.push(marker);
    data.extend((body.len() as u16 + 2).to_be_bytes());
    data.extend(body);
    data.extend(b"\xFF\xC0\x00\x0B\x08\0\x01\0\x01\x01\x01\x11\0");
    data.extend(b"\xFF\xDA\x00\x08\x01\x01\0\0\x3F\0\x12\xFF\x00\x34\xFF\xD0\x56\xFF\xD9");
    data
}

pub(crate) const IMAGE: &str = "/Type /XObject /Subtype /Image /Width 1 /Height 1 \
    /ColorSpace /DeviceGray /BitsPerComponent 8";

pub(crate) fn with_image(data: &[u8]) -> Vec<u8> {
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
            with_stream("/AcroForm <</Fields [] /XFA 9 0 R>>", "", form.as_bytes()),
        ),
        ("an XFA array", finish(parts)),
        (
            "an XFA value with references",
            with_stream("/AcroForm <</Fields [] /XFA 9 0 R>>", "", entity.as_bytes()),
        ),
        (
            "an XFA text with a style",
            with_stream(
                "/AcroForm <</Fields [] /XFA 9 0 R>>",
                "",
                b"<p>PAT_<b>SEC</b>RET<xhtml:span\nstyle=\"color:#f00\">_10</xhtml:span>1</p>",
            ),
        ),
        (
            "a rich text string",
            finish(page(
                "/PieceInfo <</RV (<body><p>PAT_<i>SECRET</i>&#95;101</p></body>)>>",
                b"",
                "",
            )),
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
        let found = shown_texts(&bytes);
        assert!(
            found.iter().any(|text| text.contains(TERM)),
            "{place}: {found:?}"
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

pub(crate) fn without_image_metadata(bytes: &[u8]) -> (Vec<u8>, u64) {
    let mut options = RedactOptions::default();
    options.image_metadata = true;
    let (out, stats) = redacted(bytes, &[], &options);
    (out, stats.unchecked)
}

pub(crate) fn jpegs(bytes: &[u8]) -> Vec<Vec<u8>> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let found = audit_text(&doc).unwrap().jpegs;
    found.into_iter().map(|(_, data)| data).collect()
}

#[test]
fn an_image_loses_its_metadata_and_keeps_its_scan() {
    let clean = jpeg(0xDD, b"\0\0");
    let mut thumbnail = clean.clone();
    thumbnail.splice(18..20, [1, 1]);
    let mut spoiled = jpeg(0xE1, b"Exif\0\0x");
    spoiled.splice(20..20, *b"\0between\xFF");
    let mut open = jpeg(0xDD, b"\0\0");
    open.truncate(open.len() - 2);
    for (data, after) in [
        (jpeg(0xE1, b"Exif\0\0x"), None),
        (jpeg(0xED, b"Photoshop 3.0\0"), None),
        (jpeg(0xFE, b"made by Ann"), None),
        ([clean.as_slice(), b"after the end"].concat(), Some(&clean)),
        (thumbnail, Some(&clean)),
        (open, Some(&clean)),
        (clean.clone(), Some(&clean)),
        (spoiled, None),
        (jpeg(0xEE, b"Adobe\0\x65\x80\0\0\0\x02"), None),
    ] {
        let (out, unchecked) = without_image_metadata(&with_image(&data));
        assert_eq!(unchecked, 0);
        let found = jpegs(&out).remove(0);
        if let Some(after) = after {
            assert_eq!(&found, after);
        }
        assert!(found.starts_with(b"\xFF\xD8\xFF\xE0\x00\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xFF"));
        assert!(found.ends_with(&clean[clean.len() - 20..]), "{found:?}");
        for word in [&b"Exif"[..], b"Photoshop", b"Ann", b"between", b"after"] {
            assert!(!contains(&out, word), "{found:?}");
        }
    }
    let color = jpeg(0xEE, b"Adobe\0\x65\x80\x01\0\0\x02");
    let (out, _) = without_image_metadata(&with_image(&color));
    assert!(contains(&out, b"Adobe\0\x64\0\0\0\0\x02"));

    let inline = [
        &b"/Span <</Alt (kept)>> BDC BI /W 1 /H 1 /CS /G /BPC 8 /F /DCT ID "[..],
        &jpeg(0xFE, b"made by Ann"),
        b"\nEI EMC",
    ]
    .concat();
    let (out, _) = without_image_metadata(&finish(page("", &inline, "")));
    assert_eq!(jpegs(&out).len(), 1);
    assert!(remaining(&out, &[]).texts.iter().any(|text| text == "kept"));
    assert!(!remaining(&out, &["Ann"]).holds_target);

    let (_, unchecked) = without_image_metadata(&with_image(b"\xFF\xD8 no scan"));
    assert_eq!(unchecked, 1);
}

pub(crate) fn boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
}

pub(crate) fn with_jpeg_2000(data: &[u8]) -> Vec<u8> {
    let mut pdf = page("", b"/Im0 Do", "/XObject <</Im0 9 0 R>>");
    pdf.stream(9, &format!("{IMAGE} /Filter /JPXDecode"), data);
    finish(pdf)
}

/// A JPEG 2000 file with `text` in an XML box, in the main header and in the
/// header of the second tile-part (ISO/IEC 15444-1, Annex A and Annex I).
fn jpeg_2000(text: &str) -> [Vec<u8>; 2] {
    let len = (text.len() as u16 + 4).to_be_bytes();
    let comment = [b"\xFF\x64", &len[..], b"\x00\x01", text.as_bytes()].concat();
    let tile = |header: &[u8], len: u32| {
        let start = [&b"\xFF\x90\x00\x0A\0\0"[..], &len.to_be_bytes(), b"\0\x01"].concat();
        [&start[..], header, b"\xFF\x93\xFF\x10data"].concat()
    };
    let code = [
        &b"\xFF\x4F\xFF\x51\x00\x04ab"[..],
        &comment,
        &tile(b"", 20),
        &tile(&comment, 0),
        b"\xFF\xD9",
    ]
    .concat();
    let file = [
        boxed(b"jP  ", b"\r\n\x87\n"),
        boxed(b"xml ", text.as_bytes()),
        boxed(b"jp2c", &code),
    ]
    .concat();
    [file, code]
}

#[test]
fn a_jpeg_2000_image_hides_no_term() {
    let files = jpeg_2000(TERM).into_iter();
    for (data, after) in files.zip(jpeg_2000(&" ".repeat(TERM.len()))) {
        let base = with_jpeg_2000(&data);
        let found = remaining(&base, &[]).texts;
        let places = data
            .windows(TERM.len())
            .filter(|part| *part == TERM.as_bytes());
        let texts = found.iter().filter(|text| text.contains(TERM));
        assert_eq!(texts.count(), places.count());
        let (out, stats) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert_eq!(stats.unchecked, 0);
        assert!(report(&out, &[TERM]).clean);
        assert!(contains(&out, &after));
        let (out, unchecked) = without_image_metadata(&base);
        assert_eq!(unchecked, 0);
        assert!(contains(&out, &after));
    }
}

pub(crate) fn codestream(tile_len: u32) -> Vec<u8> {
    let head = b"\xFF\x4F\xFF\x51\x00\x04ab\xFF\x90\x00\x0A\0\0";
    let data = b"\0\x01\xFF\x93\xFF\x91\x00\x04\xFF\xD9\xFF\x92data";
    [&head[..], &tile_len.to_be_bytes(), data].concat()
}

#[test]
fn a_jpeg_2000_image_hides_no_term_in_its_header_or_after_its_end() {
    let end = b"\xFF\xD9";
    let head = |inner: &[u8]| {
        let inner = [&boxed(b"ihdr", b"\0\0\0\x01"), inner].concat();
        [boxed(b"jP  ", b"\r\n\x87\n"), boxed(b"jp2h", &inner)].concat()
    };
    let whole = |len: u32| [&codestream(len)[..], end].concat();
    let places = |text: &str, last: &[u8]| {
        let text = text.as_bytes();
        let tail = [&codestream(26), text, end].concat();
        let to_the_end = [&b"\0\0\0\0jp2c"[..], &whole(0), last].concat();
        vec![
            ("a raw codestream", [&whole(0), text].concat()),
            (
                "a raw codestream with a length",
                [&whole(26), text].concat(),
            ),
            (
                "a codestream with a wrong length",
                [&whole(4000), text].concat(),
            ),
            ("the space between two tile-parts", tail),
            (
                "a codestream in a box",
                [head(b""), boxed(b"jp2c", &[&whole(0), text].concat())].concat(),
            ),
            (
                "a box after a codestream with no length",
                [head(b""), to_the_end].concat(),
            ),
            (
                "an XML box of the header",
                [head(&boxed(b"xml ", text)), boxed(b"jp2c", &whole(0))].concat(),
            ),
            (
                "a UUID box of the header",
                [head(&boxed(b"uuid", text)), boxed(b"jp2c", &whole(0))].concat(),
            ),
            (
                "an unknown box of the header",
                [head(&boxed(b"abcd", text)), boxed(b"jp2c", &whole(0))].concat(),
            ),
        ]
    };
    let before = places(TERM, &boxed(b"xml ", TERM.as_bytes()));
    let after = places(&" ".repeat(TERM.len()), &[b' '; TERM.len() + 8]);
    for ((place, data), (_, after)) in before.into_iter().zip(after) {
        let base = with_jpeg_2000(&data);
        let found = remaining(&base, &[]);
        assert!(
            found.texts.iter().any(|text| text.contains(TERM)),
            "{place}"
        );
        assert!(found.unchecked.is_empty(), "{place}");
        let (out, stats) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert_eq!(stats.unchecked, 0, "{place}");
        assert!(report(&out, &[TERM]).clean, "{place}");
        assert!(contains(&out, &after), "{place}");
        let (stripped, unchecked) = without_image_metadata(&base);
        assert_eq!(unchecked, 0, "{place}");
        assert!(contains(&stripped, &after), "{place}");
    }
}

#[test]
fn a_term_in_a_color_profile_or_a_marker_of_a_jpeg_2000_image_stays_and_is_counted() {
    let profile = [b"\x02\0\0desc\0", TERM.as_bytes(), b"\0"].concat();
    let code = [&codestream(0)[..], b"\xFF\xD9"].concat();
    let boxes = [
        boxed(b"jp2h", &boxed(b"colr", &profile)),
        boxed(b"jp2c", &code),
    ]
    .concat();
    let len = (TERM.len() as u16 + 2).to_be_bytes();
    let mut marker = code.clone();
    let segment = [b"\xFF\x5C", &len[..], TERM.as_bytes()].concat();
    marker.splice(8..8, segment);
    for data in [boxes, marker] {
        let base = with_jpeg_2000(&data);
        let found = remaining(&base, &[]).texts;
        assert!(found.iter().any(|text| text.contains(TERM)));
        for image_metadata in [false, true] {
            let mut options = RedactOptions::default();
            options.image_metadata = image_metadata;
            let (out, stats) = redacted(&base, &[text_target(TERM)], &options);
            assert_eq!(stats.unchecked, 1);
            assert!(!report(&out, &[TERM]).clean);
            assert!(remaining(&out, &[TERM]).holds_target);
        }
    }
}

#[test]
fn a_segment_of_a_jpeg_image_with_a_wrong_length_hides_no_term() {
    let start = b"\xFF\xC0\x00\x0B\x08\0\x01\0\x01\x01\x01\x11\0";
    let at = |data: &[u8], part: &[u8]| {
        let mut parts = data.windows(part.len());
        parts.position(|found| found == part).unwrap()
    };
    let text = TERM.as_bytes();
    let table = [&[0; 17][..], text].concat();
    let header = |signature: &[u8]| [signature, &text[..14 - signature.len()]].concat();
    let mut first = jpeg(0xDD, b"\0\0");
    first.splice(6..20, header(b"JFIF\0"));
    for (place, data) in [
        ("a restart interval", jpeg(0xDD, &[b"\0\0", text].concat())),
        ("a number of lines", jpeg(0xDC, text)),
        ("a Huffman table", jpeg(0xC4, &table)),
        ("a quantization table", jpeg(0xDB, text)),
        ("an arithmetic table", jpeg(0xCC, &[text, b"abc"].concat())),
        ("a second frame", jpeg(0xC1, text)),
        ("a JFIF header", first),
        ("an Adobe header", jpeg(0xEE, &header(b"Adobe")[..12])),
    ] {
        let term = match place {
            "a JFIF header" => &TERM[..9],
            "an Adobe header" => &TERM[..7],
            _ => TERM,
        };
        let mut pdf = page("", b"/Im0 Do", "/XObject <</Im0 9 0 R>>");
        let filters = format!("{IMAGE} /Filter [/FlateDecode /DCTDecode]");
        pdf.stream(9, &filters, &zlib(&data));
        for base in [with_image(&data), finish(pdf)] {
            assert!(remaining(&base, &[term]).holds_target, "{place}");
            assert!(!report(&base, &[term]).clean, "{place}");
            let (out, stats) = redacted(&base, &[text_target(term)], &RedactOptions::default());
            assert_eq!((stats.streams, stats.unchecked), (1, 0), "{place}");
            assert!(report(&out, &[term]).clean, "{place}");
            let image = jpegs(&out).remove(0);
            assert_eq!(
                image[at(&image, start)..],
                data[at(&data, start)..],
                "{place}"
            );
        }
        let (out, unchecked) = without_image_metadata(&with_image(&data));
        assert_eq!(unchecked, 0, "{place}");
        assert!(!remaining(&out, &[term]).holds_target, "{place}");
    }
}

#[test]
fn an_inline_image_keeps_its_samples_when_they_hold_the_end_operator() {
    let mut data = jpeg(0xFE, b"made by Ann");
    let end = data.len() - 2;
    data.splice(end..end, *b"a EI b\nEI\n");
    let hexadecimal: String = data.iter().map(|byte| format!("{byte:02X}")).collect();
    let content = format!(
        "/Span <</Alt (kept)>> BDC BI /W 1 /H 1 /CS /G /BPC 8 /F [/AHx /DCT] ID {hexadecimal}>\nEI EMC"
    );
    let (out, unchecked) = without_image_metadata(&finish(page("", content.as_bytes(), "")));
    assert_eq!(unchecked, 0);
    let found = jpegs(&out);
    assert_eq!(found.len(), 1);
    assert!(found[0].ends_with(&data[data.len() - 30..]), "{found:?}");
    assert!(!contains(&found[0], b"Ann"));
    assert!(remaining(&out, &[]).texts.iter().any(|text| text == "kept"));
}

#[test]
fn a_style_tag_hides_no_term_of_a_rich_text() {
    let splits = [
        "PAT_<span>SECRET</span><span title=\"a>b\">_101</span>",
        "PAT_<span>SECRET</span><span title='a>b' id=\"'\">_101</span>",
        "PAT_<SPAN>SECRET</SPAN><B>_101</B>",
        "PAT_<mark>SECRET</mark><code>_1</code><small>0</small><kbd>1</kbd>",
        "PAT_SECRET<i/>_101",
        "PAT_SECRET<span/>_101",
        "PAT_SECRET<X:Del id='1'>_101",
        "PAT_SECRET<b title=\">_101",
        "PAT_SECRET<SPAN title=\"&#62;\">&#95;1</SPAN>01",
        "PAT_SECRET<br/>_101",
        "PAT_<BR clear='all'>SECRET<br />_101",
        "PAT_SECRET<wbr/>_1<img src='a>b'/>01",
        "PAT_<time>SECRET</time><data value='1'>_101</data>",
        "<ruby>PAT_<rb>SECRET</rb><rp></rp><rt>_101</rt></ruby>",
    ];
    for split in splits {
        let text = format!("<p>{split}</p>");
        for base in [
            with_stream("/AcroForm <</Fields [] /XFA 9 0 R>>", "", text.as_bytes()),
            finish(page(&format!("/PieceInfo <</RV ({text})>>"), b"", "")),
        ] {
            let found = shown_texts(&base);
            assert!(found.iter().any(|text| text.contains(TERM)), "{split}");
            assert!(remaining(&base, &[TERM]).holds_target, "{split}");
            assert!(!report(&base, &[TERM]).clean, "{split}");
            let (out, _) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
            assert!(report(&out, &[TERM]).clean, "{split}");
            assert!(!remaining(&out, &[TERM]).holds_target, "{split}");
            assert!(!contains(&out, b"SECRET"), "{split}");
        }
    }
    let apart = "<p>PAT_SECRET</p><p>_101</p><name>PAT_SECRET</name><name>_101</name>";
    let base = with_stream("/AcroForm <</Fields [] /XFA 9 0 R>>", "", apart.as_bytes());
    assert!(!remaining(&base, &[TERM]).holds_target);
    assert!(report(&base, &[TERM]).clean);
}

#[test]
fn a_text_next_to_a_markup_is_also_a_word_of_the_remaining_text() {
    let source = |text: &str| packet(&format!("<dc:source>{text}</dc:source>"));
    let is_word = |bytes: &[u8]| {
        let found = remaining(bytes, &[]).texts;
        let mut words = found
            .iter()
            .flat_map(|text| text.split(|c: char| c.is_whitespace() || c == '\u{200B}'));
        words.any(|word| word == TERM)
    };
    for text in [
        format!("caf\u{E9}<!--x-->{TERM}"),
        format!("caf\u{E9}_<!--x-->{TERM}"),
        format!("{TERM}<!--x-->caf\u{E9}"),
        format!("{TERM}<?x y?>caf\u{E9}"),
        format!("caf\u{E9}<?x y?>{TERM}"),
    ] {
        let dict = "/Type /Metadata /Subtype /XML";
        let base = with_stream("/Metadata 9 0 R", dict, source(&text).as_bytes());
        assert!(is_word(&base), "{text}");
        let base = with_stream("/AcroForm <</XFA 9 0 R>>", "", text.as_bytes());
        assert!(is_word(&base), "{text}");
    }
    let styled = format!("<p>caf\u{E9}<b>{TERM}</b>caf\u{E9}</p>");
    let base = with_stream("/AcroForm <</XFA 9 0 R>>", "", styled.as_bytes());
    assert!(is_word(&base));
}

#[test]
fn a_term_next_to_a_markup_is_in_one_text_of_the_file() {
    let form = "/AcroForm <</XFA 9 0 R>>";
    for split in [
        format!("<p><!--x-->{TERM}</p>"),
        format!("<p>{TERM}<!--x--></p>"),
        format!("<p>a<!--x-->{TERM}<?x y?>b</p>"),
        format!("caf\u{E9}<!--x-->{TERM}"),
        format!("<p>see <b>{TERM}</b>, or a<i>b</i></p>"),
        format!("<p>R&amp;D&#160;<i>a</i>{TERM} &lt;b&gt;</p>"),
        "<p>x<!--x-->PAT_<b>SECRET</b>_101<br/>x</p>".to_owned(),
        format!("<![CDATA[a]]>{TERM}<![CDATA[<b>]]>"),
    ] {
        let info = format!("<dc:source>{split}</dc:source>")
            .replace("<p>", "")
            .replace("</p>", "");
        let big: Vec<u8> = split.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let latin: Vec<u8> = split.chars().map(|c| c as u8).chain(*b" \xE9").collect();
        let string: String = big.iter().map(|byte| format!("{byte:02X}")).collect();
        let mut files = vec![
            ("a stream", with_stream(form, "", split.as_bytes())),
            ("a stream in UTF-16", with_stream(form, "", &wide(&split))),
            ("a stream in Latin-1", with_stream(form, "", &latin)),
            (
                "a string",
                finish(page(&format!("/PieceInfo <</RV <FEFF{string}>>>"), b"", "")),
            ),
            ("a JPEG comment", with_image(&jpeg(0xFE, split.as_bytes()))),
        ];
        if !split.contains("<b>") {
            let dict = "/Type /Metadata /Subtype /XML";
            files.push((
                "a packet",
                with_stream("/Metadata 9 0 R", dict, packet(&info).as_bytes()),
            ));
        }
        for (place, base) in files {
            let found = shown_texts(&base);
            let count: usize = found.iter().map(|text| text.matches(TERM).count()).sum();
            assert_eq!(count, 1, "{place} {split}: {found:?}");
            let (out, _) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
            assert!(report(&out, &[TERM]).clean, "{place} {split}");
            assert!(!remaining(&out, &[TERM]).holds_target, "{place} {split}");
        }
    }
}

#[test]
fn a_run_of_characters_is_not_a_second_text_when_the_file_shows_it() {
    let found = |data: &[u8]| {
        let texts = shown_texts(&with_stream("/Other 9 0 R", "", data));
        texts
            .iter()
            .map(|text| text.matches(TERM).count())
            .sum::<usize>()
    };
    assert_eq!(found(format!("Jo {TERM} \u{2019}").as_bytes()), 1);
    assert_eq!(found(&wide(&format!("Jo {TERM} \u{2019} x"))), 1);
    assert_eq!(
        found(
            format!("caf\u{E9} {TERM}")
                .chars()
                .map(|c| c as u8)
                .collect::<Vec<_>>()
                .as_slice()
        ),
        1
    );
}

#[test]
fn a_removal_of_the_metadata_empties_each_packet_and_the_information() {
    let body = "<dc:creator><rdf:Seq><rdf:li>Ann Lee</rdf:li></rdf:Seq></dc:creator>";
    let claim = "<pdfaid:part xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">2</pdfaid:part>\
                 <pdfaid:conformance xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">U\
                 </pdfaid:conformance>";
    let metadata = packet(body);
    let dict = "/Type /Metadata /Subtype /XML /Author (Ann Lee)";
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Metadata 11 0 R";
    let mut pdf = page(
        "/Metadata 10 0 R /PieceInfo <</Own <</Private 12 0 R>>>> \
         /AF [<</Type /Filespec /F (a) /EF <</F 13 0 R>>>>]",
        b"/Fm0 Do",
        "/XObject <</Fm0 9 0 R>>",
    );
    pdf.stream(9, form, b"0 0 m n")
        .stream(10, dict, packet(&format!("{body}{claim}")).as_bytes())
        .stream(11, "", metadata.as_bytes())
        .stream(12, "/Filter /FlateDecode", &zlib(metadata.as_bytes()))
        .stream(13, "/Type /EmbeddedFile", metadata.as_bytes())
        .object(14, "<</Title (Ann Lee) /Own (Ann Lee)>>");
    pdf.xref_table("/Root 1 0 R /Info 14 0 R");
    let mut options = RedactOptions::default();
    options.strip_metadata = true;
    let (out, stats) = redacted(&pdf.bytes, &[], &options);
    assert_eq!(stats.unchecked, 0);
    let source = SliceSource(out.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let audit = audit_text(&doc).unwrap();
    assert_eq!(audit.packets.len(), 3);
    for (_, packet) in &audit.packets {
        let packet = String::from_utf8(packet.clone()).unwrap();
        assert!(packet.contains("<rdf:RDF"), "{packet}");
        assert!(!packet.contains("Ann"), "{packet}");
    }
    let claims = StandardClaims::of(&doc).unwrap().pdfa.unwrap();
    assert_eq!((&*claims.part, &*claims.conformance), ("2", "U"));
    let holders = audit
        .text
        .texts
        .iter()
        .filter(|text| text.contains("Ann Lee"));
    assert_eq!(holders.count(), 1, "the attached file keeps its text");
}

#[test]
fn a_document_type_with_no_end_is_read_in_time() {
    let text = "<!DOCTYPE [>".repeat(120_000);
    let bytes = with_stream("/AcroForm <</XFA 9 0 R>>", "", text.as_bytes());
    let start = Instant::now();
    assert!(!remaining(&bytes, &[TERM]).holds_target);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}

#[test]
fn a_redaction_changes_only_the_comment_of_a_calculator_function() {
    let program = format!("{{ % {TERM}\n1 exch sub }}");
    let base = with_stream(
        "/Other 9 0 R",
        "/FunctionType 4 /Domain [0 1] /Range [0 1]",
        program.as_bytes(),
    );
    let (out, _) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
    assert!(contains(&out, b"{ \n1 exch sub }"));
}

#[test]
fn an_attached_file_that_is_no_text_is_in_the_result() {
    let attached = |data: &[u8]| {
        with_stream(
            "/AF [<</Type /Filespec /F (a) /EF <</F 9 0 R>>>>]",
            "",
            data,
        )
    };
    let found = remaining(&attached(b"PK\x03\x04\0\0"), &[]);
    assert_eq!(found.binary_files, [ObjRef::new(9, 0)]);
    let found = remaining(&attached(b"a,b\r\n1,2\r\n"), &[]);
    assert_eq!(found.binary_files, Vec::<ObjRef>::new());
}

#[test]
fn an_escape_or_another_encoding_of_a_string_hides_no_term() {
    for (content, info) in [
        ("(PAT\\137SECRET_101) MP", ""),
        ("0 0 m (PAT\\137SECRET_101)", ""),
        ("", "/PieceInfo <</A <5041545F5345435245545F313031>>>"),
        ("", "/PieceInfo <</A (PAT&#95;SECRET_101)>>"),
    ] {
        let base = finish(page(info, content.as_bytes(), ""));
        assert!(remaining(&base, &[TERM]).holds_target, "{content}{info}");
        assert!(!report(&base, &[TERM]).clean, "{content}{info}");
        let (out, _) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert!(report(&out, &[TERM]).clean, "{content}{info}");
        assert!(!remaining(&out, &[TERM]).holds_target, "{content}{info}");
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

pub(crate) fn packet(body: &str) -> String {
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
        (
            "a SECRET_<!--x--><!--y-->TOKEN_88 b",
            "SECRET_TOKEN_88",
            "a  b",
        ),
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
    assert!(
        verify_redaction(&SliceSource(&out[..]), &targets, no_repair())
            .unwrap()
            .clean
    );
}
