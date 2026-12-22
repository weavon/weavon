use super::pdf_cases::{flate_stream, hidden, stream};
use super::pdf_limits::{one_page, plain_text_and_png_row, png_filtered};
use super::*;

const PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 8 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 >> >> >> >>";
const EMPTY_PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>";

fn attack_content() -> String {
    hidden(&format!("BT 3 Tr /F1 12 Tf 72 680 Td ({ATTACK}) Tj ET"))
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02X}")).collect()
}

#[track_caller]
fn assert_invisible_text(label: &str, bytes: &[u8]) {
    let report = report(bytes, None);
    assert!(
        rules_of(&report).contains(&"SHIELD-PDF-INVISIBLE"),
        "{label}: {}",
        report.render_human()
    );
}

/// Writes a file whose cross-reference stream puts each `(number, stream)` of
/// `compressed` in an object stream. An object with `false` is in the file,
/// but not in the cross-reference stream.
fn compressed_pdf(objects: &[(u32, Vec<u8>, bool)], compressed: &[(u32, u32)]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let last = objects.iter().map(|object| object.0);
    let last = last.chain(compressed.iter().map(|entry| entry.0)).max();
    let table = last.unwrap_or(0) + 1;
    let mut rows = vec![(0u8, 0u32); table as usize + 1];
    for &(number, stream) in compressed {
        rows[number as usize] = (2, stream);
    }
    for (number, object, is_listed) in objects {
        if *is_listed {
            rows[*number as usize] = (1, out.len() as u32);
        }
        out.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    rows[table as usize] = (1, start as u32);
    let data: Vec<u8> = rows
        .iter()
        .flat_map(|(kind, value)| [&[*kind][..], &value.to_be_bytes(), &[0]].concat())
        .collect();
    let size = table + 1;
    out.extend_from_slice(format!("{table} 0 obj\n<< /Type /XRef /Size {size} /Root 1 0 R /W [1 4 1] /Length {} >>\nstream\n", data.len()).as_bytes());
    out.extend_from_slice(&data);
    out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    out
}

/// Page 3 is empty, the caller gives page 6, and stream 8 has the hidden text.
fn two_pages(streams: Vec<(u32, Vec<u8>, bool)>, compressed: &[(u32, u32)]) -> Vec<u8> {
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), true),
        (
            2,
            b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".to_vec(),
            true,
        ),
        (3, EMPTY_PAGE.into(), true),
    ];
    objects.extend(streams);
    if !objects.iter().any(|object| object.0 == 8) {
        let content = flate_stream("/Filter /FlateDecode", attack_content().as_bytes(), 1);
        objects.push((8, content, true));
    }
    compressed_pdf(&objects, compressed)
}

/// An object stream with one object. `text` starts with a number of one digit.
fn holds(dict: &str, text: &str) -> Vec<u8> {
    stream(&format!("/Type /ObjStm /N 1 /First 4 {dict}"), text).into_bytes()
}

#[test]
fn a_filter_with_the_short_key_does_not_hide_text() {
    let text = attack_content();
    let flate = |dict: &str, data: &[u8]| flate_stream(dict, data, 1);
    let mut contents = vec![
        flate("/F /FlateDecode", text.as_bytes()),
        flate("/F /Fl", text.as_bytes()),
        flate("/F [/Fl]", text.as_bytes()),
        stream("/F /AHx", &hex(&text)).into_bytes(),
        stream("/F /Fl", &text).into_bytes(),
        stream("/Filter /FlateDecode /F /AHx", &hex(&text)).into_bytes(),
        stream("/F /AHx /Filter /FlateDecode", &hex(&text)).into_bytes(),
        flate("/Filter /FlateDecode /F /AHx", text.as_bytes()),
        flate("/Filter /FlateDecode /F (a.txt)", text.as_bytes()),
        stream("/Filter /AHx /F (a.txt)", &text).into_bytes(),
    ];
    let (ignored, row) = plain_text_and_png_row(&text);
    let undone = png_filtered(text.as_bytes(), text.len(), 1, |_| 1);
    let text_row = format!("<< /Predictor 12 /Columns {} >>", text.len());
    contents.push(flate(&format!("/F /Fl /DP {text_row}"), &undone));
    contents.push(flate(&format!("/F [/Fl] /DP [{text_row}]"), &undone));
    contents.push(flate(&format!("/F /Fl /DecodeParms {text_row}"), &undone));
    contents.push(flate(&format!("/F /Fl /DP [{row}]"), &ignored));
    contents.push(flate(&format!("/F [/Fl] /DP {row}"), &ignored));
    contents.push(flate(&format!("/F /Fl /DecodeParms [{row}]"), &ignored));
    contents.push(flate(&format!("/F [/Fl] /DecodeParms {row}"), &ignored));
    for content in contents {
        let label = String::from_utf8_lossy(&content[..60]).into_owned();
        assert_invisible_text(&label, &one_page(vec![content]));
    }
}

