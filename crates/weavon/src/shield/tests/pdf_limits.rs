use super::pdf_cases::{Page, binary_pdf, flate_stream, hidden};
use super::*;

/// More values than one page or one document may hold.
const MANY: usize = 1_200_000;

fn one_page(objects: Vec<Vec<u8>>) -> Vec<u8> {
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
