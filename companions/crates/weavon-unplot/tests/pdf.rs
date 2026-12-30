use std::fmt::Write;
use weavon_unplot::*;

const GRID: &str = r#"
q 1 0 0 1 20 30 cm
0 G 0 0 300 300 re S
0 0 m 0 -5 l S 150 0 m 150 -5 l S 300 0 m 300 -5 l S
0 0 m -4 0 l S 0 150 m -4 150 l S 0 300 m -4 300 l S
BT /F1 10 Tf 1 0 0 1 -2.5 -15 Tm (0) Tj 150 0 Td (1) Tj 150 0 Td (2) Tj ET
BT /F1 10 Tf 1 0 0 1 -12 -3 Tm (0) Tj 0 150 TD [ (1) 0 (0) ] TJ 0 150 Td <3230> Tj ET
"#;
const LINE: &str = r#"
q 0 0 300 300 re W n 0 1 1 0 K [ 4 2 ] 0 d
0 75 m 150 225 l 300 150 l S Q Q
"#;
fn pdf(stream: &[u8], filter: &str) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 420] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        &format!("<< /Length {} {filter} >>", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ];
    for (i, dict) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n{dict}\n", i + 1).bytes());
        if i == 3 {
            bytes.extend(b"stream\n");
            bytes.extend(stream);
            bytes.extend(b"\nendstream\n")
        }
        bytes.extend(b"endobj\n")
    }
    let pos = bytes.len();
    let mut tail = String::from("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(tail, "{offset:010} 00000 n ").unwrap()
    }
    bytes.extend(
        format!("{tail}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{pos}\n%%EOF\n").bytes(),
    );
    bytes
}
fn check_line(bytes: &[u8]) {
    let outcome = unplot_pdf(bytes);
    assert!(
        matches!(outcome, UnplotOutcome::Extracted(_)),
        "{outcome:?}"
    );
    if let UnplotOutcome::Extracted(c) = outcome {
        assert_eq!(c.kind, ChartKind::Line);
        assert_eq!(c.frame, Rect::new(20., 30., 320., 330.));
        let s = &c.series[0];
        assert_eq!(s.dash, vec![4., 2.]);
        assert_eq!(s.color, [255, 0, 0]);
        assert_eq!(s.points[1].y.number().unwrap().value, 15.);
        assert_eq!(s.points[1].x.number().unwrap().value, 1.);
    }
}
#[test]
fn matplotlib_clipped_line() {
    let source = format!("{GRID}{LINE}");
    let bytes = pdf(source.as_bytes(), "");
    assert_eq!(parse_pdf(&bytes), parse_content(source.as_bytes()));
    check_line(&bytes)
}
#[test]
fn flate_dynamic_huffman() {
    let bytes = pdf(&COMPRESSED, "/Filter [/FlateDecode]");
    check_line(&bytes);
    assert_eq!(
        parse_pdf(&bytes),
        parse_content(format!("{GRID}{LINE}").as_bytes())
    );
    let mut damaged = COMPRESSED;
    damaged[10] ^= 32;
    assert!(parse_pdf(&pdf(&damaged, "/Filter /FlateDecode")).is_err())
}
#[test]
fn pgfplots_l_frame_and_cubic() {
    let src = GRID.replace("0 0 300 300 re S", "0 300 m 0 0 l 300 0 l S")
        + "0.1 0.2 0.4 RG 0 20 m 60 20 100 270 120 270 c 160 280 190 240 v 275 70 300 10 y S Q";
    let f = parse_pdf(&pdf(src.as_bytes(), "")).unwrap();
    let c = panels(&f).unwrap();
    assert_eq!(c[0].kind, ChartKind::Line);
    assert!(c[0].series[0].points.len() > 4)
}
#[test]
fn excel_style_bars_and_text() {
    let src = GRID.replace(
        "(0) Tj 150 0 Td (1) Tj 150 0 Td (2) Tj",
        "(A) Tj 150 0 Td (B) Tj 150 0 Td (C) Tj",
    ) + "0 0 1 rg 140 0 20 90 re f* 245 0 m 265 0 l 265 150 l 245 150 l h B* Q";
    let c = panels(&parse_pdf(&pdf(src.as_bytes(), "")).unwrap()).unwrap();
    assert_eq!(c[0].kind, ChartKind::Bar);
    assert_eq!(c[0].series[0].points[0].y.number().unwrap().value, 6.)
}
#[test]
fn ggplot_grid_aligned_ticks() {
    let src = GRID
        .replace(
            "0 0 300 300 re S",
            "0.9 G 0 0 m 300 0 l S 0 0 m 0 300 l S 0 300 m 300 300 l S 300 0 m 300 300 l S",
        )
        .replace("150 -5 l", "150 300 l")
        .replace("-4 150 l", "300 150 l")
        + "0 G 40 200 6 6 re B 160 110 6 6 re B Q";
    let c = panels(&parse_pdf(&pdf(src.as_bytes(), "")).unwrap()).unwrap();
    assert_eq!(c[0].kind, ChartKind::Scatter);
    assert_eq!(c[0].series[0].points.len(), 2)
}
#[test]
fn state_and_pdf_string_decoding() {
    let f = parse_content(
        br"q 2 0 0 2 10 10 cm 0 1 1 0 k 5 7 10 10 re F Q
        BT /F1 8 Tf 1 0 0 1 0 60 Tm [ (P\050) 10 (1\051) ] TJ 1 0 0 1 0 80 Tm <FEFF22120033> Tj ET",
    )
    .unwrap();
    assert_eq!(f.paths[0].bounds(), Some(Rect::new(20., 24., 40., 44.)));
    assert_eq!(f.paths[0].fill.unwrap().rgb().unwrap(), [255, 0, 0]);
    assert_eq!(f.text[0].text, "P(1)");
    assert_eq!(f.text[1].text, "−3")
}
#[test]
fn malformed_and_unsupported_inputs() {
    for s in [
        "Q",
        "q",
        "10 10 l S",
        "BT (bad",
        "[ 1 2",
        "0 0 m 20 10 l",
        "0 0 20 20 re W n Q",
        "1e999 1 m",
    ] {
        assert!(parse_content(s.as_bytes()).is_err(), "{s}")
    }
    assert_eq!(
        parse_content("q ".repeat(65).as_bytes()),
        Err(RefusalReason::BudgetExceeded)
    );
    assert!(parse_pdf(&pdf(b"abcd", "/Filter /DCTDecode")).is_err());
    assert_eq!(
        unplot(&parse_content(b"/Im1 Do").unwrap()),
        UnplotOutcome::Refused(RefusalReason::RasterOnly)
    );
}

