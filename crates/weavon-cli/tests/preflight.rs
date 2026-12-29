//! Checks the coordinates, labels and pixels of page diagnostics.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

use flate2::read::ZlibDecoder;
use serde_json::Value;
use weavon_archive::zip::ArchiveWriter;
use weavon_vector::Rgba8;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("preflight-{name}-{}", std::process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .args(args)
            .output()?;
        assert!(output.status.success(), "{args:?} {output:?}");
        Ok(output.stdout)
    }

    fn pdf(&self, boxes: &str, streams: &[&str]) -> Result {
        use std::fmt::Write;
        let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned()];
        let mut kids = String::new();
        for index in 0..streams.len() {
            write!(kids, "{} 0 R ", 3 + 2 * index)?;
        }
        objects.push(format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} {boxes} /Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> /I << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique >> >> /ExtGState << /GS3 << /ca 0.3 /CA 0.3 >> >> >> >>",
            streams.len()
        ));
        for stream in streams {
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
                objects.len() + 2
            ));
            objects.push(format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            ));
        }
        let mut pdf = "%PDF-1.7\n".to_owned();
        let count = objects.len() + 1;
        let mut xref = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for (i, object) in objects.iter().enumerate() {
            writeln!(xref, "{:010} 00000 n ", pdf.len())?;
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1)?;
        }
        let start = pdf.len();
        write!(
            pdf,
            "{xref}trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        )?;
        fs::write(self.0.join("doc.pdf"), pdf)?;
        Ok(())
    }

    fn png(&self, path: &str) -> Result<Rgba8> {
        let png = fs::read(self.0.join(path))?;
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let width = u32::from_be_bytes(png[16..20].try_into()?);
        let height = u32::from_be_bytes(png[20..24].try_into()?);
        assert_eq!(&png[24..26], &[8, 6]);
        let mut idat = Vec::new();
        let mut rest = &png[8..];
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest[..4].try_into()?) as usize;
            if &rest[4..8] == b"IDAT" {
                idat.extend_from_slice(&rest[8..8 + len]);
            }
            rest = &rest[12 + len..];
        }
        let mut raw = Vec::new();
        ZlibDecoder::new(&idat[..]).read_to_end(&mut raw)?;
        let stride = 4 * width as usize;
        assert_eq!(raw.len(), (stride + 1) * height as usize);
        let mut data = Vec::new();
        for row in raw.chunks_exact(stride + 1) {
            assert_eq!(row[0], 4);
            for (x, &byte) in row[1..].iter().enumerate() {
                let n = data.len();
                let left = if x >= 4 { data[n - 4] } else { 0 };
                let up = if n >= stride { data[n - stride] } else { 0 };
                let corner = if x >= 4 && n >= stride {
                    data[n - stride - 4]
                } else {
                    0
                };
                data.push(byte.wrapping_add(weavon_vector::png::paeth_predictor(left, up, corner)));
            }
        }
        Ok(Rgba8 {
            width,
            height,
            data,
        })
    }

    fn sidecar(&self, name: &str) -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(
            self.0.join(format!("{name}.json")),
        )?)?)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn finding<'a>(json: &'a Value, code: &str) -> Result<&'a Value> {
    json.as_array()
        .ok_or("report")?
        .iter()
        .find(|item| item["code"] == code)
        .ok_or_else(|| format!("{code} missing in {json}").into())
}

const MEDIA: &str = "/MediaBox [0 0 120 80]";

#[test]
fn alias_preflight() -> Result {
    let work = Work::new("alias")?;
    work.pdf(MEDIA, &[""])?;
    for flag in [vec![], vec!["--json"]] {
        let mut args = vec!["check", "--preflight", "doc.pdf"];
        args.extend(&flag);
        let report = work.run(&args)?;
        assert!(!report.is_empty());
        assert_eq!(
            report,
            work.run(&[&["preflight", "doc.pdf"][..], &flag].concat())?
        );
    }
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .args(["preflight", "doc.pdf", "--json", "--fail-on=warning"])
        .output()?;
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        output.stdout,
        work.run(&["preflight", "doc.pdf", "--json"])?
    );
    let help = String::from_utf8(work.run(&["help", "checking"])?)?;
    assert!(help.lines().any(|s| s.starts_with("    check ")));
    assert!(help.contains("    check preflight "));
    assert!(!help.contains("    preflight "));
    Ok(())
}

