use super::*;
use RefusalReason::*;
use std::{env, fs, path::PathBuf};

fn refuse(result: Result<Figure, RefusalReason>, reason: RefusalReason, name: &str) {
    let reason_found = result.map(|f| f.paths.len());
    assert_eq!(reason_found, Err(reason));
    if let Some(dir) = env::var_os("UNPLOT_GRAPHS") {
        fs::write(
            PathBuf::from(dir).join(format!("refusal-{name}.json")),
            reason_found.unwrap_err().to_resolution_json(),
        )
        .unwrap();
    }
}

fn document(resources: &str, content: &str, extra: &str) -> Vec<u8> {
    format!("%PDF-1.7\n1 0 obj << /Type /Page /Parent 2 0 R /Resources << {resources} >> /Contents 3 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [1 0 R] /Count 1 /MediaBox [0 0 420 420] >> endobj\n3 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n{extra}\n%%EOF\n",content.len()).into_bytes()
}

#[test]
fn superscript_tick_calibrates_a_log_axis() {
    let mut content = GRID.split("0 0 m -4").next().unwrap().to_string();
    content
        .push_str("BT /F1 10 Tf 1 0 0 1 -2.5 -15 Tm (0) Tj 150 0 Td (1) Tj 150 0 Td (2) Tj ET\n");
    for i in 0..4 {
        let y = 100 * i;
        writeln!(content,"0 {y} m -4 {y} l S BT /F1 10 Tf 1 0 0 1 -18 {} Tm (10) Tj /F1 7 Tf 10 4 Td ({i}) Tj ET",y-3).unwrap();
    }
    content.push_str("1 0 0 RG 0 100 m 150 200 l 300 300 l S Q");
    let f = parse_pdf(&pdf(content.as_bytes(), "")).unwrap();
    let labels = f.text.iter().map(|s| s.text.as_str()).collect::<Vec<_>>();
    assert_eq!(&labels[3..], ["10^0", "10^1", "10^2", "10^3"]);
    let c = panels(&f).unwrap().remove(0);
    assert_eq!(c.y_axis.scale, Scale::Log10);
    assert_eq!(c.series[0].points[2].y.number().unwrap().value, 1000.);
    let json = c
        .to_number_graph_json(Source {
            id: "log.pdf",
            digest: &"a".repeat(64),
            page: 1,
            width: 420.,
            height: 420.,
        })
        .unwrap();
    if let Some(dir) = env::var_os("UNPLOT_GRAPHS") {
        fs::write(PathBuf::from(dir).join("superscripts.json"), json).unwrap();
    }
}

#[test]
fn separate_positioned_labels() {
    for jump in [
        "12 0 Td",
        "12 0 TD",
        "1 0 0 1 112 37 Tm",
        "/F2 10 Tf",
        "/F1 7 Tf",
    ] {
        let f = parse_content(
            format!("BT /F1 10 Tf 1 0 0 1 100 37 Tm (10) Tj {jump} (20) Tj ET").as_bytes(),
        )
        .unwrap();
        assert_eq!(
            f.text.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
            ["10", "20"],
            "{jump}"
        );
    }
}

#[test]
fn updated_contents_replace_previous_revisions() {
    let mut bytes = pdf(format!("{GRID}{LINE}").as_bytes(), "");
    let mut prev = bytes.windows(5).position(|w| w == b"xref\n").unwrap();
    for (id, y) in [(4, 150), (4, 300), (6, 0)] {
        let content = format!("{GRID}{}", LINE.replace("150 225", &format!("150 {y}")));
        let start = bytes.len();
        bytes.extend(
            format!(
                "{id} 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n",
                content.len()
            )
            .bytes(),
        );
        let off = bytes.len();
        bytes.extend(format!("xref\n{id} 1\n{start:010} 00000 n \ntrailer\n<< /Size 7 /Root 1 0 R /Prev {prev} >>\nstartxref\n{off}\n%%EOF\n").bytes());
        prev = off;
    }
    let c = panels(&parse_pdf(&bytes).unwrap()).unwrap().remove(0);
    assert_eq!(c.series[0].points[1].y.number().unwrap().value, 20.);
    let off = bytes.len();
    bytes.extend(format!("xref\n4 1\n0000000000 00001 f \ntrailer\n<< /Size 7 /Root 1 0 R /Prev {prev} >>\nstartxref\n{off}\n%%EOF\n").bytes());
    refuse(parse_pdf(&bytes), InvalidPdf, "freed");
}

