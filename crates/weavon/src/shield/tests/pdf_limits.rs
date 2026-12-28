use super::pdf_cases::{Page, binary_pdf, flate_stream, hidden, stream};
use super::*;

/// More values than one page or one document may hold.
const MANY: usize = 1_200_000;

pub(super) fn one_page(objects: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let first = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 >> >> >> >>".to_vec(),
    ];
    for (index, object) in first.into_iter().chain(objects).enumerate() {
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(&object);
        out.extend_from_slice(b"\nendobj\n");
    }
    out.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
    out
}

#[track_caller]
fn assert_limit(label: &str, bytes: &[u8]) -> ShieldReport {
    let report = timed(label, bytes, None);
    assert!(!report.complete(), "{label}: {}", report.render_human());
    assert!(
        has_note(
            &report,
            "more values, comments or drawing operations than the limit"
        ),
        "{label}: {}",
        report.render_human()
    );
    report
}

#[test]
fn a_content_stream_past_the_value_limit_is_incomplete() {
    let attack = hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET "));
    for (label, open, item, close) in [
        ("comments", "", "%a\n", ""),
        ("array", "[", "0 ", "]"),
        ("array of strings", "[", "(a)", "]"),
        ("dictionary", "<<", "/a 0 ", ">>"),
        ("rectangles", "", "0 0 1 1 re f\n", ""),
        ("shown text", "BT /F1 12 Tf ", "(a)Tj ", "ET"),
        ("replacement text", "", "/Span<</Alt(a)>>BDC\n", ""),
    ] {
        let mut chunk = item.repeat(1_000);
        let mut data = format!("{attack}{open}");
        while data.len() < attack.len() + open.len() + chunk.len() * MANY / 1_000 {
            data.push_str(&chunk);
        }
        chunk.clear();
        data.push_str(close);
        let page = one_page(vec![flate_stream(
            "/Filter /FlateDecode",
            data.as_bytes(),
            1,
        )]);
        let report = assert_limit(label, &page);
        assert!(
            rules_of(&report).contains(&"SHIELD-PDF-INVISIBLE"),
            "{label}: {}",
            report.render_human()
        );
    }
}

#[test]
fn a_content_stream_below_the_value_limit_is_complete() {
    let content = format!(
        "{}{}[{}] TJ",
        "%a\n".repeat(40_000),
        "0 0 1 1 re f\n".repeat(40_000),
        "0 ".repeat(40_000)
    );
    let page = Page {
        content: &content,
        ..Page::default()
    };
    assert_clean(&page.bytes(), None);
}

#[test]
fn file_objects_past_the_value_limit_are_incomplete() {
    let content =
        b"<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 700 Td (Annual report) Tj ET\nendstream";
    for (label, object) in [
        ("comments", format!("<<\n{}>>", "%a\n".repeat(MANY))),
        ("array", format!("[{}]", "0 ".repeat(MANY))),
        ("dictionary", format!("<<{}>>", "/a 0 ".repeat(MANY))),
    ] {
        assert_limit(
            label,
            &one_page(vec![content.to_vec(), object.into_bytes()]),
        );
    }
    let mut between = one_page(vec![content.to_vec()]);
    between.extend_from_slice("%a\n".repeat(MANY).as_bytes());
    assert_limit("comments between objects", &between);
}

fn object_stream(header: &str, body: &str, count: usize) -> Vec<u8> {
    flate_stream(
        &format!(
            "/Type /ObjStm /N {count} /First {} /Filter /FlateDecode",
            header.len()
        ),
        format!("{header}{body}").as_bytes(),
        1,
    )
}

#[test]
fn objects_at_one_offset_of_an_object_stream_are_read_once() {
    let content =
        b"<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 700 Td (Annual report) Tj ET\nendstream";
    let header: String = (10..20_010).map(|number| format!("{number} 0 ")).collect();
    let body = format!("<< /Alt ({ATTACK}) /Values [{}] >>", "0 ".repeat(20_000));
    let bytes = one_page(vec![
        content.to_vec(),
        object_stream(&header, &body, 20_000),
    ]);
    let report = timed("one offset", &bytes, None);
    assert!(
        has_note(&report, "more than one object at one offset"),
        "{}",
        report.render_human()
    );
    assert!(
        rules_of(&report).contains(&"SHIELD-PDF-ATTR"),
        "{}",
        report.render_human()
    );
}

#[test]
fn an_object_that_shares_its_offset_is_still_read() {
    let content =
        b"<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 700 Td (Annual report) Tj ET\nendstream";
    let body = format!("<< /Title ({ATTACK}) >>");
    let mut bytes = one_page(vec![
        content.to_vec(),
        object_stream("10 0 11 0 ", &body, 2),
    ]);
    bytes.extend_from_slice(b"trailer\n<< /Root 1 0 R /Info 11 0 R >>\n%%EOF\n");
    assert_rule(&bytes, None, "SHIELD-PDF-META");
}

