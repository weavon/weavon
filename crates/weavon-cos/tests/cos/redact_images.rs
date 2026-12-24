use weavon_cos::RedactOptions;

use crate::common::{contains, zlib};
use crate::redact::{redacted, report, text_target};
use crate::redact_channels::{
    IMAGE, TERM, boxed, codestream, finish, jpeg, jpegs, page, remaining, shown_texts, with_image,
    with_jpeg_2000, without_image_metadata,
};

fn padded(head: &[u8], text: &[u8], len: usize) -> Vec<u8> {
    let mut body = [head, text].concat();
    body.resize(len, b'x');
    body
}

fn segments_with_wrong_values() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let text = TERM.as_bytes();
    let counts = |table: u8| [&[table][..], &[0; 15], &[20]].concat();
    let mut density = jpeg(0xDD, b"\0\0");
    density.splice(14..18, *b"John");
    vec![
        (
            "a quantization table with a wrong precision",
            TERM,
            jpeg(0xDB, &padded(b"a", text, 129)),
        ),
        (
            "a quantization table with a wrong number",
            TERM,
            jpeg(0xDB, &padded(b"\x04", text, 65)),
        ),
        (
            "a second quantization table",
            TERM,
            jpeg(
                0xDB,
                &[&[0][..], &[1; 64], &padded(b"a", text, 129)].concat(),
            ),
        ),
        (
            "a Huffman table with a wrong class",
            TERM,
            jpeg(0xC4, &padded(&counts(0x20), text, 37)),
        ),
        (
            "a Huffman table with a wrong number",
            TERM,
            jpeg(0xC4, &padded(&counts(0x04), text, 37)),
        ),
        ("an arithmetic table", TERM, jpeg(0xCC, text)),
        (
            "a frame with wrong components",
            TERM,
            jpeg(0xC1, &padded(b"\x08\0\x01\0\x01\x05", text, 21)),
        ),
        (
            "a frame with a wrong precision",
            "SECRET",
            jpeg(0xC1, &[&b"SECRET"[..], &[1, 0x11, 0].repeat(84)].concat()),
        ),
        (
            "a scan with a wrong range",
            "xyz",
            jpeg(0xDA, b"\x01\x01\0xyz"),
        ),
        (
            "a scan with wrong tables",
            &TERM[..11],
            jpeg(0xDA, &[b"\x04", &text[..11]].concat()),
        ),
        ("the density of a JFIF header", "John", density),
    ]
}

#[test]
fn a_segment_of_a_jpeg_image_with_a_wrong_table_hides_no_term() {
    for (place, term, data) in segments_with_wrong_values() {
        let samples = b"\xFF\xDA\x00\x08\x01\x01\0\0\x3F\0\x12\xFF\x00\x34\xFF\xD0\x56\xFF\xD9";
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
            assert!(!contains(&image, term.as_bytes()), "{place}");
            assert!(image.ends_with(samples), "{place}");
            let (out, unchecked) = without_image_metadata(&base);
            assert_eq!(unchecked, 0, "{place}");
            assert!(
                !contains(&jpegs(&out).remove(0), term.as_bytes()),
                "{place}"
            );
        }
    }
}

#[test]
fn an_inline_jpeg_image_with_a_wrong_table_or_no_scan_hides_no_term() {
    let no_scan = [b"\xFF\xD8", TERM.as_bytes()].concat();
    let mut images = segments_with_wrong_values();
    images.push(("no scan", TERM, no_scan));
    for (place, term, data) in images {
        let encoded: String = zlib(&data)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();
        let content =
            format!("BI /W 1 /H 1 /CS /G /BPC 8 /F [/AHx /Fl /DCT] ID {encoded}>\nEI 0 0 m");
        let base = finish(page("", content.as_bytes(), ""));
        assert!(!report(&base, &[term]).clean, "{place}");
        for image_metadata in [false, true] {
            let mut options = RedactOptions::default();
            options.image_metadata = image_metadata;
            let (out, stats) = redacted(&base, &[text_target(term)], &options);
            assert_eq!(stats.unchecked, 0, "{place}");
            assert!(report(&out, &[term]).clean, "{place}");
            assert!(!remaining(&out, &[term]).holds_target, "{place}");
        }
    }
}

#[test]
fn an_inline_image_that_cannot_be_read_and_has_no_term_stays_and_is_counted() {
    let content = b"BI /W 1 /H 1 /CS /G /BPC 8 /F /DCT ID \xFF\xD8abc\nEI";
    let base = finish(page("", content, ""));
    let (out, unchecked) = without_image_metadata(&base);
    assert_eq!(unchecked, 1);
    assert_eq!(remaining(&out, &[]).unchecked.len(), 1);
}

const END: &[u8] = b"\xFF\xD9";
const SPLIT: &[u8] = b"\x01PAT_SECRET<!--x-->_101\x02";

fn image_file(header: &[u8], last: &[u8]) -> Vec<u8> {
    let start = boxed(b"jP  ", b"\r\n\x87\n");
    [&start[..], &boxed(b"jp2h", header), last].concat()
}