#[test]
fn preflight_rejects_other_check_modes() -> Result {
    let work = Work::new("modes")?;
    work.pdf(MEDIA, &[""])?;
    for (args, message) in [
        (
            &["--evidence", "b.zip", "doc.pdf"][..],
            "without --checks or --evidence",
        ),
        (&["--evidence", "b.zip"], "Give FILE with --evidence"),
        (
            &["--checks", "pdf", "doc.pdf"],
            "without --checks or --evidence",
        ),
        (&["--signatures", "doc.pdf"], "without another check"),
        (&["--overlay", "out", "doc.pdf"], "need --preflight"),
        (&["--contact-sheet", "doc.pdf"], "need --preflight"),
    ] {
        let mut full = vec!["check"];
        if message.starts_with("without") || args.first() == Some(&"--evidence") {
            full.push("--preflight");
        }
        full.extend(args);
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(&full)
            .output()?;
        assert_eq!(output.status.code(), Some(6), "{full:?} {output:?}");
        assert!(
            String::from_utf8(output.stderr)?.contains(message),
            "{full:?}"
        );
    }
    assert!(!work.0.join("b.zip").exists());
    assert!(!work.0.join("out").exists());
    Ok(())
}

#[test]
fn page_defects() -> Result {
    let work = Work::new("items")?;
    for (stream, code) in [
        (
            "BT /F 12 Tf 20 30 Td (Hello) Tj -1 0 Td (Hello) Tj ET",
            "W_LAYOUT_OVERLAP",
        ),
        ("BT /F 12 Tf 112 30 Td (Hello) Tj ET", "W_LAYOUT_CLIPPED"),
        ("BT /F 12 Tf -100 30 Td (Hello) Tj ET", "W_LAYOUT_CLIPPED"),
        ("BT /F 2 Tf 20 30 Td (Hello) Tj ET", "W_LAYOUT_TINY_FONT"),
        ("BT /F 0 Tf 20 30 Td (Hello) Tj ET", "W_LAYOUT_TINY_FONT"),
        (
            "BT /Missing 12 Tf 20 30 Td (Hello) Tj ET",
            "W_PDF_FONT_UNAVAILABLE",
        ),
        ("q 10 0 0 10 12 16 cm /Missing Do Q", "W_PDF_IMAGE_FALLBACK"),
        ("", "W_LAYOUT_BLANK_PAGE"),
        ("1 g 0 0 120 80 re f", "W_LAYOUT_BLANK_PAGE"),
    ] {
        work.pdf(MEDIA, &[stream])?;
        let report = serde_json::from_slice(&work.run(&["preflight", "doc.pdf", "--json"])?)?;
        let item = finding(&report, code)?;
        assert_eq!(item["page"], 1);
        assert_eq!(item["severity"], "warning");
        assert_eq!(item["bbox_pt"].as_array().ok_or("points")?.len(), 4);
        assert_eq!(item["bbox_px"].as_array().ok_or("pixels")?.len(), 4);
        assert!(!item["message"].as_str().ok_or("message")?.is_empty());
        assert!(!item["address"].as_str().ok_or("address")?.is_empty());
    }
    work.pdf(MEDIA, &["BT /F 11 Tf 10 20 Td (Hello) Tj ET"])?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "doc.pdf", "--json"])?)?;
    assert_eq!(report, serde_json::json!([]));
    let bytes = fs::read_to_string(work.0.join("doc.pdf"))?.replace("/Helvetica", "/NoSuchFnt");
    fs::write(work.0.join("external.pdf"), bytes)?;
    let report = serde_json::from_slice(&work.run(&["preflight", "external.pdf", "--json"])?)?;
    finding(&report, "W_PDF_FONT_UNAVAILABLE")?;
    Ok(())
}