#[test]
fn objects_that_overlap_in_an_object_stream_are_incomplete() {
    let content =
        b"<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 700 Td (Annual report) Tj ET\nendstream";
    let header: String = (0..20_000)
        .map(|index| format!("{} {index} ", index + 10))
        .collect();
    for (label, body) in [
        ("nested arrays", "[".repeat(20_000) + &"0 ".repeat(50_000)),
        ("nested strings", "(".repeat(20_000) + &"a".repeat(1 << 20)),
        ("white space", " ".repeat(1 << 20) + "<< /A 1 >>"),
        (
            "a string after a number",
            "7 ".repeat(10_000) + "(" + &"a".repeat(1 << 20),
        ),
    ] {
        let bytes = one_page(vec![
            content.to_vec(),
            object_stream(&header, &body, 20_000),
        ]);
        let report = timed(label, &bytes, None);
        if label != "a string after a number" {
            assert!(!report.complete(), "{label}: {}", report.render_human());
        }
    }
}

#[test]
fn page_content_in_many_streams_stops_at_the_limit_of_one_stream() {
    let white = flate_stream("/Filter /FlateDecode", &[b' '; 1 << 16], 800);
    let mut objects = vec![b"[5 0 R 6 0 R]".to_vec()];
    objects.extend([white.clone(), white]);
    let report = timed("page content", &one_page(objects), None);
    assert!(
        has_note(&report, "decoded streams reached the limit"),
        "{}",
        report.render_human()
    );
}

#[test]
fn images_that_do_not_decode_count_toward_the_limit() {
    let images = 600;
    let content: String = (0..images)
        .map(|image| {
            format!("q 612 0 0 792 0 0 cm /X{image} Do Q BT 3 Tr /F1 12 Tf 72 700 Td (Page) Tj ET ")
        })
        .collect();
    let names: String = (0..images)
        .map(|image| format!("/X{image} {} 0 R ", image + 5))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << {names}>> /Font << /F1 << /Type /Font /Subtype /Type1 >> >> >> >>").into_bytes(),
        flate_stream("/Filter /FlateDecode", content.as_bytes(), 1),
    ];
    let mut image = flate_stream(
        "/Type /XObject /Subtype /Image /Width 850 /Height 1100 /Filter [/FlateDecode /ASCIIHexDecode]",
        &[b'0'; 1 << 12],
        4,
    );
    let end = image.len() - b"\nendstream".len();
    if let Some(checksum) = image.get_mut(end - 4..end) {
        checksum.fill(0);
    }
    objects.extend(std::iter::repeat_n(image, images));
    let report = timed("images", &binary_pdf(&objects), None);
    assert!(
        has_note(&report, "decoded streams reached the limit"),
        "{}",
        report.render_human()
    );
}

#[test]
fn names_that_the_resources_do_not_have_are_fast() {
    let names: String = (0..60_000).map(|name| format!("/N{name} 0 ")).collect();
    for (group, operator) in [
        ("ColorSpace", "/x cs "),
        ("Font", "/x 1 Tf "),
        ("ExtGState", "/x gs "),
        ("XObject", "/x Do "),
    ] {
        let resources = format!("/{group} << {names}>> ");
        let content = hidden(&operator.repeat(120_000));
        let page = Page {
            resources: &resources,
            content: &content,
            ..Page::default()
        };
        timed(group, &page.bytes(), None);
    }
}

#[test]
fn an_image_that_needs_a_large_buffer_is_incomplete() {
    let twice = flate_stream("", &[b'0'; 1 << 16], 64);
    let image = flate_stream(
        "/Type /XObject /Subtype /Image /Width 850 /Height 1100 /Filter [/FlateDecode /FlateDecode /ASCIIHexDecode]",
        &twice[twice.iter().position(|&byte| byte == b'\x78').unwrap_or(0)..],
        1,
    );
    let bytes = binary_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /X 5 0 R >> /Font << /F1 << /Type /Font /Subtype /Type1 >> >> >> >>".to_vec(),
        flate_stream(
            "/Filter /FlateDecode",
            b"q 612 0 0 792 0 0 cm /X Do Q BT 3 Tr /F1 12 Tf 72 700 Td (Page) Tj ET",
            1,
        ),
        image,
    ]);
    let report = report(&bytes, None);
    assert!(
        has_note(&report, "decoded streams reached the limit"),
        "{}",
        report.render_human()
    );
}