#[test]
fn opacity_controls_paint() {
    let bytes = document(
        "/ExtGState << /GS0 << /Type /ExtGState /CA 0 /ca 0 >> >>",
        "q /GS0 gs 0 0 m 100 100 l S 1 2 3 4 re f Q 0 0 m 1 1 l S",
        "",
    );
    let f = parse_pdf(&bytes).unwrap();
    assert_eq!(f.paths.len(), 1);
    assert_eq!(f.paths[0].bounds(), Some(Rect::new(0., 0., 1., 1.)));
    refuse(parse_content(b"/Unknown gs"), UnsupportedPdf, "gs");
}

#[test]
fn unsupported_color_spaces() {
    for name in ["Separation", "ICCBased", "DeviceN"] {
        let b = document(
            &format!("/ColorSpace << /Ink [/{name} 5 0 R] >>"),
            "/Ink CS 1 SCN 0 0 m 20 20 l S",
            "",
        );
        refuse(parse_pdf(&b), UnsupportedPdf, "color-space");
    }
    let f = parse_content(b"/DeviceRGB CS 1 0 0 SCN 0 0 m 20 20 l S").unwrap();
    assert_eq!(f.paths[0].stroke, Some(Color::Rgb(1., 0., 0.)));
    assert!(parse_content(b"/DeviceRGB CS 1 SCN").is_err());
}

#[test]
fn inherited_page_rotation() {
    let b = String::from_utf8(document("", "10 20 m 30 40 l S", ""))
        .unwrap()
        .replace("/Type /Pages", "/Type /Pages /Rotate 90");
    let f = parse_pdf(b.as_bytes()).unwrap();
    assert_eq!(f.paths[0].bounds(), Some(Rect::new(20., 390., 40., 410.)));
    let page = b.replace("/Parent", "/Rotate 0 /Parent");
    assert_eq!(
        parse_pdf(page.as_bytes()).unwrap().paths[0].bounds(),
        Some(Rect::new(10., 20., 30., 40.))
    );
}

#[test]
fn unmapped_font_codes_are_unsupported() {
    for font in [
        "/Subtype /Type0 /Encoding /Identity-H /ToUnicode 6 0 R",
        "/Subtype /Type1 /ToUnicode 6 0 R",
        "/Subtype /Type1 /Encoding << /Differences [65 /zero] >>",
    ] {
        let b = document(
            "/Font << /F1 5 0 R >>",
            "BT /F1 10 Tf <00130014> Tj ET",
            &format!("5 0 obj << /Type /Font {font} >> endobj"),
        );
        refuse(parse_pdf(&b), UnsupportedPdf, "font");
    }
}

#[test]
fn winansi_euro() {
    let b = document(
        "/Font << /F1 5 0 R >>",
        "BT /F1 10 Tf <80313030> Tj ET",
        "5 0 obj << /Type /Font /Subtype /Type1 /Encoding /WinAnsiEncoding >> endobj",
    );
    assert_eq!(parse_pdf(&b).unwrap().text[0].text, "€100");
}

#[test]
fn font_and_form_share_a_resource_name() {
    let b = document(
        "/Font << /F1 5 0 R >> /XObject << /F1 6 0 R >>",
        "/F1 Do",
        "5 0 obj << /Type /Font /Subtype /Type1 >> endobj\n6 0 obj << /Type /XObject /Subtype /Form /BBox [0 0 30 30] /Length 15 >> stream\n0 0 m 20 20 l S\nendstream endobj",
    );
    let f = parse_pdf(&b).unwrap();
    assert_eq!(f.paths[0].bounds(), Some(Rect::new(0., 0., 20., 20.)));
}

#[test]
fn form_clip_applies_at_both_entry_points() {
    let bytes = xobject("Form", "/Target Do", "0 0 m 200 200 l S");
    let b = String::from_utf8(bytes)
        .unwrap()
        .replace("420 420", "100 100");
    for f in [parse_pdf_form(b.as_bytes(), 3), parse_pdf(b.as_bytes())] {
        assert_eq!(
            f.unwrap().paths[0].clip,
            Some(Rect::new(0., 0., 100., 100.))
        );
    }
}

#[test]
fn invalid_coordinates_cannot_disappear() {
    for s in [
        "1e308 1e308 m 1e308 1e308 l S",
        "2 0 0 2 0 0 cm 1e308 1e308 m 1e308 1e308 l S",
        "1e308 1e308 1e308 1e308 re f",
    ] {
        refuse(parse_content(s.as_bytes()), InvalidGeometry, "coordinates");
    }
}