#[test]
fn inline_styles_and_kerning() -> Result {
    let work = Work::new("styles")?;
    let text = "The first paragraph includes **bold**, *italic*, and ordinary text. It uses a [link](https://example.org) and a list. ";
    fs::write(
        work.0.join("style.md"),
        format!("{}\n\nA `code`, test.\n", text.repeat(7)),
    )?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "style.md", "--json"])?)?;
    assert_eq!(report, serde_json::json!([]));
    Ok(())
}

fn border(image: &Rgba8, [x, y, w, h]: [u32; 4], rgb: [u8; 4]) {
    for dx in 0..w {
        for row in [y, y + h - 1] {
            assert_eq!(image.pixel(x + dx, row), Some(rgb));
        }
    }
    for dy in 0..h {
        for col in [x, x + w - 1] {
            assert_eq!(image.pixel(col, y + dy), Some(rgb));
        }
    }
}

#[test]
fn overlay_100_planted_pdfs() -> Result {
    let work = Work::new("planted")?;
    let mut worst = 0;
    for i in 0..100u32 {
        let (w, h) = (90 + i, 80 + i % 23);
        let (left, bottom) = (i % 11, 2 + i % 7);
        let y = 10 + i % 17;
        let (a, b) = (12 + i % 6, 9 + i % 4);
        let turn = i % 4;
        let clip = (i / 4) % 2 == 0;
        let x = if clip { w - a } else { 8 + i % 20 };
        let boxes = format!(
            "/MediaBox [0 0 {} {}] /CropBox [{left} {bottom} {} {}] /Rotate {}",
            w + 24,
            h + 20,
            w + left,
            h + bottom,
            turn * 90
        );
        let (u, v) = (x + left, y + bottom);
        let (stream, code, width) = if clip {
            (
                format!("{u} {v} {} {b} re f", a + 5),
                "W_LAYOUT_CLIPPED",
                a + 5,
            )
        } else {
            let first = format!("{} {v} {} {} re f", u - 3, a + 3, b + 4);
            (
                format!("{first} {u} {} {} {} re f", v - 2, a + 5, b + 2),
                "W_LAYOUT_OVERLAP",
                a,
            )
        };
        work.pdf(&boxes, &[&stream])?;
        let png = format!("out-{i}.png");
        let report: Value = serde_json::from_slice(&work.run(&[
            "check",
            "--preflight",
            "doc.pdf",
            "--json",
            "--overlay",
            &png,
        ])?)?;
        assert_eq!(report, work.sidecar(&png)?);
        let item = finding(&report, code)?;
        let points: [f32; 4] = serde_json::from_value(item["bbox_pt"].clone())?;
        assert_eq!(points, [u, v, width, b].map(|n| n as f32));
        let actual: [u32; 4] = serde_json::from_value(item["bbox_px"].clone())?;
        let expected = match turn {
            0 => [x, h - y - b, a, b],
            1 => [y, x, b, a],
            2 => [w - x - a, y, a, b],
            _ => [h - y - b, w - x - a, b, a],
        };
        for (got, points) in actual.into_iter().zip(expected) {
            worst = worst.max(got.abs_diff(points * 2));
            assert!(worst <= 2, "case {i} got {actual:?} for {expected:?} pt");
        }
        let image = work.png(&png)?;
        border(&image, actual, [255, 0, 0, 255]);
        let label = image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] == 255 && p[1] > 0 && p[1] < 255);
        assert!(label, "case {i} has no red text");
    }
    println!("100/100 PDF boxes. Maximum coordinate error {worst} px. All four borders red.");
    Ok(())
}