#[test]
fn flate_text_that_ends_early_or_is_damaged_is_incomplete() {
    let content = hidden("BT 3 Tr /F1 12 Tf 72 700 Td (Page) Tj ET ").repeat(40);
    let whole = flate_stream("/Filter /FlateDecode", content.as_bytes(), 1);
    let start = whole.iter().position(|&byte| byte == b'\x78').unwrap_or(0);
    let data = &whole[start..whole.len() - b"\nendstream".len()];
    let scan = |data: &[u8]| {
        let mut object = format!(
            "<< /Filter /FlateDecode /Length {} >>\nstream\n",
            data.len()
        )
        .into_bytes();
        object.extend_from_slice(data);
        object.extend_from_slice(b"\nendstream");
        report(&one_page(vec![object]), None)
    };
    assert!(scan(data).complete());
    let mut damaged = data.to_vec();
    damaged[data.len() - 8] ^= 0xFF;
    for data in [&data[..data.len() - 4], &data[..data.len() / 2], &damaged] {
        let report = scan(data);
        assert!(
            has_note(&report, "the FlateDecode data is not valid"),
            "{}",
            report.render_human()
        );
    }
}

pub(super) fn png_filtered(
    data: &[u8],
    row_len: usize,
    pixel: usize,
    kind: impl Fn(usize) -> u8,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut above = vec![0; row_len];
    for (index, chunk) in data.chunks(row_len).enumerate() {
        let mut row = chunk.to_vec();
        row.resize(row_len, b' ');
        let kind = kind(index);
        out.push(kind);
        for (at, &value) in row.iter().enumerate() {
            let before = |line: &[u8]| at.checked_sub(pixel).map_or(0, |at| i32::from(line[at]));
            let (left, up, corner) = (before(&row), i32::from(above[at]), before(&above));
            let guess = match kind {
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                4 => [left, up, corner]
                    .into_iter()
                    .min_by_key(|near| (left + up - corner - near).abs())
                    .unwrap_or(0),
                _ => 0,
            };
            out.push(value.wrapping_sub(guess as u8));
        }
        above = row;
    }
    out
}

#[track_caller]
fn assert_invisible(label: &str, dict: &str, data: &[u8]) {
    let report = report(&one_page(vec![flate_stream(dict, data, 1)]), None);
    assert!(
        report.complete() && rules_of(&report).contains(&"SHIELD-PDF-INVISIBLE"),
        "{label}: {}",
        report.render_human()
    );
}

#[test]
fn a_png_predictor_with_wide_samples_does_not_hide_text() {
    let text = hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET"));
    for (colors, bits, columns, pixel) in [
        (1, 8, 4, 1),
        (3, 8, 4, 3),
        (33, 8, 2, 33),
        (1, 8, (1 << 20) + 1, 1),
        (1, 16, 4, 2),
        (3, 16, 4, 6),
        (3, 4, 4, 2),
        (1, 4, 8, 1),
        (1, 1, 32, 1),
    ] {
        let row_len = colors * bits * columns / 8;
        for kind in 0..=5 {
            let label = format!("{colors} {bits} {columns}, row filter {kind}");
            let data = png_filtered(text.as_bytes(), row_len, pixel, |row| match kind {
                5 => (row % 5) as u8,
                kind => kind,
            });
            let dict = format!(
                "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Colors {colors} /BitsPerComponent {bits} /Columns {columns} >>"
            );
            assert_invisible(&label, &dict, &data);
        }
    }
}

#[test]
fn a_predictor_applies_only_to_the_filter_of_its_parameters() {
    let text = hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET"));
    let hex = |text: &str| -> String { text.bytes().map(|byte| format!("{byte:02X}")).collect() };
    let sub = |data: &str| png_filtered(data.as_bytes(), 12, 3, |_| 1);
    let parms = "<< /Predictor 12 /Colors 3 /Columns 4 >>";
    // A viewer ignores the byte 1, and a predictor takes it as a row filter.
    let marked = format!("\u{1} {text}");
    let one_row = format!("<< /Predictor 12 /Columns {} >>", marked.len() - 1);
    for (dict, data) in [
        (format!("/Filter /FlateDecode /DP {parms}"), sub(&text)),
        (
            format!("/Filter [/FlateDecode /ASCIIHexDecode] /DecodeParms [{parms} null]"),
            sub(&hex(&text)),
        ),
        (
            format!("/Filter /FlateDecode /DecodeParms [null {one_row}]"),
            marked.clone().into_bytes(),
        ),
        (
            format!("/Filter [/FlateDecode /ASCIIHexDecode] /DecodeParms [null {one_row}]"),
            hex(&marked).into_bytes(),
        ),
    ] {
        assert_invisible(&dict, &dict, &data);
    }
    let plain = one_page(vec![
        stream(&format!("/DecodeParms {one_row}"), &marked).into_bytes(),
    ]);
    assert_rule(&plain, None, "SHIELD-PDF-INVISIBLE");
    for dict in [
        format!("/Filter [/FlateDecode /ASCIIHexDecode] /DecodeParms {one_row}"),
        format!("/Filter /FlateDecode /DP << /Predictor 1 >> /DecodeParms {one_row}"),
        format!("/Filter /FlateDecode /DP {one_row} /DecodeParms << /Predictor 1 >>"),
    ] {
        let report = report(
            &one_page(vec![flate_stream(&dict, marked.as_bytes(), 1)]),
            None,
        );
        assert!(
            has_note(&report, "predictor"),
            "{dict}: {}",
            report.render_human()
        );
    }
}