#[test]
fn dash_requires_array() {
    refuse(
        parse_content(b"4 2 0 d 0 0 m 10 10 l S"),
        InvalidPdf,
        "dash",
    );
    assert!(parse_content(b"[] 0 d").is_ok());
}

#[test]
fn stream_requires_line_feed() {
    let b = document("", "0 0 m 1 1 l S", "");
    let src = String::from_utf8(b).unwrap();
    refuse(
        parse_pdf(src.replace("stream\n", "stream\r").as_bytes()),
        InvalidPdf,
        "stream",
    );
    assert!(parse_pdf(src.replace("stream\n", "stream\r\n").as_bytes()).is_ok());
}

#[test]
fn flate_accepts_one_trailing_line_feed() {
    let mut stream = COMPRESSED.to_vec();
    stream.push(b'\n');
    check_line(&pdf(&stream, "/Filter /FlateDecode"));
    stream.push(b'\n');
    refuse(
        parse_pdf(&pdf(&stream, "/Filter /FlateDecode")),
        InvalidPdf,
        "trailer",
    );
}

#[test]
fn pattern_is_unsupported() {
    refuse(
        parse_content(b"/Pattern cs /H1 scn"),
        UnsupportedPdf,
        "pattern",
    );
}

#[test]
fn unicode_requires_a_bom_or_font_map() {
    for code in ["0330", "2212", "0030"] {
        refuse(
            parse_content(format!("BT /F1 10 Tf <{code}> Tj ET").as_bytes()),
            UnsupportedPdf,
            "bom",
        );
    }
    assert_eq!(
        parse_content(b"BT /F1 10 Tf <FEFF0330> Tj ET")
            .unwrap()
            .text[0]
            .text,
        "\u{330}"
    );
}

#[test]
fn nested_clips_and_inherited_resources() {
    let outer = "1 0 0 1 20 30 cm /Inner Do";
    let inner = "0 0 m 200 200 l S BT /F1 8 Tf 110 110 Td (hidden) Tj ET";
    let b = document(
        "/XObject << /Outer 4 0 R /Inner 5 0 R >>",
        "/Outer Do",
        &format!(
            "4 0 obj << /Subtype /Form /BBox [0 0 100 100] /Length {} >> stream\n{outer}\nendstream endobj\n5 0 obj << /Subtype /Form /BBox [0 0 90 60] /Length {} >> stream\n{inner}\nendstream endobj",
            outer.len(),
            inner.len()
        ),
    );
    let f = parse_pdf(&b).unwrap();
    assert_eq!(f.paths[0].clip, Some(Rect::new(20., 30., 100., 90.)));
    assert!(f.text.is_empty());
}

#[test]
fn mapped_cid_zero_and_missing_codes() {
    let cmap = "begincmap 1 begincodespacerange <0000> <ffff> endcodespacerange 1 beginbfrange <0000> <0001> [<2212> <0032>] endbfrange endcmap";
    let build = |codes: &str| {
        document(
            "/Font << /F 4 0 R >>",
            &format!("BT /F 8 Tf <{codes}> Tj ET"),
            &format!(
                "4 0 obj << /Type /Font /Subtype /Type0 /Encoding /Identity-H /ToUnicode 5 0 R >> endobj\n5 0 obj << /Length {} >> stream\n{cmap}\nendstream endobj",
                cmap.len()
            ),
        )
    };
    assert_eq!(parse_pdf(&build("00000001")).unwrap().text[0].text, "−2");
    refuse(parse_pdf(&build("0002")), UnsupportedPdf, "unmapped");
}

#[test]
fn bad_cross_reference_chain() {
    let mut bytes = pdf(b"0 0 m 1 1 l S", "");
    let off = bytes.len();
    bytes.extend(format!("xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 6 /Root 1 0 R /Prev {off} >>\nstartxref\n{off}\n%%EOF\n").bytes());
    refuse(parse_pdf(&bytes), InvalidPdf, "cyclic");
}

#[test]
fn nested_dictionary_budget() {
    let nested = format!("{} /X 1 {}", "<< /K ".repeat(64), ">>".repeat(64));
    let bytes = document(&format!("/Data {nested}"), "", "");
    refuse(parse_pdf(&bytes), BudgetExceeded, "depth");
}