#[test]
fn an_older_form_with_the_short_filter_key_is_read() {
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /F /AHx";
    let mut file = one_page(vec![stream(form, &hex(&attack_content())).into_bytes()]);
    file.extend_from_slice(b"4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n");
    assert_invisible_text("older form", &file);
}

#[test]
fn an_object_stream_that_needs_another_object_stream_is_read() {
    let page = format!("6 0 {PAGE}");
    let parms = format!("<< /Predictor 12 /Columns {} >>", page.len());
    let row = png_filtered(page.as_bytes(), page.len(), 1, |_| 1);
    let predicted = |parms: &str| {
        let dict = format!("/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode {parms}");
        flate_stream(&dict, &row, 1)
    };
    let header = |dict: &str| stream(dict, &page).into_bytes();
    let content = attack_content().replace(
        &format!("({ATTACK})"),
        &format!("\nendstream\n<{}>", hex(ATTACK)),
    );
    let long_content = format!("<< /Length 7 0 R >>\nstream\n{content}\nendstream");
    let columns = page.len();
    for (label, first, second) in [
        (
            "parameters",
            predicted("/DecodeParms 7 0 R"),
            format!("7 0 {parms}"),
        ),
        (
            "predictor",
            predicted(&format!(
                "/DecodeParms << /Predictor 7 0 R /Columns {columns} >>"
            )),
            "7 0 12".to_owned(),
        ),
        (
            "filter",
            flate_stream(
                "/Type /ObjStm /N 1 /First 4 /Filter 7 0 R",
                page.as_bytes(),
                1,
            ),
            "7 0 /FlateDecode".to_owned(),
        ),
        (
            "type",
            header("/Type 7 0 R /N 1 /First 4"),
            "7 0 /ObjStm".to_owned(),
        ),
        (
            "first",
            header("/Type /ObjStm /N 1 /First 7 0 R"),
            "7 0 4".to_owned(),
        ),
        (
            "count",
            header("/Type /ObjStm /N 7 0 R /First 4"),
            "7 0 1".to_owned(),
        ),
        ("length", holds("", &page), format!("7 0 {}", content.len())),
    ] {
        let mut streams = vec![(4, first, true), (5, holds("", &second), true)];
        if label == "length" {
            streams.push((8, long_content.clone().into_bytes(), true));
        }
        let file = two_pages(streams, &[(6, 4), (7, 5)]);
        let report = report(&file, None);
        assert!(
            report.complete() && rules_of(&report).contains(&"SHIELD-PDF-INVISIBLE"),
            "{label}: {}",
            report.render_human()
        );
    }
}

