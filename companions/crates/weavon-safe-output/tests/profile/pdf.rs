use crate::{accepts, support::*, swap};
use weavon_safe_output::GrammarId::SafePdfV1;

type Edit = (usize, &'static str, &'static str);

fn document() -> Vec<Vec<u8>> {
    let font = sfnt(true, None, false);
    vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 100] /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents [6 0 R 7 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 50 50] /CropBox [0 0 40 40] /Rotate 90 /Contents 12 0 R /Resources << /XObject << /X1 8 0 R /Im1 9 0 R >> /ExtGState << /GS1 10 0 R >> /Font << /F2 11 0 R >> >> >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
        pdf_stream("", b"q BT /F1 12 Tf 10 10 Td (One \\(1\\)) Tj ET Q"),
        pdf_stream("", b"0.5 g 0 0 10 10 re f"),
        pdf_stream("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im2 9 0 R >> >>", b"q 10 0 0 10 0 0 cm /Im2 Do Q"),
        pdf_stream("/Type /XObject /Subtype /Image /Width 9 /Height 1 /BitsPerComponent 1 /ColorSpace /DeviceGray", &[0xaa, 0x80]),
        b"<< /Type /ExtGState /ca 0.5 /CA 1 /BM /Normal >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Abc /Encoding /WinAnsiEncoding /FirstChar 65 /LastChar 66 /Widths [500 600] /FontDescriptor 13 0 R >>".to_vec(),
        pdf_stream("", b"/GS1 gs /X1 Do /Im1 Do BT /F2 9 Tf <4142> Tj [(A) -20.5 (B)] TJ ET 0 0 m 5 5 l h S"),
        b"<< /Type /FontDescriptor /FontName /Abc /Flags 4 /FontBBox [-10 -200 900 800] /ItalicAngle -9.5 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile3 14 0 R >>".to_vec(),
        pdf_stream("/Subtype /OpenType /Filter /FlateDecode", &zlib(&font)),
    ]
}

fn stream(objects: &mut [Vec<u8>], index: usize, info: &str, bytes: &[u8]) {
    objects[index - 1] = pdf_stream(info, bytes);
}

#[test]
fn object_graph_and_dictionaries() {
    let base = document();
    assert!(accepts(SafePdfV1, &pdf_with(&base, "")));
    let accepted: [Edit; 6] = [
        (8, "/BBox", "/FormType 1 /BBox"),
        (4, "/Rotate 90", "/Rotate 270"),
        (4, " /CropBox [0 0 40 40]", ""),
        (3, "/Contents [6 0 R 7 0 R]", "/Contents [7 0 R 6 0 R]"),
        (10, " /BM /Normal", ""),
        (5, " /Encoding /WinAnsiEncoding", ""),
    ];
    let rejected: [Edit; 28] = [
        (8, "/BBox", "/FormType 2 /BBox"),
        (8, "/BBox [0 0 10 10]", ""),
        (2, "/Count 2", "/Count 3"),
        (2, "/Count 2", "/Count 02"),
        (2, "[3 0 R 4 0 R]", "[3 0 R 3 0 R]"),
        (2, "[3 0 R 4 0 R]", "[3 0 R 2 0 R]"),
        (2, "[3 0 R 4 0 R]", "[3 0 R 99 0 R]"),
        (2, " /MediaBox [0 0 200 100]", ""),
        (2, "[0 0 200 100]", "[200 0 0 100]"),
        (2, "[0 0 200 100]", "[0 0 200]"),
        (2, "[0 0 200 100]", "[0 0 200 100 5]"),
        (3, "/Parent 2 0 R", "/Parent 1 0 R"),
        (3, "[6 0 R 7 0 R]", "[6 0 R 6 0 R]"),
        (4, "/Rotate 90", "/Rotate 45"),
        (4, "/Rotate 90", "/Rotate 90 /Rotate 90"),
        (4, "/X1 8 0 R", "/X1 10 0 R"),
        (4, "/GS1 10 0 R", "/GS1 10 0 R /GS2 10 0 R"),
        (4, "/Im1 9 0 R", "/Name 9 0 R"),
        (8, "/Im2 9 0 R", "/Im2 8 0 R"),
        (10, "/ca 0.5", "/ca 0"),
        (10, "/ca 0.5", "/ca 1.5"),
        (10, "/BM /Normal", "/BM /Multiply"),
        (11, "/LastChar 66", "/LastChar 67"),
        (11, "[500 600]", "[500 600 700]"),
        (11, "/BaseFont /Abc", "/BaseFont /Abd"),
        (13, "/FontFile3", "/FontFile2"),
        (13, " /StemV 80", ""),
        (1, "/Pages 2 0 R", "/Pages 2 0 R /OpenAction 3 0 R"),
    ];
    for (edits, expected) in [(&accepted[..], true), (&rejected, false)] {
        for (index, from, to) in edits {
            let mut objects = base.clone();
            objects[index - 1] = swap(&objects[index - 1], from.as_bytes(), to.as_bytes());
            let file = pdf_with(&objects, "");
            assert_eq!(
                accepts(SafePdfV1, &file),
                expected,
                "{index}: {from} -> {to}"
            );
        }
    }
    let mut lost = base.clone();
    lost.push(b"<< /Type /ExtGState >>".to_vec());
    assert!(!accepts(SafePdfV1, &pdf_with(&lost, "")));
    assert!(!accepts(SafePdfV1, &pdf_with(&base, "/Info 1 0 R")));
}