#[test]
fn contact_sheet() -> Result {
    let work = Work::new("sheet")?;
    let rect = "10 10 30 20 re f";
    work.pdf(MEDIA, &[rect, &format!("{rect} {rect}"), rect])?;
    work.run(&["doc.pdf", "-o", "tiles.png", "--contact-sheet", "--overlay"])?;
    let image = work.png("tiles.png")?;
    assert_eq!((image.width, image.height), (480, 320));
    for (x, y) in [(40, 120), (280, 120), (40, 280)] {
        assert_eq!(image.pixel(x, y), Some([0, 0, 0, 255]));
    }
    let json = work.sidecar("tiles.png")?;
    let hit = finding(&json, "W_LAYOUT_OVERLAP")?;
    assert_eq!(hit["page"], 2);
    assert_eq!(hit["bbox_px"], serde_json::json!([260, 100, 60, 40]));
    border(&image, [260, 100, 60, 40], [255, 0, 0, 255]);
    work.run(&["doc.pdf", "-o", "plain.png", "--contact-sheet"])?;
    assert_eq!(work.png("plain.png")?.pixel(260, 100), Some([0, 0, 0, 255]));
    assert!(!work.0.join("plain.png.json").exists());
    Ok(())
}

#[test]
fn layout_unsupported() -> Result {
    let work = Work::new("docx")?;
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("_rels/.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#)?;
    zip.write_deflated("word/document.xml",br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body><w:p><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:r><w:pict><v:shape style="position:absolute;width:80pt;height:24pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>Floating</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p></w:body></w:document>"#)?;
    fs::write(work.0.join("box.docx"), zip.finish()?)?;
    let report: Value = serde_json::from_slice(&work.run(&[
        "preflight",
        "box.docx",
        "--json",
        "--overlay",
        "marked",
    ])?)?;
    let hit = finding(&report, "W_LAYOUT_UNSUPPORTED")?;
    assert!(
        hit["address"]
            .as_str()
            .ok_or("address")?
            .contains("txbxContent")
    );
    let boxed = work.sidecar("marked/page-1.png")?;
    assert_eq!(hit, finding(&boxed, "W_LAYOUT_UNSUPPORTED")?);
    let rect: [u32; 4] = serde_json::from_value(hit["bbox_px"].clone())?;
    assert!(rect[2] > 8 && rect[2] < 300 && rect[3] > 4);
    let image = work.png("marked/page-1.png")?;
    border(&image, rect, [128, 128, 128, 255]);
    let [x, y, w, h] = rect;
    assert!((y + 1..y + h - 1).any(|row| {
        (x + 1..x + w - 1).any(|col| image.pixel(col, row).is_some_and(|px| px[0] < 100))
    }));
    work.run(&["box.docx", "-o", "converted.png", "--overlay"])?;
    assert_eq!(work.sidecar("converted.png")?, report);
    border(&work.png("converted.png")?, rect, [128, 128, 128, 255]);
    Ok(())
}

fn word(body: &str) -> Result<Vec<u8>> {
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("_rels/.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#)?;
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    zip.write_deflated("word/document.xml", document.as_bytes())?;
    Ok(zip.finish()?)
}

fn layout_messages(work: &Work, file: &str) -> Result<Vec<String>> {
    let audit: Value =
        serde_json::from_slice(&work.run(&["check", "--checks", "audit", "--json", file])?)?;
    let events = audit["audit"]["events"].as_array().ok_or("events")?;
    Ok(events
        .iter()
        .filter(|event| event["code"] == "W_LAYOUT_UNSUPPORTED")
        .map(|event| event["message"].as_str().unwrap_or_default().to_owned())
        .collect())
}

#[test]
fn word_columns_and_frames_that_the_pdf_cannot_hold() -> Result {
    let work = Work::new("columns")?;
    let frame = r#"<w:p><w:pPr><w:framePr w:w="2000" w:h="1000" w:hAnchor="page" w:vAnchor="page" w:x="5000" w:y="3000"/></w:pPr><w:r><w:t>Framed text.</w:t></w:r></w:p>"#;
    let columns = r#"<w:sectPr><w:cols w:num="3" w:space="720"/></w:sectPr>"#;
    let body = format!("<w:p><w:r><w:t>Column text.</w:t></w:r></w:p>{frame}{columns}");
    fs::write(work.0.join("layout.docx"), word(&body)?)?;
    let messages = layout_messages(&work, "layout.docx")?;
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("frame")), "{messages:?}");
    assert!(
        messages.iter().any(|m| m.contains("3 columns")),
        "{messages:?}"
    );

    let report: Value =
        serde_json::from_slice(&work.run(&["check", "--preflight", "--json", "layout.docx"])?)?;
    let findings: Vec<&Value> = report
        .as_array()
        .ok_or("report")?
        .iter()
        .filter(|item| item["code"] == "W_LAYOUT_UNSUPPORTED")
        .collect();
    assert_eq!(findings.len(), 2, "{report}");
    assert!(
        findings
            .iter()
            .any(|f| f["address"].as_str().is_some_and(|a| a.contains("framePr"))),
        "{report}"
    );

    let section = r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>One column.</w:t></w:r></w:p><w:p><w:r><w:t>Two columns.</w:t></w:r></w:p><w:sectPr><w:cols w:num="2"/></w:sectPr>"#;
    fs::write(work.0.join("sections.docx"), word(section)?)?;
    let messages = layout_messages(&work, "sections.docx")?;
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("2 columns"), "{messages:?}");

    let kept = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="2"/></w:pPr><w:r><w:t>D</w:t></w:r></w:p><w:p><w:r><w:t>rop cap text.</w:t></w:r></w:p><w:sectPr><w:cols w:num="2"/></w:sectPr>"#;
    fs::write(work.0.join("kept.docx"), word(kept)?)?;
    assert_eq!(layout_messages(&work, "kept.docx")?, Vec::<String>::new());
    Ok(())
}