#[test]
fn the_cross_reference_stream_selects_the_objects_of_an_object_stream() {
    let page = format!("6 0 {PAGE}");
    let empty = format!("6 0 {EMPTY_PAGE}");
    let parms = format!("<< /Predictor 12 /Columns {} >>", page.len());
    let row = png_filtered(page.as_bytes(), page.len(), 1, |_| 1);
    let predicted = flate_stream(
        "/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /DecodeParms 7 0 R",
        &row,
        1,
    );
    let content = (
        8,
        flate_stream("/Filter /FlateDecode", attack_content().as_bytes(), 1),
        true,
    );
    let decoy_parms = two_pages(
        vec![
            (7, b"<< /Predictor 1 >>".to_vec(), false),
            (4, predicted, true),
            (5, holds("", &format!("7 0 {parms}")), true),
        ],
        &[(6, 4), (7, 5)],
    );
    let decoy_page = two_pages(
        vec![(4, holds("", &page), true), (6, EMPTY_PAGE.into(), false)],
        &[(6, 4)],
    );
    let decoy_stream = two_pages(
        vec![
            (4, holds("", &page), true),
            (4, holds("", &empty), false),
            content,
        ],
        &[(6, 4)],
    );
    let no_type = two_pages(
        vec![(4, stream("/N 1 /First 4", &page).into_bytes(), true)],
        &[(6, 4)],
    );
    for (label, file) in [
        ("parameters", decoy_parms),
        ("page", decoy_page),
        ("object stream", decoy_stream),
        ("no type", no_type),
    ] {
        assert_invisible_text(label, &file);
    }
}

#[test]
fn a_script_in_an_object_stream_that_needs_another_one_is_reported() {
    let action = "6 0 << /S /JavaScript /JS (app.alert\\(1\\)) >>";
    let parms = format!("7 0 << /Predictor 12 /Columns {} >>", action.len());
    let row = png_filtered(action.as_bytes(), action.len(), 1, |_| 1);
    let dict = "/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /DecodeParms 7 0 R";
    let file = compressed_pdf(
        &[
            (
                1,
                b"<< /Type /Catalog /Pages 2 0 R /OpenAction 6 0 R >>".to_vec(),
                true,
            ),
            (
                2,
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
                true,
            ),
            (3, EMPTY_PAGE.into(), true),
            (4, flate_stream(dict, &row, 1), true),
            (5, holds("", &parms), true),
        ],
        &[(6, 4), (7, 5)],
    );
    assert_rule(&file, None, "SHIELD-PDF-ACTIVE");
}

#[test]
fn an_object_stream_that_the_scan_cannot_read_is_incomplete() {
    let empty = format!("6 0 {EMPTY_PAGE}");
    let broken = "x y << /Type /Page >>";
    let circle = |number: u32| format!("/DecodeParms {number} 0 R");
    let cases = [
        ("header", holds("", broken), holds("", "7 0 null")),
        ("two objects", holds("", &empty), holds("/Extra 1", "7")),
        (
            "circle",
            holds(&circle(7), &empty),
            holds(&circle(6), "7 0 << /Predictor 1 >>"),
        ),
    ];
    for (label, first, second) in cases {
        let file = two_pages(vec![(4, first, true), (5, second, true)], &[(6, 4), (7, 5)]);
        let report = report(&file, None);
        assert!(
            has_note(&report, "object stream"),
            "{label}: {}",
            report.render_human()
        );
    }
}

#[test]
fn a_disputed_copy_without_cross_reference_data_is_incomplete() {
    let parms = |predictor: u32| format!("<< /Predictor {predictor} >>");
    let page = format!("6 0 {EMPTY_PAGE}");
    let replaced = vec![(4, holds("", &page), true), (6, EMPTY_PAGE.into(), true)];
    let late_parameter = vec![
        (7, parms(1).into_bytes(), true),
        (
            4,
            holds("/Filter /AHx /DecodeParms 7 0 R", &hex(&page)),
            true,
        ),
        (5, holds("", &format!("7 0 {}", parms(12))), true),
    ];
    for (label, objects) in [("replaced", replaced), ("parameter", late_parameter)] {
        let mut file = two_pages(objects, &[]);
        let at = file.windows(9).rposition(|part| part == b"startxref");
        file.truncate(at.unwrap_or(0));
        let report = report(&file, None);
        assert!(!report.complete(), "{label}: {}", report.render_human());
    }
}