#[test]
fn page_operators() {
    let base = document();
    let cases = [
        ("q Q", true),
        ("q", false),
        ("Q q", false),
        ("BT /F1 12 Tf ET", true),
        ("BT (x) Tj ET", false),
        ("(x) Tj", false),
        ("BT /F1 12 Tf 0 Tr (x) Tj ET", true),
        ("BT /F1 12 Tf 3 Tr (x) Tj ET", false),
        ("BT /F1 12 Tf 7 Tr (x) Tj ET", false),
        ("BT /F1 0 Tf (x) Tj ET", false),
        ("BT /F1 12 Tf 0 Tz (x) Tj ET", false),
        ("BT q Q ET", false),
        ("BT /F1 12 Tf", false),
        ("0 0 m 5 5 l S", true),
        ("0 0 m 5 5 l", false),
        ("5 5 l S", false),
        ("0 0 5 5 re W n", true),
        ("0 0 5 5 re W", false),
        ("0 0 5 5 re q Q n", false),
        ("1 0 0 rg 0 0 5 5 re f*", true),
        ("2 0 0 rg", false),
        ("1 0 rg", false),
        ("1 0 0 1 5 5 cm", true),
        ("0 -1 1 0 5 5 cm", true),
        ("0 0 0 0 5 5 cm", false),
        ("2 1 4 2 0 0 cm", false),
        ("BT 1 0 0 0 5 5 Tm ET", false),
        ("-1 w", false),
        ("2 J", true),
        ("3 J", false),
        ("/F1 12 Tf", false),
        ("BT /F9 12 Tf ET", false),
        ("BI ID EI", false),
        ("5", false),
        ("1e3 w", false),
        ("0 0 5 5 re f % note", false),
        ("BT /F1 12 Tf <41 42> Tj ET", false),
        ("BT /F1 12 Tf <414> Tj ET", false),
        ("BT /F1 12 Tf (a\\101) Tj ET", false),
    ];
    for (code, expected) in cases {
        let mut objects = base.clone();
        stream(&mut objects, 7, "", code.as_bytes());
        assert_eq!(
            accepts(SafePdfV1, &pdf_with(&objects, "")),
            expected,
            "{code}"
        );
    }
    for (levels, expected) in [(28, true), (29, false)] {
        let mut objects = base.clone();
        let code = ["q ".repeat(levels), "Q ".repeat(levels)].concat();
        stream(&mut objects, 7, "", code.as_bytes());
        assert_eq!(
            accepts(SafePdfV1, &pdf_with(&objects, "")),
            expected,
            "{levels}"
        );
    }
}

#[test]
fn image_samples_match_the_dictionary() {
    let base = document();
    let info = |w: u32, bits: u8, color: &str| {
        format!(
            "/Type /XObject /Subtype /Image /Width {w} /Height 1 /BitsPerComponent {bits} /ColorSpace /Device{color}"
        )
    };
    let cases: [(String, &[u8], bool); 9] = [
        (info(9, 1, "Gray"), &[0xff, 0x80], true),
        (info(9, 1, "Gray"), &[0xff, 0x81], false),
        (info(9, 1, "Gray"), &[0xff], false),
        (info(9, 1, "Gray"), &[0xff, 0x80, 0], false),
        (info(1, 8, "RGB"), &[1, 2, 3], true),
        (info(1, 8, "CMYK"), &[1, 2, 3], false),
        (info(1, 16, "RGB"), &[1, 2, 3, 4, 5, 6], true),
        (info(1, 4, "RGB"), &[0x12, 0x30], true),
        (info(1, 4, "RGB"), &[0x12, 0x34], false),
    ];
    for (info, bytes, expected) in cases {
        for compressed in [false, true] {
            let mut objects = base.clone();
            if compressed {
                stream(
                    &mut objects,
                    9,
                    &format!("{info} /Filter /FlateDecode"),
                    &zlib(bytes),
                );
            } else {
                stream(&mut objects, 9, &info, bytes);
            }
            assert_eq!(
                accepts(SafePdfV1, &pdf_with(&objects, "")),
                expected,
                "{info} {bytes:?}"
            );
        }
    }
}

#[test]
fn inverted_character_range_with_empty_widths_is_refused() {
    let mut objs = objects(&jpeg(), &sfnt(false, None, false), false);
    assert!(accepts(SafePdfV1, &pdf_with(&objs, "")));
    objs[5] = b"<< /Type /Font /Subtype /TrueType /BaseFont /A \
        /FirstChar 65 /LastChar 64 /Widths [] /FontDescriptor 7 0 R >>"
        .to_vec();
    assert!(!accepts(SafePdfV1, &pdf_with(&objs, "")));
}