#[test]
fn document_images() -> Result {
    let work = Work::new("images")?;
    let input = work.0.join("image.md");
    fs::write(&input, "![diagram](missing.png)\n")?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "image.md", "--json"])?)?;
    let missing = finding(&report, "W_PDF_IMAGE_FALLBACK")?;
    assert_eq!(missing["address"], "missing.png");
    let [_, _, w, h]: [u32; 4] = serde_json::from_value(missing["bbox_px"].clone())?;
    assert!(w > 20 && w < 300 && h > 4 && h < 80, "{report}");

    let image = Rgba8 {
        width: 24,
        height: 12,
        data: [12, 34, 56, 255].repeat(24 * 12),
    };
    fs::write(work.0.join("image.png"), weavon_vector::encode_png(&image)?)?;
    fs::write(&input, "![diagram](image.png)\n")?;
    work.run(&["image.md", "-o", "page.png", "--overlay"])?;
    let report = work.sidecar("page.png")?;
    assert_eq!(report, serde_json::json!([]));
    let rendered = work.png("page.png")?;
    assert!(
        rendered
            .data
            .as_chunks::<4>()
            .0
            .contains(&[12, 34, 56, 255])
    );
    Ok(())
}

#[test]
fn separate_pages_and_sheet_offsets() -> Result {
    let work = Work::new("pages")?;
    work.pdf(MEDIA, &["", "95 5 50 20 re f"])?;
    let all: Value = serde_json::from_slice(&work.run(&[
        "preflight",
        "doc.pdf",
        "--json",
        "--overlay",
        "files.png",
    ])?)?;
    let second = work.sidecar("files-2.png")?;
    assert_eq!(all[0], work.sidecar("files.png")?[0]);
    assert_eq!(all[1], second[0]);
    assert_eq!(second[0]["bbox_px"], serde_json::json!([190, 110, 50, 40]));
    border(
        &work.png("files-2.png")?,
        [190, 110, 50, 40],
        [255, 0, 0, 255],
    );
    let sheet: Value = serde_json::from_slice(&work.run(&[
        "preflight",
        "doc.pdf",
        "--json",
        "--overlay",
        "tiles",
        "--contact-sheet",
    ])?)?;
    assert_eq!(sheet, work.sidecar("tiles/contact-sheet.png")?);
    let clipped = finding(&sheet, "W_LAYOUT_CLIPPED")?;
    assert_eq!(clipped["bbox_px"], serde_json::json!([430, 110, 50, 40]));
    border(
        &work.png("tiles/contact-sheet.png")?,
        [430, 110, 50, 40],
        [255, 0, 0, 255],
    );
    Ok(())
}