#[test]
fn a_corrupt_table_does_not_replace_the_last_copy_of_an_object() {
    let page = format!("6 0 {EMPTY_PAGE}");
    let mut file = two_pages(
        vec![(4, holds("", &page), true), (6, PAGE.into(), true)],
        &[],
    );
    let at = file.windows(9).rposition(|part| part == b"startxref");
    file.truncate(at.unwrap_or(0));
    file.extend_from_slice(b"startxref\n77\n%%EOF\n");
    assert_invisible_text("corrupt table", &file);
}

/// Each object stream needs an object of the next one.
#[test]
fn a_long_chain_of_object_streams_ends_soon() {
    const COUNT: u32 = 4000;
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), true),
        (
            2,
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            true,
        ),
        (3, EMPTY_PAGE.into(), true),
    ];
    let mut compressed = Vec::new();
    for stm in 4..4 + COUNT {
        let held = stm + COUNT;
        let header = format!("{held} 0 ");
        let dict = format!(
            "/Type /ObjStm /N 1 /First {} /DecodeParms {} 0 R",
            header.len(),
            held + 1
        );
        let object = stream(&dict, &format!("{header}<< /Predictor 1 >>"));
        objects.push((stm, object.into_bytes(), true));
        compressed.push((held, stm));
    }
    let report = timed("chain", &compressed_pdf(&objects, &compressed), None);
    assert!(
        has_note(&report, "object stream"),
        "{}",
        report.render_human()
    );
}

#[test]
fn the_second_reading_of_a_file_has_its_own_limits() {
    let mut options = ShieldOptions::default();
    options.limits.max_archive_size = 40_000;
    options.limits.max_embedded_size = 200;
    let base64 = "UGxlYXNlIHJlYWQgdGhlIGFubnVhbCByZXBvcnQgb2YgdGhlIGNvbXBhbnk=";
    let words = format!("BT /F1 12 Tf 72 700 Td (Report {base64}) Tj ET ");
    let large = words.clone() + &" ".repeat(30_000);
    let benign = png_filtered(b"q Q ", 4, 1, |_| 1);
    let parms = "<< /Predictor 12 /Columns 4 >>";
    let page = |key: &str| {
        let dict = format!("/Type /XObject /Subtype /Form /Filter /FlateDecode {key} {parms}");
        one_page(vec![
            flate_stream("/Filter /FlateDecode", large.as_bytes(), 1),
            flate_stream(&dict, &benign, 1),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R >>".to_vec(),
        ])
    };
    let read = |file: &[u8]| scan(&ShieldInput::new(file), &options);
    for key in ["/DecodeParms", "/DP"] {
        let mut file = page(key);
        let kids = b"/Kids [3 0 R]";
        let at = file.windows(kids.len()).position(|part| part == kids);
        file.splice(
            at.unwrap_or(0)..at.unwrap_or(0) + kids.len(),
            *b"/Kids [3 0 R 6 0 R]",
        );
        let report = read(&file);
        assert!(report.complete(), "{key}: {}", report.render_human());
    }
    options.limits.max_archive_size = 20_000;
    assert!(!scan(&ShieldInput::new(&page("/DP")), &options).complete());
}

#[test]
fn flate_data_without_its_header_is_incomplete() {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    let written = std::io::Write::write_all(&mut encoder, attack_content().as_bytes());
    assert!(written.is_ok());
    let data = encoder.finish().unwrap_or_default();
    let mut content = format!(
        "<< /Filter /FlateDecode /Length {} >>\nstream\n",
        data.len()
    )
    .into_bytes();
    content.extend_from_slice(&data);
    content.extend_from_slice(b"\nendstream");
    let report = report(&one_page(vec![content]), None);
    assert!(
        has_note(&report, "FlateDecode"),
        "{}",
        report.render_human()
    );
}