const COMPRESSED: [u8; 194] = [
    120, 156, 117, 144, 61, 11, 2, 49, 12, 134, 247, 254, 138, 119, 212, 161, 154, 180, 87, 92,
    196, 65, 252, 0, 157, 142, 11, 56, 136, 147, 167, 131, 120, 194, 249, 255, 7, 155, 182, 39,
    114, 32, 37, 36, 121, 154, 188, 77, 99, 122, 48, 40, 30, 134, 35, 120, 194, 181, 51, 132, 125,
    66, 158, 178, 189, 111, 104, 140, 130, 46, 154, 13, 120, 162, 1, 135, 12, 212, 23, 164, 165,
    138, 212, 103, 84, 154, 108, 21, 157, 86, 80, 42, 79, 64, 131, 140, 180, 60, 33, 13, 180, 105,
    45, 152, 239, 24, 76, 144, 251, 119, 56, 235, 102, 1, 150, 3, 164, 195, 132, 166, 144, 71, 25,
    65, 90, 76, 120, 148, 187, 148, 111, 229, 143, 20, 59, 88, 255, 35, 148, 199, 146, 13, 206, 73,
    138, 18, 191, 64, 14, 195, 77, 139, 165, 119, 158, 86, 69, 213, 244, 227, 245, 156, 240, 74,
    210, 250, 196, 49, 202, 84, 112, 81, 128, 208, 198, 13, 44, 66, 89, 147, 115, 186, 20, 237, 24,
    62, 95, 163, 54, 31, 121, 19, 76, 212,
];

fn xobject(kind: &str, content: &str, inner: &str) -> Vec<u8> {
    format!("%PDF-1.7\n1 0 obj\n<< /Type /Page /Resources << /XObject << /Target 3 0 R >> >> /Contents 2 0 R >>\nendobj\n2 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n3 0 obj\n<< /Type /XObject /Subtype /{kind} /BBox [0 0 420 420] /Resources << /XObject << /Target 3 0 R >> >> /Length {} >>\nstream\n{inner}\nendstream\nendobj\n%%EOF\n",content.len(),inner.len()).into_bytes()
}
#[test]
fn embedded_image_and_recursive_form() {
    let image = xobject("Image", "/Target Do", "image");
    assert_eq!(
        unplot_pdf(&image),
        UnplotOutcome::Refused(RefusalReason::RasterOnly)
    );
    let circular = xobject("Form", "/Target Do", "/Target Do");
    assert_eq!(parse_pdf(&circular), Err(RefusalReason::BudgetExceeded));
}
#[test]
fn embedded_form_inherits_the_transform() {
    let form = xobject(
        "Form",
        "q 1 0 0 1 10 20 cm /Target Do Q",
        &format!("{GRID}{LINE}"),
    );
    let c = panels(&parse_pdf(&form).unwrap()).unwrap();
    assert_eq!(c[0].frame, Rect::new(30., 50., 330., 350.));
    let f = parse_pdf_form(&form, 3).unwrap();
    assert_eq!(
        panels(&f).unwrap()[0].frame,
        Rect::new(20., 30., 320., 330.)
    )
}
#[test]
fn two_content_streams() {
    let bytes = format!(
        "%PDF-1.5\n1 0 obj\n<< /Type/Page /Contents[2 0 R 3 0 R] >>\nendobj\n2 0 obj\n<< /Length {} >>\nstream\n{GRID}\nendstream\nendobj\n3 0 obj\n<< /Length {} >>\nstream\n{LINE}\nendstream\nendobj\n%%EOF\n",
        GRID.len(),
        LINE.len()
    );
    check_line(bytes.as_bytes())
}
#[test]
fn direct_pdf_stream_budget() {
    let bytes=b"%PDF-1.4\n1 0 obj\n<< /Type /Page /Contents 2 0 R >>\nendobj\n2 0 obj\n<< /Length 999999999 >>\nstream\nQ";
    assert_eq!(parse_pdf(bytes), Err(RefusalReason::InvalidPdf));
    let too_deep = format!("BT ({}a{}) Tj ET", "(".repeat(64), ")".repeat(64));
    assert_eq!(
        parse_content(too_deep.as_bytes()),
        Err(RefusalReason::BudgetExceeded)
    )
}

#[test]
fn misplaced_numeric_text_cannot_disappear_from_calibration() {
    let src = GRID
        .replace("0 150 TD", "0 165 TD")
        .replace("0 150 Td <3230>", "0 135 Td <3230>")
        + LINE;
    assert_eq!(
        unplot_pdf(&pdf(src.as_bytes(), "")),
        UnplotOutcome::Refused(RefusalReason::UncalibratedAxis)
    )
}

#[path = "pdf/review.rs"]
mod review;