#[test]
fn a_box_with_its_own_border_is_not_an_overlap() -> Result {
    let work = Work::new("bordered")?;
    fs::write(
        work.0.join("table.md"),
        "# T\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    )?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "table.md", "--json"])?)?;
    assert_eq!(report, serde_json::json!([]));

    let fill = "0.9 g 10 10 30 20 re f";
    work.pdf(MEDIA, &[&format!("{fill} 0 G 10 10 30 20 re S")])?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "doc.pdf", "--json"])?)?;
    assert_eq!(report, serde_json::json!([]));
    work.pdf(MEDIA, &[&format!("{fill} 0 g 10 10 30 20 re f")])?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "doc.pdf", "--json"])?)?;
    finding(&report, "W_LAYOUT_OVERLAP")?;
    Ok(())
}

#[test]
fn contact_sheet_of_50_letter_pages() -> Result {
    let work = Work::new("sheet-50")?;
    let rect = "10 10 30 20 re f";
    let mut streams = vec![rect.to_owned(); 49];
    streams.push(format!("{rect} {rect}"));
    let streams: Vec<&str> = streams.iter().map(String::as_str).collect();
    work.pdf("/MediaBox [0 0 612 792]", &streams)?;
    let report: Value = serde_json::from_slice(&work.run(&[
        "check",
        "--preflight",
        "doc.pdf",
        "--json",
        "--overlay",
        "sheet.png",
        "--contact-sheet",
    ])?)?;
    let image = work.png("sheet.png")?;
    assert_eq!((image.width, image.height), (8 * 612, 7 * 792));
    let hit = finding(&report, "W_LAYOUT_OVERLAP")?;
    assert_eq!(hit["page"], 50);
    let rect: [u32; 4] = serde_json::from_value(hit["bbox_px"].clone())?;
    assert_eq!(rect, [612 + 10, 6 * 792 + 762, 30, 20]);
    border(&image, rect, [255, 0, 0, 255]);
    Ok(())
}

#[test]
fn contact_sheet_fits_the_largest_page() -> Result {
    let work = Work::new("sheet-sizes")?;
    let rect = "10 10 30 20 re f";
    for (small, large) in [(1, 4), (4, 1)] {
        work.pdf("/MediaBox [0 0 2000 2000]", &[rect; 5])?;
        let path = work.0.join("doc.pdf");
        let mut pdf = fs::read_to_string(&path)?;
        let pages = if small == 1 { 0..1 } else { 0..4 };
        for index in pages {
            let page = format!("/Contents {} 0 R >>", 4 + 2 * index);
            pdf = pdf.replace(
                &page,
                &format!("/Contents {} 0 R /MediaBox [0 0 50 50] >>", 4 + 2 * index),
            );
        }
        fs::write(&path, pdf)?;
        work.run(&["doc.pdf", "-o", "sheet.png", "--contact-sheet"])?;
        let image = work.png("sheet.png")?;
        let pixels = u64::from(image.width) * u64::from(image.height);
        assert!(pixels <= 64 << 20, "{small} {large}: {pixels}");
        assert_eq!(image.width * 2, image.height * 3, "{small} {large}");
    }
    Ok(())
}