#[test]
fn a_box_with_no_length_ends_with_the_box_around_it() {
    let code = boxed(b"jp2c", &[&codestream(0), END].concat());
    let xml = boxed(b"xml ", format!("<x>{TERM}</x>").as_bytes());
    let last = [&xml[..], &code].concat();
    let blank = boxed(b"xml ", &[b' '; TERM.len() + 7]);
    let to_the_end = b"\0\0\0\0ihdr\0\0\0\x01";
    let resolution = boxed(b"res ", b"\0\0\0\0resc\0\x01\0\x01\0\x01\0\x01\0\0");
    for header in [&to_the_end[..], &resolution] {
        let base = with_jpeg_2000(&image_file(header, &last));
        let texts = remaining(&base, &[]).texts;
        assert!(texts.iter().any(|text| text.contains(TERM)));
        let (out, stats) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert_eq!((stats.streams, stats.unchecked), (1, 0));
        assert!(report(&out, &[TERM]).clean);
        let (stripped, unchecked) = without_image_metadata(&base);
        assert_eq!(unchecked, 0);
        for new in [out, stripped] {
            assert!(contains(
                &new,
                &image_file(header, &[&blank[..], &code].concat())
            ));
        }
    }

    let too_long = image_file(b"\0\0\0\x20ihdr\0\0\0\x01", &last);
    assert_eq!(
        remaining(&with_jpeg_2000(&too_long), &[]).unchecked.len(),
        1
    );
    let deep: Vec<u8> = (0..200_000).flat_map(|_| *b"\0\0\0\0res ").collect();
    let base = with_jpeg_2000(&image_file(&deep, &last));
    let texts = remaining(&base, &[]).texts;
    assert!(texts.iter().any(|text| text.contains(TERM)));
}

#[test]
fn a_comment_divides_no_term_in_the_binary_data_of_an_image() {
    let code = boxed(b"jp2c", &[&codestream(0), END].concat());
    let wide: Vec<u8> = std::str::from_utf8(&SPLIT[1..SPLIT.len() - 1])
        .unwrap()
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let broken = b"\x01PAT_SECRET<!--\xFF\0-->_101\x02";
    for text in [
        SPLIT,
        &[b"\0\0\0\x01", &wide[..], b"\0\x01"].concat(),
        broken,
    ] {
        for kind in [b"colr", b"cdef"] {
            let base = with_jpeg_2000(&image_file(&boxed(kind, text), &code));
            let texts = shown_texts(&base);
            assert!(texts.iter().any(|text| text.contains(TERM)), "{text:?}");
            assert!(remaining(&base, &[TERM]).holds_target);
        }
    }
}

#[test]
fn a_codestream_with_a_wrong_marker_hides_no_term() {
    let text = TERM.as_bytes();
    let tile = |len: u8, body: &[u8], data: &[u8]| {
        let head = [&b"\xFF\x4F\xFF\x90\0"[..], &[len], body].concat();
        [&head[..], b"\xFF\x93", data, END].concat()
    };
    let hidden = [b"xxxx", text].concat();
    let exact = b"\0\0\0\0\0\x20\0\x01";
    let long = b"\0\0\0\0\x0F\xFF\0\x01";
    let not_read = [
        ("a short tile-part header", tile(2, b"", &hidden)),
        (
            "a long tile-part header",
            tile(12, b"\0\0\0\0\0\0\0\x01\0\0", &hidden),
        ),
        (
            "tile data with no tile-part header",
            [&b"\xFF\x4F\xFF\x93"[..], text, END].concat(),
        ),
        (
            "a second start of tile data",
            tile(10, b"\0\0\0\0\0\0\0\x01", &[b"data\xFF\x93", text].concat()),
        ),
        (
            "a codestream with a wrong start",
            boxed(
                b"jp2c",
                &[&b"ab\xFF\x90\0\x0A"[..], exact, b"\xFF\x93", text].concat(),
            ),
        ),
    ];
    for (place, data) in not_read {
        let base = with_jpeg_2000(&data);
        assert_eq!(remaining(&base, &[]).unchecked.len(), 1, "{place}");
        let (_, stats) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert_eq!(stats.unchecked, 1, "{place}");
    }
    let packet = |head: &[u8]| tile(10, &[0, 0, 0, 0, 0, 0, 0, 1], &[head, text].concat());
    let mut no_end = packet(b"");
    no_end.truncate(no_end.len() - END.len());
    for (place, data) in [
        (
            "a packet marker over the end",
            packet(b"\xFF\x91\xFF\xD9\0\0"),
        ),
        ("a short packet marker", packet(b"\xFF\x91\0\x05\xFF\xD9\0")),
        ("a codestream with no end", no_end.clone()),
        (
            "a codestream in a box with no end",
            image_file(b"", &boxed(b"jp2c", &no_end)),
        ),
    ] {
        let base = with_jpeg_2000(&data);
        assert_eq!(remaining(&base, &[]).unchecked.len(), 1, "{place}");
        let (_, stats) = redacted(&base, &[text_target(TERM)], &RedactOptions::default());
        assert_eq!(stats.unchecked, 1, "{place}");
    }
    let too_long = with_jpeg_2000(&tile(10, long, &hidden));
    let texts = remaining(&too_long, &[]).texts;
    assert!(texts.iter().any(|found| found.contains(TERM)));
    for marker in [
        0x51, 0x52, 0x53, 0x55, 0x57, 0x58, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x61, 0x63,
    ] {
        let len = (text.len() as u16 + 2).to_be_bytes();
        let segment = [&[0xFF, marker][..], &len, text].concat();
        let mut data = [&codestream(0), END].concat();
        data.splice(8..8, segment);
        let texts = remaining(&with_jpeg_2000(&data), &[]).texts;
        assert!(texts.iter().any(|found| found.contains(TERM)), "{marker:X}");
    }
}