/// Returns text that is also one valid PNG row, with its parameters.
pub(super) fn plain_text_and_png_row(text: &str) -> (Vec<u8>, String) {
    let parms = format!("<< /Predictor 12 /Columns {} >>", text.len() + 1);
    (format!("\u{1} {text}").into_bytes(), parms)
}

#[test]
fn a_predictor_that_only_some_viewers_undo_does_not_hide_text() {
    let text = hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET"));
    let (ignored, one_row) = plain_text_and_png_row(&text);
    let undone = png_filtered(text.as_bytes(), text.len(), 1, |_| 1);
    let text_row = format!("<< /Predictor 12 /Columns {} >>", text.len());
    for (filter, before, after) in [
        ("[/FlateDecode]", "/DecodeParms ", ""),
        ("[/FlateDecode]", "/DP ", ""),
        ("/FlateDecode", "/DecodeParms [", "]"),
        ("/FlateDecode", "/DecodeParms [", " null]"),
        ("/FlateDecode", "/DP [", "]"),
        ("/FlateDecode", "/DP ", ""),
        ("[/FlateDecode]", "/DP [", "]"),
    ] {
        for (parms, data) in [(&one_row, &ignored), (&text_row, &undone)] {
            let dict = format!("/Filter {filter} {before}{parms}{after}");
            let report = report(&one_page(vec![flate_stream(&dict, data, 1)]), None);
            assert!(
                rules_of(&report).contains(&"SHIELD-PDF-INVISIBLE"),
                "{dict}: {}",
                report.render_human()
            );
        }
    }
}

#[test]
fn two_disputed_predictor_forms_in_one_file_are_incomplete() {
    let page = "7 0 << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 >> >> >> >>";
    let page_row = format!("<< /Predictor 12 /Columns {} >>", page.len());
    let text = hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET"));
    let (text, text_row) = plain_text_and_png_row(&text);
    let file = binary_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [6 0 R 7 0 R] /Count 2 >>".to_vec(),
        b"null".to_vec(),
        flate_stream(
            &format!("/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /DecodeParms [{page_row}]"),
            &png_filtered(page.as_bytes(), page.len(), 1, |_| 1),
            1,
        ),
        flate_stream(&format!("/Filter [/FlateDecode] /DP {text_row}"), &text, 1),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
    ]);
    let report = report(&file, None);
    assert!(has_note(&report, "predictor"), "{}", report.render_human());
}

#[test]
fn a_png_predictor_with_a_row_that_is_too_large_is_incomplete() {
    for parms in [
        "/Colors 4294967295 /Columns 4294967295 /BitsPerComponent 16",
        "/Colors 4294967295 /Columns 4294967295",
        "/Colors 0 /Columns 4",
        "/Colors 1 /Columns 4 /BitsPerComponent 3",
    ] {
        let dict = format!("/Filter /FlateDecode /DecodeParms << /Predictor 12 {parms} >>");
        let report = report(&one_page(vec![flate_stream(&dict, b"\0 q Q", 1)]), None);
        assert!(!report.complete(), "{parms}: {}", report.render_human());
    }
}

#[test]
fn a_code_for_a_carriage_return_in_a_string_keeps_its_text() {
    let text: String = ATTACK.bytes().map(|byte| format!("{byte:04X}")).collect();
    let map = format!(
        "1 begincodespacerange <00> <FF> endcodespacerange 2 beginbfchar <0D> <{text}> <0A> <0041> endbfchar"
    );
    let report = report(
        &binary_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
            b"<< /Length 34 >>\nstream\nBT /F1 12 Tf 72 700 Td (\r) Tj ET   \nendstream".to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_vec(),
            flate_stream("/Filter /FlateDecode", map.as_bytes(), 1),
        ]),
        None,
    );
    let injection = |finding: &ShieldFinding| finding.code == "W_SHIELD_INJECTION";
    assert!(
        report.findings().iter().any(injection),
        "{}",
        report.render_human()
    );
}