#[test]
fn overlay_refuses_a_file_name_that_is_not_png() -> Result {
    let work = Work::new("overlay-ext")?;
    work.pdf(MEDIA, &[""])?;
    for args in [
        &["--overlay", "out.jpg"][..],
        &["--contact-sheet", "--overlay", "sheet.jpg"],
    ] {
        let mut full = vec!["check", "--preflight"];
        full.extend(args);
        full.push("doc.pdf");
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(&full)
            .output()?;
        assert_eq!(output.status.code(), Some(6), "{full:?} {output:?}");
        let path = args.last().copied().unwrap_or_default();
        assert!(String::from_utf8(output.stderr)?.contains(path), "{full:?}");
        assert!(!work.0.join(path).exists(), "{full:?}");
    }
    fs::create_dir(work.0.join("run.d"))?;
    work.run(&["check", "--preflight", "--overlay", "run.d", "doc.pdf"])?;
    assert!(work.0.join("run.d/page-1.png").is_file());
    Ok(())
}

#[test]
fn preflight_names_a_pdf_with_no_pages_or_no_page_area() -> Result {
    let work = Work::new("empty-pages")?;
    for (boxes, streams, args, message) in [
        (MEDIA, &[][..], &[][..], "no pages"),
        (MEDIA, &[], &["--overlay", "out"], "no pages"),
        (
            MEDIA,
            &[],
            &["--contact-sheet", "--overlay", "s.png"],
            "no pages",
        ),
        (
            "/MediaBox [0 0 0 0]",
            &[""],
            &["--overlay", "out"],
            "no area",
        ),
        (
            "/MediaBox [0 0 0 0]",
            &[""],
            &["--contact-sheet", "--overlay", "s.png"],
            "no area",
        ),
    ] {
        work.pdf(boxes, streams)?;
        let mut full = vec!["check", "--preflight"];
        full.extend(args);
        full.push("doc.pdf");
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(&full)
            .output()?;
        let stderr = String::from_utf8(output.stderr)?;
        assert_eq!(output.status.code(), Some(2), "{full:?} {stderr}");
        assert!(stderr.contains(message), "{full:?} {stderr}");
        assert!(!stderr.contains("size limit"), "{full:?} {stderr}");
    }
    Ok(())
}

#[test]
fn preflight_writes_no_page_when_a_later_page_has_no_area() -> Result {
    let work = Work::new("later-page-area")?;
    work.pdf(MEDIA, &["", ""])?;
    let path = work.0.join("doc.pdf");
    let pdf = fs::read_to_string(&path)?.replace(
        "/Contents 6 0 R >>",
        "/Contents 6 0 R /MediaBox [0 0 0 0] >>",
    );
    fs::write(&path, pdf)?;
    fs::create_dir(work.0.join("kept"))?;
    fs::write(work.0.join("kept/out.png"), "old")?;
    for args in [
        &["check", "--preflight", "--overlay", "new/sub", "doc.pdf"][..],
        &["doc.pdf", "-o", "new/sub/out.png"],
        &["doc.pdf", "-o", "kept/out.png"],
        &["check", "--preflight", "--overlay", "kept", "doc.pdf"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .args(args)
            .output()?;
        let stderr = String::from_utf8(output.stderr)?;
        assert_eq!(
            output.status.code(),
            Some(if args[0] == "check" { 2 } else { 43 }),
            "{args:?} {stderr}"
        );
        assert!(stderr.contains("Page 2 has no area"), "{args:?} {stderr}");
        assert!(!work.0.join("new").exists(), "{args:?}");
        let kept: Vec<_> = fs::read_dir(work.0.join("kept"))?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<std::io::Result<_>>()?;
        assert_eq!(kept, ["out.png"], "{args:?}");
        assert_eq!(fs::read(work.0.join("kept/out.png"))?, b"old", "{args:?}");
    }
    Ok(())
}

#[test]
fn formula_ink_is_clear_until_a_label_covers_it() -> Result {
    let work = Work::new("formula")?;
    fs::write(
        work.0.join("math.md"),
        r#"---
title: T
---

$$E=\frac{mc^2}{\sqrt{1-v^2}}$$

Text $x_i^2$ and $\sum_{i=1}^n x_i$.
"#,
    )?;
    work.run(&["math.md", "-o", "math.pdf"])?;
    let report: Value = serde_json::from_slice(&work.run(&["preflight", "math.pdf", "--json"])?)?;
    assert_eq!(report, serde_json::json!([]));
    #[cfg(feature = "pdf-edit")]
    {
        work.run(&[
            "pdf",
            "stamp",
            "math.pdf",
            "--text",
            "LABEL",
            "--position",
            "306,642",
            "--size",
            "11",
            "-o",
            "label.pdf",
        ])?;
        let report = serde_json::from_slice(&work.run(&["preflight", "label.pdf", "--json"])?)?;
        finding(&report, "W_LAYOUT_OVERLAP")?;
    }
    Ok(())
}

#[test]
fn italic_superscripts_clear_ascenders() -> Result {
    let work = Work::new("ascenders")?;
    let mut collisions = Vec::new();
    for formula in [
        r"$$\int_0^1 f^2(x)\,dx$$",
        r"$$\sqrt{f^2 + g^2}$$",
        "$f^y$",
        r"$\mathit{f}^2$",
        r"$\mathit{f}^2(x)$",
        r"$\mathbfit{f}^2(x)$",
    ] {
        fs::write(
            work.0.join("math.md"),
            format!("---\ntitle: T\n---\n\n{formula}\n"),
        )?;
        work.run(&["math.md", "-o", "math.pdf"])?;
        let report: Value =
            serde_json::from_slice(&work.run(&["preflight", "math.pdf", "--json"])?)?;
        if finding(&report, "W_LAYOUT_OVERLAP").is_ok() {
            collisions.push(formula);
        }
    }
    assert!(collisions.is_empty(), "{collisions:?}");
    Ok(())
}

#[test]
fn preflight_counts_translucent_ink_and_oblique_glyphs() -> Result {
    let work = Work::new("ink")?;
    let mut missed = Vec::new();
    for stream in [
        "BT /F 12 Tf 100 200 Td (COLLISION) Tj ET /GS3 gs 100 202 60 3 re f",
        "BT /F 12 Tf 100 200 Td (COLLISION) Tj ET /GS3 gs 2 w 100 204 m 160 204 l S",
        "BT /I 24 Tf 100 200 Td (F) Tj /F 12 Tf 13 10 Td (2) Tj ET",
    ] {
        work.pdf("/MediaBox [0 0 300 300]", &[stream])?;
        let report: Value =
            serde_json::from_slice(&work.run(&["preflight", "doc.pdf", "--json"])?)?;
        if finding(&report, "W_LAYOUT_OVERLAP").is_err() {
            missed.push(stream);
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
    Ok(())
}

#[test]
fn slide_pages_and_preflight_overlays_share_the_deck_size_and_order() -> Result {
    let work = Work::new("landscape-slides")?;
    fs::write(
        work.0.join("slides.md"),
        "## One\n\nFinance\n\n## Two\n\nOperations\n\n## Three\n\nReview\n",
    )?;
    work.run(&["slides.md", "-o", "slides.pptx"])?;
    work.run(&["slides.pptx", "--pdf-engine=embedded", "-o", "slides.pdf"])?;
    let pdf = fs::read(work.0.join("slides.pdf"))?;
    assert_eq!(weavon_pdf::pdf_page_count(&pdf)?, 3);
    let report: Value = serde_json::from_slice(&work.run(&[
        "check",
        "--preflight",
        "slides.pptx",
        "--json",
        "--overlay",
        "pages",
    ])?)?;
    let text = String::from_utf8(work.run(&["slides.pdf", "-t", "plain"])?)?;
    assert_eq!(
        text.split_whitespace().collect::<Vec<_>>(),
        ["One", "Finance", "Two", "Operations", "Three", "Review"]
    );
    for page in 1..=3 {
        let name = format!("pages/page-{page}.png");
        let image = work.png(&name)?;
        assert_eq!((image.width, image.height), (1440, 1080));
        assert!(
            image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|rgba| rgba[0] < 128)
        );
        assert!(work.sidecar(&name)?.is_array(), "{report}");
    }
    assert!(!work.0.join("pages/page-4.png").exists());
    Ok(())
}
