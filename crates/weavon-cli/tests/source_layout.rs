//! A DOCX or XLSX reader puts the page setup of its source in the context, and
//! the PDF writer takes the page from there.

#![allow(clippy::panic, clippy::unwrap_used, reason = "test fixtures")]

use std::sync::Arc;

use weavon::formats::reader_with_mode;
use weavon::parts::SceneContext as _;
use weavon::{CompatMode, Context, Reader, ReaderOptions};
use weavon_archive::zip::ArchiveWriter;
use weavon_pdf::{EmbeddedPdfOptions, write_embedded_pdf};

const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const LETTER: &str = "/MediaBox [0 0 612 792]";

fn package(main: &str, parts: &[(&str, String)]) -> Vec<u8> {
    let root = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{OFFICE}/officeDocument" Target="{main}"/></Relationships>"#
    );
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("_rels/.rels", root.as_bytes()).unwrap();
    for (name, text) in parts {
        zip.write_deflated(name, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

/// A page of 300 by 500 points.
fn docx() -> Vec<u8> {
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Text.</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="6000" w:h="10000"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr></w:body></w:document>"#;
    package(
        "word/document.xml",
        &[("word/document.xml", document.to_owned())],
    )
}

/// One sheet on A5 paper.
fn xlsx() -> Vec<u8> {
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    package(
        "xl/workbook.xml",
        &[
            (
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{main}" xmlns:r="{OFFICE}"><sheets><sheet name="Data" sheetId="1" r:id="r1"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{OFFICE}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><pageSetup paperSize="11"/></worksheet>"#
                ),
            ),
        ],
    )
}

fn read(format: &str, bytes: &[u8], context: &mut Context) -> weavon::ast::Pandoc {
    let Some(Reader::Binary(reader)) = reader_with_mode(format, context.compat_mode()) else {
        panic!("{format} has a binary reader");
    };
    reader
        .read(bytes, &ReaderOptions::default(), context)
        .unwrap()
}

fn pdf(doc: &weavon::ast::Pandoc, context: &mut Context) -> String {
    let pdf = write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), context).unwrap();
    String::from_utf8_lossy(&pdf).into_owned()
}

fn capturing() -> Context {
    let mut context = Context::pure().with_compat(CompatMode::Native);
    context.set_capture_scene(true);
    context
}

#[test]
fn the_page_of_an_office_source_reaches_the_pdf() {
    for (format, bytes, page) in [
        ("docx", docx(), "/MediaBox [0 0 300 500]"),
        ("xlsx", xlsx(), "/MediaBox [0 0 419.53 595.28]"),
    ] {
        let mut context = capturing();
        let doc = read(format, &bytes, &mut context);
        let pdf = pdf(&doc, &mut context);
        assert!(pdf.contains(page), "{format}: {pdf}");
    }
}

#[test]
fn a_reused_context_drops_the_page_of_the_document_before() {
    let mut context = capturing();
    let first = read("docx", &docx(), &mut context);
    assert!(pdf(&first, &mut context).contains("/MediaBox [0 0 300 500]"));
    let shared = context.scene_arc().unwrap();

    context.set_scene(None);
    assert_eq!(Arc::strong_count(&shared), 1);
    context.set_capture_scene(false);
    let second = read("docx", &docx(), &mut context);
    assert!(context.scene().is_none());
    assert!(pdf(&second, &mut context).contains(LETTER));
}

#[test]
fn compat_mode_ignores_the_page_of_the_source() {
    let mut context = capturing();
    let doc = read("docx", &docx(), &mut context);
    context.set_compat_mode(CompatMode::Pandoc);
    assert!(context.scene().is_some());
    assert!(pdf(&doc, &mut context).contains(LETTER));
}

fn on_large_stack(run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn weavon_command(
    bin: &str,
    cwd: &std::path::Path,
    state_root: &std::path::Path,
) -> std::process::Command {
    let mut cmd = std::process::Command::new(bin);
    cmd.current_dir(cwd)
        .env_remove("WEAVON_COMPAT")
        .env_remove("PANDOC_USER_DATA_DIR")
        .env_remove("PANDOC_DATA_DIRS")
        .env("HOME", state_root.join(".home"))
        .env("USERPROFILE", state_root.join(".home"))
        .env("APPDATA", state_root.join(".appdata"))
        .env("LOCALAPPDATA", state_root.join(".state"))
        .env("XDG_STATE_HOME", state_root.join(".state"))
        .env("XDG_DATA_HOME", state_root.join(".data"));
    cmd
}

fn read_text(format: &str, text: &str, context: &mut Context) -> weavon::ast::Pandoc {
    let Some(Reader::Text(reader)) = reader_with_mode(format, context.compat_mode()) else {
        panic!("{format} has a text reader");
    };
    let mut options = ReaderOptions::default();
    options.extensions = weavon::default_extensions(format);
    reader
        .read(&weavon::Sources::from_text(text), &options, context)
        .unwrap()
}

fn names_poppler(version: &[u8]) -> bool {
    String::from_utf8_lossy(version)
        .to_ascii_lowercase()
        .contains("poppler")
}

fn is_poppler(tool: &str) -> bool {
    static PDFTOTEXT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static PDFTOPPM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let cell = match tool {
        "pdftotext" => &PDFTOTEXT,
        "pdftoppm" => &PDFTOPPM,
        _ => unreachable!("{tool} is not a Poppler tool used by source_layout"),
    };
    *cell.get_or_init(|| {
        std::process::Command::new(tool)
            .arg("-v")
            .output()
            .is_ok_and(|out| names_poppler(&out.stdout) || names_poppler(&out.stderr))
    })
}

fn render_pdftoppm_pages(pdf_bytes: &[u8], tag: &str) -> Option<Vec<Vec<u8>>> {
    if !is_poppler("pdftoppm") {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("weavon-visual-reg-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        panic!("create temp dir for pdftoppm: {err}");
    }
    let pdf_path = dir.join("doc.pdf");
    if let Err(err) = std::fs::write(&pdf_path, pdf_bytes) {
        panic!("write temp PDF for pdftoppm: {err}");
    }
    let prefix = dir.join("page");
    let output = match std::process::Command::new("pdftoppm")
        .args(["-r", "100", "-png"])
        .arg(&pdf_path)
        .arg(&prefix)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            panic!("pdftoppm failed to launch: {err}");
        }
    };
    assert!(
        output.status.success(),
        "pdftoppm failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) => panic!("read pdftoppm output dir: {err}"),
    };
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    paths.sort();
    let pages: Vec<Vec<u8>> = paths
        .into_iter()
        .map(|p| match std::fs::read(&p) {
            Ok(bytes) => bytes,
            Err(err) => panic!("read rendered PNG {}: {err}", p.display()),
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!pages.is_empty(), "pdftoppm produced zero PNG pages");
    Some(pages)
}

fn render_pdftoppm_gray_dpi(
    pdf_bytes: &[u8],
    tag: &str,
    dpi: u32,
) -> Option<Vec<(usize, usize, Vec<u8>)>> {
    if !is_poppler("pdftoppm") {
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "weavon-gray-reg-{}-{tag}-{dpi}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pdf_path = dir.join("doc.pdf");
    std::fs::write(&pdf_path, pdf_bytes).unwrap();
    let prefix = dir.join("page");
    let output = match std::process::Command::new("pdftoppm")
        .args(["-r", &dpi.to_string(), "-gray"])
        .arg(&pdf_path)
        .arg(&prefix)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            panic!("pdftoppm failed to launch: {err}");
        }
    };
    assert!(
        output.status.success(),
        "pdftoppm -gray failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "pgm"))
        .collect();
    paths.sort();
    let pages: Vec<_> = paths
        .into_iter()
        .map(|p| {
            let data = std::fs::read(&p).unwrap();
            let mut idx = 0usize;
            let mut tokens = Vec::with_capacity(4);
            while tokens.len() < 4 {
                while idx < data.len() && matches!(data[idx], b' ' | b'\t' | b'\r' | b'\n') {
                    idx += 1;
                }
                if data.get(idx) == Some(&b'#') {
                    while idx < data.len() && data[idx] != b'\n' {
                        idx += 1;
                    }
                    continue;
                }
                let start = idx;
                while idx < data.len() && !matches!(data[idx], b' ' | b'\t' | b'\r' | b'\n') {
                    idx += 1;
                }
                tokens.push(std::str::from_utf8(&data[start..idx]).unwrap().to_owned());
            }
            assert_eq!(tokens[0], "P5");
            let w: usize = tokens[1].parse().unwrap();
            let h: usize = tokens[2].parse().unwrap();
            if data.get(idx..idx + 2) == Some(b"\r\n") {
                idx += 1;
            }
            (w, h, data[idx + 1..].to_vec())
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!pages.is_empty(), "pdftoppm produced zero PGM pages");
    Some(pages)
}

fn dark_pixels_in_rect(
    page: &(usize, usize, Vec<u8>),
    dpi: u32,
    x0_pt: f64,
    top0_pt: f64,
    x1_pt: f64,
    top1_pt: f64,
) -> usize {
    let (w, h, pixels) = page;
    let scale = f64::from(dpi) / 72.0;
    let x0 = ((x0_pt * scale).round() as usize).min(*w);
    let x1 = ((x1_pt * scale).round() as usize).min(*w);
    let y0 = ((top0_pt * scale).round() as usize).min(*h);
    let y1 = ((top1_pt * scale).round() as usize).min(*h);
    let mut dark = 0usize;
    for y in y0..y1 {
        let row = &pixels[y * *w + x0..y * *w + x1];
        dark += row.iter().filter(|&&p| p < 200).count();
    }
    dark
}

fn all_header_rect_rows(pdf_bytes: &[u8]) -> Vec<Vec<f64>> {
    let body = inflate_pdf_streams(pdf_bytes);
    let needle = "0.92 0.94 0.97 rg ";
    let mut rects: Vec<(f64, f64, f64)> = body
        .match_indices(needle)
        .filter_map(|(at, _)| {
            let (nums, _) = body[at + needle.len()..].split_once(" re f")?;
            let vals: Vec<f64> = nums
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            (vals.len() == 4).then_some((vals[1], vals[0], vals[2]))
        })
        .collect();
    let mut rows: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
    for (y, x, w) in rects.drain(..) {
        if let Some((_, cols)) = rows.iter_mut().find(|(ry, _)| (*ry - y).abs() < 0.5) {
            cols.push((x, w));
        } else {
            rows.push((y, vec![(x, w)]));
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.into_iter()
        .map(|(_, mut cols)| {
            cols.sort_by(|a, b| a.0.total_cmp(&b.0));
            cols.into_iter().map(|(_, w)| w).collect()
        })
        .collect()
}

fn pdftotext_bbox(pdf_bytes: &[u8], tag: &str) -> Option<String> {
    if !is_poppler("pdftotext") {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("weavon-bbox-reg-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        panic!("create temp dir for pdftotext: {err}");
    }
    let pdf_path = dir.join("doc.pdf");
    if let Err(err) = std::fs::write(&pdf_path, pdf_bytes) {
        panic!("write temp PDF for pdftotext: {err}");
    }
    let output = match std::process::Command::new("pdftotext")
        .args(["-bbox"])
        .arg(&pdf_path)
        .arg("-")
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            panic!("pdftotext failed to launch: {err}");
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "pdftotext failed with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn inflate_pdf_streams(pdf: &[u8]) -> String {
    use std::io::Read as _;
    let mut out = String::new();
    let mut pos = 0;
    while let Some(rel) = pdf[pos..]
        .windows(7)
        .position(|w| w == b"stream\n" || w == b"stream\r")
    {
        let mut start = pos + rel + 6;
        if pos + rel > 0 && pdf[pos + rel - 1].is_ascii_alphabetic() {
            pos += rel + 6;
            continue;
        }
        if pdf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if pdf.get(start) == Some(&b'\n') {
            start += 1;
        }
        let Some(end_rel) = pdf[start..].windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let mut raw = &pdf[start..start + end_rel];
        if raw.ends_with(b"\n") {
            raw = &raw[..raw.len() - 1];
        }
        if raw.ends_with(b"\r") {
            raw = &raw[..raw.len() - 1];
        }
        let mut decoded = Vec::new();
        if flate2::read::ZlibDecoder::new(raw)
            .read_to_end(&mut decoded)
            .is_ok()
            && !decoded.is_empty()
        {
            out.push_str(&String::from_utf8_lossy(&decoded));
        } else {
            out.push_str(&String::from_utf8_lossy(raw));
        }
        out.push('\n');
        pos = start + end_rel + 9;
    }
    out
}

fn first_page_header_widths(pdf_bytes: &[u8]) -> Vec<f64> {
    let body = inflate_pdf_streams(pdf_bytes);
    let needle = "0.92 0.94 0.97 rg ";
    let mut rects: Vec<(f64, f64)> = body
        .match_indices(needle)
        .filter_map(|(at, _)| {
            let (nums, _) = body[at + needle.len()..].split_once(" re f")?;
            let vals: Vec<f64> = nums
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            (vals.len() == 4).then_some((vals[0], vals[2]))
        })
        .collect();
    rects.sort_by(|a, b| a.0.total_cmp(&b.0));
    rects.into_iter().map(|(_, w)| w).collect()
}

fn pdf_text_origins(pdf_bytes: &[u8]) -> Vec<(f64, f64)> {
    let body = inflate_pdf_streams(pdf_bytes);
    body.split(" Td ")
        .filter_map(|part| {
            let mut nums = part.split_whitespace().rev();
            let y: f64 = nums.next()?.parse().ok()?;
            let x: f64 = nums.next()?.parse().ok()?;
            Some((x, y))
        })
        .collect()
}

#[test]
fn poppler_banner_detection_rejects_xpdf_pdftotext() {
    assert!(names_poppler(
        b"pdftotext version 26.08.0\n\
          Copyright 2005-2026 The Poppler Developers - http://poppler.freedesktop.org\n\
          Copyright 1996-2011, 2022 Glyph & Cog, LLC\n"
    ));
    assert!(!names_poppler(
        b"pdftotext version 4.06 [www.xpdfreader.com]\n\
          Copyright 1996-2025 Glyph & Cog, LLC\n"
    ));
}

#[test]
fn word_drop_cap_and_canceled_drop_cap_stay_on_one_page_at_body_size() {
    let body_text = "nce upon a time in a quiet valley surrounded by tall pines, a bookbinder checked every margin and line height carefully. ".repeat(5);
    let direct_doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr><w:r><w:rPr><w:sz w:val="116"/></w:rPr><w:t>O</w:t></w:r></w:p><w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>{body_text}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    );
    let bytes = package("word/document.xml", &[("word/document.xml", direct_doc)]);
    let mut context = capturing();
    let doc = read("docx", &bytes, &mut context);
    let pdf_bytes = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf_bytes).unwrap();
    assert_eq!(
        surface.page_texts.len(),
        1,
        "drop-cap paragraph must stay on 1 page at 11pt, not spill onto {} pages",
        surface.page_texts.len()
    );
    assert!(surface.page_texts[0].1.contains("Once upon a time"));
    if let Some(pngs) = render_pdftoppm_pages(&pdf_bytes, "dropcap") {
        assert_eq!(pngs.len(), 1, "rendered PNG page count must be 1");
    }

    let cancel_styles = concat!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:style w:type="paragraph" w:styleId="DropCap"><w:name w:val="DropCap"/>"#,
        r#"<w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr></w:style></w:styles>"#,
    );
    let cancel_doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="DropCap"/><w:framePr w:dropCap="none"/></w:pPr><w:r><w:rPr><w:sz w:val="116"/></w:rPr><w:t>O</w:t></w:r></w:p><w:p><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>{body_text}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    );
    let cancel_rels = concat!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
        r#"</Relationships>"#,
    );
    let cancel_bytes = package(
        "word/document.xml",
        &[
            ("word/document.xml", cancel_doc),
            ("word/styles.xml", cancel_styles.to_owned()),
            ("word/_rels/document.xml.rels", cancel_rels.to_owned()),
        ],
    );
    let mut context = capturing();
    let doc = read("docx", &cancel_bytes, &mut context);
    let cancel_pdf =
        write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let cancel_surface = weavon_pdf::extract_pdf_audit_surface(&cancel_pdf).unwrap();
    assert_eq!(
        cancel_surface.page_texts.len(),
        1,
        "w:dropCap=\"none\" override must render on 1 page, got {}",
        cancel_surface.page_texts.len()
    );
    assert!(cancel_surface.page_texts[0].1.contains("nce upon a time"));
    if let Some(pngs) = render_pdftoppm_pages(&cancel_pdf, "dropcap-cancel") {
        assert_eq!(pngs.len(), 1);
    }
}

#[test]
fn markdown_pipe_table_explicit_html_widths_and_docx_table_padding_render_cleanly() {
    let md = "\
| Component | Throughput (docs/s) | Peak RSS (MiB) | Notes |
| --- | ---: | ---: | --- |
| Markdown reader | 1240 | 18.4 | Handles CommonMark + GFM + Pandoc extensions |
| DOCX reader | 410 | 15.7 | Preserves styles, comments, footnotes, and OMML math |
| PDF reader | 85 | 42.1 | Multi-column academic papers with dense tables and figures |
";
    let mut context = Context::pure().with_compat(CompatMode::Native);
    let doc = read_text("markdown", md, &mut context);
    let pdf_bytes = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let surface = weavon_pdf::extract_pdf_audit_surface(&pdf_bytes).unwrap();
    assert_eq!(surface.page_texts.len(), 1);
    assert!(
        surface.page_texts[0]
            .1
            .contains("Multi-column academic papers")
    );
    let md_widths = first_page_header_widths(&pdf_bytes);
    assert_eq!(md_widths.len(), 4);
    assert!(
        md_widths[3] >= 180.0,
        "Markdown pipe table Notes width must reclaim surplus, got {md_widths:?}"
    );
    if let Some(pngs) = render_pdftoppm_pages(&pdf_bytes, "mdtable") {
        assert_eq!(pngs.len(), 1);
    }

    let html = format!(
        "<table><colgroup><col style=\"width:30%\"/><col style=\"width:70%\"/></colgroup>\
         <thead><tr><th>Left</th><th>Right</th></tr></thead>\
         <tbody><tr><td>X</td><td>{}</td></tr></tbody></table>",
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3)
    );
    let mut html_ctx = Context::pure().with_compat(CompatMode::Native);
    let html_doc = read_text("html", &html, &mut html_ctx);
    let html_pdf =
        write_embedded_pdf(&html_doc, &EmbeddedPdfOptions::default(), &mut html_ctx).unwrap();
    let html_surface = weavon_pdf::extract_pdf_audit_surface(&html_pdf).unwrap();
    assert_eq!(html_surface.page_texts.len(), 1);
    let html_widths = first_page_header_widths(&html_pdf);
    assert_eq!(html_widths.len(), 2);
    assert!(
        (html_widths[0] - 140.4).abs() < 0.2 && (html_widths[1] - 327.6).abs() < 0.2,
        "explicit HTML 30/70 widths must stay 140.4 and 327.6 pt, got {html_widths:?}"
    );
    if let Some(pngs) = render_pdftoppm_pages(&html_pdf, "htmlratios") {
        assert_eq!(pngs.len(), 1);
    }

    let json_text = weavon::ast::json::to_json(&html_doc);
    let mut json_ctx = Context::pure().with_compat(CompatMode::Native);
    let json_doc = read_text("json", &json_text, &mut json_ctx);
    let json_pdf =
        write_embedded_pdf(&json_doc, &EmbeddedPdfOptions::default(), &mut json_ctx).unwrap();
    let json_widths = first_page_header_widths(&json_pdf);
    assert_eq!(json_widths.len(), 2);
    assert!(
        (json_widths[0] - 140.4).abs() < 0.2 && (json_widths[1] - 327.6).abs() < 0.2,
        "explicit JSON 30/70 widths must stay 140.4 and 327.6 pt, got {json_widths:?}"
    );

    let docx_tbl = concat!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
        r#"<w:tbl><w:tblPr><w:tblBorders>"#,
        r#"<w:top w:val="single" w:sz="4" w:color="333333"/><w:bottom w:val="single" w:sz="4" w:color="333333"/>"#,
        r#"<w:left w:val="single" w:sz="4" w:color="333333"/><w:right w:val="single" w:sz="4" w:color="333333"/>"#,
        r#"<w:insideV w:val="single" w:sz="4" w:color="999999"/>"#,
        r#"</w:tblBorders></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="3600"/><w:gridCol w:w="3600"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>DefaultPad</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcMar><w:left w:w="360" w:type="dxa"/><w:top w:w="240" w:type="dxa"/></w:tcMar></w:tcPr>"#,
        r#"<w:p><w:r><w:t>CustomPad</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
        r#"</w:body></w:document>"#,
    );
    let bytes = package(
        "word/document.xml",
        &[("word/document.xml", docx_tbl.to_owned())],
    );
    let mut context = capturing();
    let doc = read("docx", &bytes, &mut context);
    let tbl_pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut context).unwrap();
    let tbl_surface = weavon_pdf::extract_pdf_audit_surface(&tbl_pdf).unwrap();
    assert_eq!(tbl_surface.page_texts.len(), 1);
    assert!(
        tbl_surface.page_texts[0].1.contains("DefaultPad")
            && tbl_surface.page_texts[0].1.contains("CustomPad")
    );
    let origins = pdf_text_origins(&tbl_pdf);
    assert!(
        origins.len() >= 2,
        "expected 2 cell origins, got {origins:?}"
    );
    let (x0, y0) = origins[0];
    let (x1, y1) = origins[1];
    assert!(
        (x0 - 72.0).abs() < 0.2 && (x1 - (66.6 + 180.0 + 18.0)).abs() < 0.2,
        "unexpected DOCX padding x coordinates: DefaultPad={x0:.2}, CustomPad={x1:.2}"
    );
    assert!(
        (y0 - y1 - 12.0).abs() < 0.2,
        "unexpected DOCX top padding delta: y0={y0:.2}, y1={y1:.2}"
    );
    if let Some(pngs) = render_pdftoppm_pages(&tbl_pdf, "docxpad") {
        assert_eq!(pngs.len(), 1);
    }
    if let Some(bbox) = pdftotext_bbox(&tbl_pdf, "docxpad") {
        assert!(bbox.contains("DefaultPad") && bbox.contains("CustomPad"));
    }
}

#[test]
fn word_table_repeated_header_and_exact_row_height_render_visible_cell_ink() {
    let borders = concat!(
        r#"<w:tblPr><w:tblBorders>"#,
        r#"<w:top w:val="single" w:sz="4" w:color="333333"/><w:bottom w:val="single" w:sz="4" w:color="333333"/>"#,
        r#"<w:left w:val="single" w:sz="4" w:color="333333"/><w:right w:val="single" w:sz="4" w:color="333333"/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:color="999999"/><w:insideV w:val="single" w:sz="4" w:color="999999"/>"#,
        r#"</w:tblBorders></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="1800"/></w:tblGrid>"#,
    );
    let cell_a_high = concat!(
        r#"<w:tc><w:tcPr><w:tcMar>"#,
        r#"<w:top w:w="30000" w:type="dxa"/><w:left w:w="108" w:type="dxa"/>"#,
        r#"<w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/>"#,
        r#"</w:tcMar></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>"#,
    );
    let cell_b = r#"<w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>"#;
    let row2 = r#"<w:tr><w:tc><w:p><w:r><w:t>Left</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Right</w:t></w:r></w:p></w:tc></w:tr>"#;
    let header = concat!(
        r#"<w:tr><w:trPr><w:tblHeader/><w:trHeight w:val="1800" w:hRule="atLeast"/></w:trPr>"#,
        r#"<w:tc><w:p><w:r><w:t>Head1</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>Head2</w:t></w:r></w:p></w:tc></w:tr>"#,
    );

    let header_doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{borders}{header}<w:tr>{cell_a_high}{cell_b}</w:tr>{row2}</w:tbl><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    );
    let header_bytes = package("word/document.xml", &[("word/document.xml", header_doc)]);
    let mut ctx = capturing();
    let doc = read("docx", &header_bytes, &mut ctx);
    let header_pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let surface = weavon_pdf::extract_pdf_audit_surface(&header_pdf).unwrap();
    assert!(
        surface
            .page_texts
            .iter()
            .any(|(_, t)| t.contains('A') && t.contains('B') && t.contains("Head1")),
        "repeated header table lost cell text from extracted text: {:?}",
        surface.page_texts
    );
    let origins = pdf_text_origins(&header_pdf);
    assert!(
        origins.iter().all(|&(_, y)| (72.0..=720.0).contains(&y)),
        "repeated header table placed text outside content box [72, 720]: {origins:?}"
    );
    assert!(
        origins
            .iter()
            .any(|&(x, y)| (71.5..72.5).contains(&x) && (72.0..630.0).contains(&y)),
        "repeated header table must place cell A below the 90pt header: {origins:?}"
    );
    if let Some(bbox) = pdftotext_bbox(&header_pdf, "docx-tblheader") {
        assert!(bbox.contains(">A<"), "pdftotext lost A: {bbox}");
    }
    if let Some(pages) = render_pdftoppm_gray_dpi(&header_pdf, "docx-tblheader", 720) {
        let dark = dark_pixels_in_rect(&pages[0], 720, 69.0, 164.0, 154.0, 718.0);
        assert!(
            dark >= 500,
            "expected visible dark ink for A under repeated header at 720 dpi, got {dark}"
        );
    }

    let lead_paras = "<w:p><w:r><w:t>Lead line</w:t></w:r></w:p>".repeat(12);
    let header_cont_doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{lead_paras}<w:tbl>{borders}{header}<w:tr>{cell_a_high}{cell_b}</w:tr>{row2}</w:tbl><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    );
    let header_cont_bytes = package(
        "word/document.xml",
        &[("word/document.xml", header_cont_doc)],
    );
    let mut ctx = capturing();
    let doc = read("docx", &header_cont_bytes, &mut ctx);
    let header_cont_pdf =
        write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let cont_surface = weavon_pdf::extract_pdf_audit_surface(&header_cont_pdf).unwrap();
    assert!(
        cont_surface.page_texts.len() >= 2
            && cont_surface.page_texts[1].1.contains('A')
            && cont_surface.page_texts[1].1.contains('B'),
        "continuation page under repeated header must retain A and B: {:?}",
        cont_surface.page_texts
    );
    let cont_origins = pdf_text_origins(&header_cont_pdf);
    assert!(
        cont_origins
            .iter()
            .all(|&(_, y)| (72.0..=720.0).contains(&y)),
        "continuation page placed text outside content box [72, 720]: {cont_origins:?}"
    );
    if let Some(pages) = render_pdftoppm_gray_dpi(&header_cont_pdf, "docx-tblheader-cont", 720) {
        assert!(pages.len() >= 2);
        let dark = dark_pixels_in_rect(&pages[1], 720, 69.0, 164.0, 154.0, 718.0);
        assert!(
            dark >= 500,
            "expected visible dark ink for A on continuation page at 720 dpi, got {dark}"
        );
    }

    let exact_doc = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{borders}<w:tr><w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>{cell_a_high}{cell_b}</w:tr>{row2}</w:tbl><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    );
    let exact_bytes = package("word/document.xml", &[("word/document.xml", exact_doc)]);
    let mut ctx = capturing();
    let doc = read("docx", &exact_bytes, &mut ctx);
    let exact_pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let exact_surface = weavon_pdf::extract_pdf_audit_surface(&exact_pdf).unwrap();
    assert_eq!(exact_surface.page_texts.len(), 1);
    assert!(
        exact_surface.page_texts[0].1.contains('A') && exact_surface.page_texts[0].1.contains('B'),
        "exact 30pt row lost cell A or B from extracted text: {:?}",
        exact_surface.page_texts
    );
    let exact_origins = pdf_text_origins(&exact_pdf);
    assert!(
        exact_origins
            .iter()
            .any(|&(x, y)| (71.5..72.5).contains(&x) && (690.5..=719.0).contains(&y)),
        "exact 30pt row must keep cell A baseline inside [690.5, 719], got {exact_origins:?}"
    );
    if let Some(pages) = render_pdftoppm_gray_dpi(&exact_pdf, "docx-exact-row", 720) {
        let dark = dark_pixels_in_rect(&pages[0], 720, 69.0, 74.0, 154.0, 100.0);
        assert!(
            dark >= 500,
            "expected visible dark ink inside exact 30pt cell A at 720 dpi, got {dark}"
        );
    }
}

#[test]
fn markdown_auto_table_widths_stay_scoped_per_table_and_never_leak_across_context_reuse() {
    let prose =
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3);
    let explicit_25_75 = format!("| Left | Right |\n| --- | --------- |\n| X | {prose} |\n");
    let auto_50_50 = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");

    for (label, md, explicit_idx, auto_idx) in [
        (
            "explicit-first",
            format!("{explicit_25_75}\nBetween.\n\n{auto_50_50}"),
            0usize,
            1usize,
        ),
        (
            "auto-first",
            format!("{auto_50_50}\nBetween.\n\n{explicit_25_75}"),
            1usize,
            0usize,
        ),
    ] {
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let doc = read_text("markdown", &md, &mut ctx);
        let pdf_bytes = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let rows = all_header_rect_rows(&pdf_bytes);
        assert_eq!(
            rows.len(),
            2,
            "{label}: expected 2 table headers, got {rows:?}"
        );
        let exp = &rows[explicit_idx];
        let auto = &rows[auto_idx];
        assert!(
            (exp[0] - 117.0).abs() < 0.2 && (exp[1] - 351.0).abs() < 0.2,
            "{label}: explicit 25/75 table drifted from 117/351 pt: {exp:?}"
        );
        assert!(
            auto[0] < 45.0 && auto[1] > 420.0,
            "{label}: auto 50/50 pipe table failed to redistribute surplus: {auto:?}"
        );
    }

    let md_t1 = format!("| Left | Right |\n| ---- | ----- |\n| X | {prose} |\n");
    let md_t2 = format!(
        "| A | B | C | D |\n| ----- | ---- | ---- | ----- |\n| X | Y | Z | {} |\n",
        "a word ".repeat(16)
    );
    let md_t3 = format!("| Left | Right |\n| --- | ------- |\n| X | {prose} |\n");
    let three_md = format!("{md_t1}\nP1.\n\n{md_t2}\nP2.\n\n{md_t3}");
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let three_doc = read_text("markdown", &three_md, &mut ctx);
    let three_pdf =
        write_embedded_pdf(&three_doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let three_rows = all_header_rect_rows(&three_pdf);
    assert_eq!(three_rows.len(), 3, "expected 3 tables, got {three_rows:?}");
    assert!(
        (three_rows[2][0] - 140.4).abs() < 0.2 && (three_rows[2][1] - 327.6).abs() < 0.2,
        "third explicit 30/70 table drifted from 140.4/327.6 pt: {:?}",
        three_rows[2]
    );

    let mut shared = Context::pure().with_compat(CompatMode::Native);
    let d1 = read_text("markdown", &md_t1, &mut shared);
    let _ = write_embedded_pdf(&d1, &EmbeddedPdfOptions::default(), &mut shared).unwrap();
    let d2 = read_text("markdown", &md_t2, &mut shared);
    let _ = write_embedded_pdf(&d2, &EmbeddedPdfOptions::default(), &mut shared).unwrap();

    let html = format!(
        "<table><colgroup><col style=\"width:30%\"/><col style=\"width:70%\"/></colgroup>\
         <thead><tr><th>Left</th><th>Right</th></tr></thead>\
         <tbody><tr><td>X</td><td>{prose}</td></tr></tbody></table>"
    );
    let html_doc = read_text("html", &html, &mut shared);
    let html_pdf =
        write_embedded_pdf(&html_doc, &EmbeddedPdfOptions::default(), &mut shared).unwrap();
    let html_widths = first_page_header_widths(&html_pdf);
    assert_eq!(html_widths.len(), 2);
    assert!(
        (html_widths[0] - 140.4).abs() < 0.2 && (html_widths[1] - 327.6).abs() < 0.2,
        "reused Context leaked auto widths into HTML table: {html_widths:?}"
    );

    let json_text = weavon::ast::json::to_json(&html_doc);
    let json_doc = read_text("json", &json_text, &mut shared);
    let json_pdf =
        write_embedded_pdf(&json_doc, &EmbeddedPdfOptions::default(), &mut shared).unwrap();
    let json_widths = first_page_header_widths(&json_pdf);
    assert_eq!(json_widths.len(), 2);
    assert!(
        (json_widths[0] - 140.4).abs() < 0.2 && (json_widths[1] - 327.6).abs() < 0.2,
        "reused Context leaked auto widths into JSON table: {json_widths:?}"
    );

    let d1_json = weavon::ast::json::to_json(&d1);
    let d1_md_again = read_text("markdown", &md_t1, &mut shared);
    let _ = write_embedded_pdf(&d1_md_again, &EmbeddedPdfOptions::default(), &mut shared).unwrap();
    let d1_from_json = read_text("json", &d1_json, &mut shared);
    let d1_json_pdf =
        write_embedded_pdf(&d1_from_json, &EmbeddedPdfOptions::default(), &mut shared).unwrap();
    let d1_json_widths = first_page_header_widths(&d1_json_pdf);
    assert_eq!(d1_json_widths.len(), 2);
    assert!(
        (d1_json_widths[0] - 208.0).abs() < 0.5 && (d1_json_widths[1] - 260.0).abs() < 0.5,
        "JSON AST of former auto Markdown table must preserve explicit 4/9 and 5/9 ratios (208/260 pt): {d1_json_widths:?}"
    );
}

#[test]
fn auto_table_identity_survives_edits_swaps_lua_filters_and_clears_on_errors() {
    on_large_stack(|| {
        use weavon::ast::{Block, ColWidth, Inline, Pandoc};
        use weavon::pipeline::{PipelineOptions, convert_bytes};

        let prose =
            "This is a longer paragraph with many small words to wrap over multiple lines. "
                .repeat(3);
        let auto_md = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");
        #[cfg(feature = "lua")]
        let auto_first_md = {
            let explicit_25_75 =
                format!("| Left | Right |\n| --- | --------- |\n| X | {prose} |\n");
            format!("{auto_md}\nBetween.\n\n{explicit_25_75}")
        };
        let t1_md = format!("| Left | Right |\n| ---- | ----- |\n| X | {prose} |\n");
        let t1_explicit_md =
            format!("| Left | Right |\n| -------- | ---------- |\n| X | {prose} |\n");
        let identical_md = format!("{t1_md}\nBetween.\n\n{t1_explicit_md}");
        #[cfg(feature = "lua")]
        let distinct_md =
            format!("{t1_md}| A | AutoRow |\n\nBetween.\n\n{t1_explicit_md}| E | ExactRow |\n");

        let render_rows = |doc: &Pandoc, ctx: &mut Context| {
            let pdf = write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), ctx).unwrap();
            all_header_rect_rows(&pdf)
        };
        let assert_pair = |label: &str, row: &[f64], w0: f64, w1: f64| {
            assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
            assert!(
                (row[0] - w0).abs() < 0.5 && (row[1] - w1).abs() < 0.5,
                "{label}: expected [{w0}, {w1}], got {row:?}"
            );
        };
        let assert_auto = |label: &str, row: &[f64]| {
            assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
            assert!(
                row[0] < 45.0 && row[1] > 420.0,
                "{label}: expected auto-redistributed widths, got {row:?}"
            );
        };

        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let mut auto_doc = read_text("markdown", &auto_md, &mut ctx);
        #[cfg(feature = "lua")]
        let auto_json = weavon::ast::json::to_json(&auto_doc);

        let mut manual_doc = Pandoc::default();
        if let Block::Table(table) = &auto_doc.blocks[0] {
            let mut copy = (**table).clone();
            for spec in &mut copy.col_specs {
                spec.width = ColWidth::ColWidth(0.5);
            }
            copy.attr.id = "manual-explicit".into();
            manual_doc.blocks.push(Block::Table(Box::new(copy)));
        }
        assert_pair(
            "rust-manual",
            &render_rows(&manual_doc, &mut ctx)[0],
            234.0,
            234.0,
        );

        let mut replaced = auto_doc.clone();
        replaced.blocks[0] = manual_doc.blocks[0].clone();
        assert_pair(
            "rust-replace",
            &render_rows(&replaced, &mut ctx)[0],
            234.0,
            234.0,
        );

        if let Block::Table(table) = &mut auto_doc.blocks[0] {
            table.bodies[0].body[0].cells[0].content =
                vec![Block::Plain(vec![Inline::Str("Y".into())])];
        }
        assert_auto("rust-edit-text", &render_rows(&auto_doc, &mut ctx)[0]);

        let mut inserted_explicit = manual_doc.blocks[0].clone();
        if let Block::Table(table) = &mut inserted_explicit {
            table.col_specs[0].width = ColWidth::ColWidth(0.3);
            table.col_specs[1].width = ColWidth::ColWidth(0.7);
        }
        auto_doc.blocks.insert(0, inserted_explicit);
        let ins_rows = render_rows(&auto_doc, &mut ctx);
        assert_eq!(ins_rows.len(), 2);
        assert_pair("rust-insert-new", &ins_rows[0], 140.4, 327.6);
        assert_auto("rust-insert-orig", &ins_rows[1]);

        let mut twins = read_text("markdown", &identical_md, &mut ctx);
        twins.blocks.swap(0, 2);
        let swap_rows = render_rows(&twins, &mut ctx);
        assert_eq!(swap_rows.len(), 2);
        assert_pair("rust-swap-explicit", &swap_rows[0], 208.0, 260.0);
        assert_auto("rust-swap-auto", &swap_rows[1]);

        let mut opts = PipelineOptions::new(CompatMode::Native, "json");
        for (label, fmt, bytes) in [
            ("bad-utf8", "json", &b"\xff"[..]),
            ("bad-format", "no-such-format", &b"x"[..]),
        ] {
            let _ = read_text("markdown", &auto_md, &mut ctx);
            opts.from = Some(fmt.into());
            assert!(
                convert_bytes(bytes, None, &opts, &mut ctx).is_err(),
                "{label}"
            );
            assert_pair(label, &render_rows(&manual_doc, &mut ctx)[0], 234.0, 234.0);
        }
        let _ = read_text("markdown", &auto_md, &mut ctx);
        let mut md_opts = ReaderOptions::default();
        md_opts.extensions = weavon::default_extensions("markdown");
        let shallow = weavon::formats::read_markdown_shallow(
            "markdown",
            &weavon::Sources::from_text("> > > > nested"),
            &md_opts,
            &mut ctx,
            1,
        )
        .unwrap()
        .unwrap();
        assert!(shallow.is_none());
        assert_pair(
            "shallow",
            &render_rows(&manual_doc, &mut ctx)[0],
            234.0,
            234.0,
        );

        #[cfg(feature = "lua")]
        {
            use weavon_lua::{FilterEnvironment, LuaFilter, Mode, apply_filter};

            let mut env = FilterEnvironment::new("pdf");
            env.mode = Mode::Full;
            env.readers = weavon::formats::reader;
            let run_lua = |doc: &mut Pandoc, code: &str, ctx: &mut Context| {
                apply_filter(
                    doc,
                    &LuaFilter {
                        path: "filter.lua",
                        source: code.as_bytes(),
                    },
                    &env,
                    ctx,
                )
                .unwrap();
            };

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut json_doc = read_text("json", &auto_json, &mut ctx);
            let nested_md_lua = format!(
                "function Pandoc(d) local _ = pandoc.read([[{}]], 'markdown') return d end",
                auto_md.trim_end()
            );
            run_lua(&mut json_doc, &nested_md_lua, &mut ctx);
            assert_pair(
                "lua-nested-md-in-json",
                &render_rows(&json_doc, &mut ctx)[0],
                234.0,
                234.0,
            );

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut md_doc = read_text("markdown", &auto_md, &mut ctx);
            run_lua(
                &mut md_doc,
                "function Pandoc(d) local _ = pandoc.read('other', 'markdown') return d end",
                &mut ctx,
            );
            assert_auto("lua-nested-plain-in-md", &render_rows(&md_doc, &mut ctx)[0]);

            let swap_lua = "function Pandoc(d) local x=d.blocks[1] d.blocks[1]=d.blocks[3] d.blocks[3]=x return d end";
            for (label, src) in [
                ("lua-swap-identical", &identical_md),
                ("lua-swap-distinct", &distinct_md),
            ] {
                let mut ctx = Context::pure().with_compat(CompatMode::Native);
                let mut doc = read_text("markdown", src, &mut ctx);
                run_lua(&mut doc, swap_lua, &mut ctx);
                let rows = render_rows(&doc, &mut ctx);
                assert_eq!(rows.len(), 2, "{label}");
                assert_pair(label, &rows[0], 208.0, 260.0);
                assert_auto(label, &rows[1]);
                if label == "lua-swap-distinct" {
                    let rendered_json = weavon::ast::json::to_json(&doc);
                    let exact_pos = rendered_json.find("ExactRow").unwrap();
                    let auto_pos = rendered_json.find("AutoRow").unwrap();
                    assert!(
                        exact_pos < auto_pos,
                        "ExactRow must precede AutoRow after swap"
                    );
                }
            }

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut doc = read_text("markdown", &auto_first_md, &mut ctx);
            run_lua(
                &mut doc,
                "function Pandoc(d) table.insert(d.blocks, 1, d.blocks[3]) return d end",
                &mut ctx,
            );
            let rows = render_rows(&doc, &mut ctx);
            assert_eq!(rows.len(), 3);
            assert_pair("lua-insert-0", &rows[0], 117.0, 351.0);
            assert_auto("lua-insert-1", &rows[1]);
            assert_pair("lua-insert-2", &rows[2], 117.0, 351.0);

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut doc = read_text("markdown", &auto_md, &mut ctx);
            run_lua(
                &mut doc,
                "function Str(s) if s.text=='X' then return pandoc.Str('Y') end end",
                &mut ctx,
            );
            assert_auto("lua-edited", &render_rows(&doc, &mut ctx)[0]);

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut doc = read_text("markdown", &auto_md, &mut ctx);
            let replace_lua = format!(
                "function Pandoc(d) local x = pandoc.read([===[{}]===], 'json') d.blocks[1] = x.blocks[1] return d end",
                auto_json
            );
            run_lua(&mut doc, &replace_lua, &mut ctx);
            assert_pair("lua-replace", &render_rows(&doc, &mut ctx)[0], 234.0, 234.0);

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut doc = read_text("markdown", &auto_md, &mut ctx);
            run_lua(
                &mut doc,
                "function Table(t) t.colspecs={{'AlignDefault',0.3},{'AlignDefault',0.7}} return t end",
                &mut ctx,
            );
            assert_pair("lua-ratio", &render_rows(&doc, &mut ctx)[0], 140.4, 327.6);

            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut doc = read_text("markdown", &auto_md, &mut ctx);
            run_lua(
                &mut doc,
                "function Table(t) t.colspecs={{'AlignDefault',0.5},{'AlignDefault',0.5}} t.identifier='manual' return t end",
                &mut ctx,
            );
            assert_pair(
                "lua-explicit",
                &render_rows(&doc, &mut ctx)[0],
                234.0,
                234.0,
            );
        }
    });
}

#[test]
fn rust_clone_and_lua_read_preserve_auto_table_pdf_widths() {
    on_large_stack(|| {
        use weavon::ast::{Block, ColWidth, Inline, Pandoc};

        let prose =
            "This is a longer paragraph with many small words to wrap over multiple lines. "
                .repeat(3);
        let auto_md = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");

        let render_rows = |doc: &Pandoc, ctx: &mut Context| {
            let pdf = write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), ctx).unwrap();
            all_header_rect_rows(&pdf)
        };
        let assert_pair = |label: &str, row: &[f64], w0: f64, w1: f64| {
            assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
            assert!(
                (row[0] - w0).abs() < 0.5 && (row[1] - w1).abs() < 0.5,
                "{label}: expected [{w0}, {w1}], got {row:?}"
            );
        };
        let assert_auto = |label: &str, row: &[f64]| {
            assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
            assert!(
                (row[0] - 26.15).abs() < 0.5 && (row[1] - 441.85).abs() < 0.5,
                "{label}: expected [26.15, 441.85], got {row:?}"
            );
        };

        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let auto_doc = read_text("markdown", &auto_md, &mut ctx);
        let auto_json = weavon::ast::json::to_json(&auto_doc);
        let manual_doc = read_text("json", &auto_json, &mut Context::pure());

        let cloned = auto_doc.clone();
        assert_auto("rust-clone", &render_rows(&cloned, &mut ctx)[0]);

        let mut edited_text = auto_doc.clone();
        if let Block::Table(table) = &mut edited_text.blocks[0] {
            table.bodies[0].body[0].cells[0].content =
                vec![Block::Plain(vec![Inline::Str("Y".into())])];
        }
        assert_auto(
            "rust-clone-edit-text",
            &render_rows(&edited_text, &mut ctx)[0],
        );

        let mut edited_ratio = auto_doc.clone();
        if let Block::Table(table) = &mut edited_ratio.blocks[0] {
            table.col_specs[0].width = ColWidth::ColWidth(0.3);
            table.col_specs[1].width = ColWidth::ColWidth(0.7);
        }
        assert_pair(
            "rust-clone-edit-ratio",
            &render_rows(&edited_ratio, &mut ctx)[0],
            140.4,
            327.6,
        );

        let mut replaced = auto_doc.clone();
        replaced.blocks[0] = manual_doc.blocks[0].clone();
        assert_pair(
            "rust-clone-replace",
            &render_rows(&replaced, &mut ctx)[0],
            234.0,
            234.0,
        );

        let manual_clone = manual_doc.clone();
        assert_pair(
            "rust-manual-clone",
            &render_rows(&manual_clone, &mut ctx)[0],
            234.0,
            234.0,
        );

        #[cfg(feature = "lua")]
        {
            use weavon_lua::{FilterEnvironment, LuaFilter, Mode, apply_filter};

            let mut env = FilterEnvironment::new("pdf");
            env.mode = Mode::Full;
            env.readers = weavon::formats::reader;
            let run_lua = |doc: &mut Pandoc, code: &str, ctx: &mut Context| {
                apply_filter(
                    doc,
                    &LuaFilter {
                        path: "filter.lua",
                        source: code.as_bytes(),
                    },
                    &env,
                    ctx,
                )
                .unwrap();
            };

            let insert_lua = format!(
                "function Pandoc(d) local x = pandoc.read([[{}]], 'markdown') d.blocks:insert(x.blocks[1]) return d end",
                auto_md.trim_end()
            );
            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut md_doc = read_text("markdown", &auto_md, &mut ctx);
            run_lua(&mut md_doc, &insert_lua, &mut ctx);
            let rows = render_rows(&md_doc, &mut ctx);
            assert_eq!(rows.len(), 2);
            assert_auto("lua-read-insert-0", &rows[0]);
            assert_auto("lua-read-insert-1", &rows[1]);

            let return_lua = format!(
                "function Pandoc(d) return pandoc.read([[{}]], 'markdown') end",
                auto_md.trim_end()
            );
            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut json_doc = read_text("json", &auto_json, &mut ctx);
            run_lua(&mut json_doc, &return_lua, &mut ctx);
            assert_auto("lua-read-return", &render_rows(&json_doc, &mut ctx)[0]);

            let discard_lua = format!(
                "function Pandoc(d) local _ = pandoc.read([[{}]], 'markdown') return d end",
                auto_md.trim_end()
            );
            let mut ctx = Context::pure().with_compat(CompatMode::Native);
            let mut json_doc = read_text("json", &auto_json, &mut ctx);
            run_lua(&mut json_doc, &discard_lua, &mut ctx);
            assert_pair(
                "lua-read-discard-json",
                &render_rows(&json_doc, &mut ctx)[0],
                234.0,
                234.0,
            );
        }
    });
}

#[test]
fn yaml_bibliography_preserves_auto_table_widths_across_cli_lua_and_book() {
    let bin = env!("CARGO_BIN_EXE_weavon");
    let dir = std::env::temp_dir().join(format!("weavon-yaml-bib-auto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).unwrap();

    let prose =
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3);
    let tables = format!(
        "| Left | Right |\n| ---- | ----- |\n| X | {prose} |\n| A | AutoRow |\n\n\
         Between.\n\n\
         | Left | Right |\n| -------- | ---------- |\n| X | {prose} |\n| E | ExactRow |\n"
    );
    let refs_yaml = concat!(
        "references:\n",
        "- id: thing\n",
        "  title: ExampleBook\n",
        "  type: book\n",
        "  author:\n",
        "  - family: Jones\n",
        "    given: John\n",
        "  issued: 2022\n",
    );
    let cited_md = format!("---\nbibliography: refs.yaml\n---\n\n{tables}\nSee [@thing].\n");
    std::fs::write(dir.join("refs.yaml"), refs_yaml).unwrap();
    std::fs::write(dir.join("src.md"), &cited_md).unwrap();
    #[cfg(feature = "lua")]
    std::fs::write(
        dir.join("cite.lua"),
        "function Pandoc(d) return pandoc.utils.citeproc(d) end\n",
    )
    .unwrap();
    std::fs::write(dir.join("extra-meta.yaml"), "subtitle: A Subtitle\n").unwrap();

    let assert_pair = |label: &str, row: &[f64], w0: f64, w1: f64| {
        assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
        assert!(
            (row[0] - w0).abs() < 0.5 && (row[1] - w1).abs() < 0.5,
            "{label}: expected [{w0}, {w1}], got {row:?}"
        );
    };

    for (label, args) in [
        (
            "cli-yaml-citeproc",
            vec!["--no-config", "src.md", "--citeproc", "-o", "cli.pdf"],
        ),
        #[cfg(feature = "lua")]
        (
            "lua-yaml-citeproc",
            vec![
                "--no-config",
                "src.md",
                "--lua-filter",
                "cite.lua",
                "-o",
                "lua.pdf",
            ],
        ),
        (
            "cli-metadata-file",
            vec![
                "--no-config",
                "src.md",
                "--metadata-file",
                "extra-meta.yaml",
                "--citeproc",
                "-o",
                "meta.pdf",
            ],
        ),
    ] {
        let out = weavon_command(bin, &dir, &dir)
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{label} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let pdf_bytes = std::fs::read(dir.join(args.last().unwrap())).unwrap();
        let surface = weavon_pdf::extract_pdf_audit_surface(&pdf_bytes).unwrap();
        assert!(
            surface
                .page_texts
                .iter()
                .any(|(_, text)| text.contains("ExampleBook")),
            "{label} must render the YAML bibliography entry"
        );
        let rows = all_header_rect_rows(&pdf_bytes);
        assert_eq!(rows.len(), 2, "{label}: expected 2 tables, got {rows:?}");
        assert_pair(&format!("{label}-auto"), &rows[0], 26.15, 441.85);
        assert_pair(&format!("{label}-exact"), &rows[1], 208.0, 260.0);
    }

    let book_dir = dir.join("book");
    std::fs::create_dir_all(&book_dir).unwrap();
    std::fs::write(book_dir.join("refs.yaml"), refs_yaml).unwrap();
    std::fs::write(
        book_dir.join("weavon.yaml"),
        concat!(
            "title: Example\n",
            "chapters:\n",
            "  - ch.md\n",
            "  - note.md\n",
            "targets:\n",
            "  - html\n",
            "  - pdf\n",
            "bibliography: refs.yaml\n",
            "citeproc: true\n",
        ),
    )
    .unwrap();
    std::fs::write(
        book_dir.join("ch.md"),
        format!("# Title\n\n{tables}\nSee [@thing].\n"),
    )
    .unwrap();
    std::fs::write(book_dir.join("note.md"), "# End\n").unwrap();

    let mut book_pdfs = Vec::new();
    for pass in 0..2 {
        let out = weavon_command(bin, &book_dir, &dir)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .args(["build", "--config", "weavon.yaml", "--diagnostics=json"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "book yaml build pass {pass} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        let expected_cache = if pass == 0 {
            "\"ast\":{\"hits\":0,\"misses\":2}"
        } else {
            "\"ast\":{\"hits\":2,\"misses\":0}"
        };
        assert!(
            stdout.contains(expected_cache),
            "book pass {pass} expected {expected_cache}, got: {stdout}"
        );
        let book_pdf = std::fs::read(book_dir.join("dist/book.pdf")).unwrap();
        let surface = weavon_pdf::extract_pdf_audit_surface(&book_pdf).unwrap();
        assert!(
            surface
                .page_texts
                .iter()
                .any(|(_, text)| text.contains("ExampleBook")),
            "book build pass {pass} must render the YAML bibliography entry"
        );
        let rows = all_header_rect_rows(&book_pdf);
        assert_eq!(
            rows.len(),
            2,
            "book-yaml pass {pass}: expected 2 tables, got {rows:?}"
        );
        assert_pair(&format!("book-yaml-auto-{pass}"), &rows[0], 25.32, 298.68);
        assert_pair(&format!("book-yaml-exact-{pass}"), &rows[1], 144.0, 180.0);
        book_pdfs.push(book_pdf);
    }
    assert_eq!(
        book_pdfs[0], book_pdfs[1],
        "cold and warm cached book builds must produce byte-identical PDFs"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn col_specs_value_provenance_survives_reuse_swaps_overwrites_reboxing_and_deref_mut() {
    use weavon::ast::{Block, ColWidth, Pandoc, Table};

    let prose =
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3);
    let auto_md = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");

    fn table_of(doc: &Pandoc) -> &Table {
        let Block::Table(table) = &doc.blocks[0] else {
            panic!("expected leading table");
        };
        table
    }
    let ptr_of = |doc: &Pandoc| std::ptr::from_ref(table_of(doc)) as usize;
    let render_rows = |doc: &Pandoc, ctx: &mut Context| {
        let pdf = write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), ctx).unwrap();
        all_header_rect_rows(&pdf)
    };
    let assert_pair = |label: &str, row: &[f64], w0: f64, w1: f64| {
        assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
        assert!(
            (row[0] - w0).abs() < 0.5 && (row[1] - w1).abs() < 0.5,
            "{label}: expected [{w0}, {w1}], got {row:?}"
        );
    };

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut orig = read_text("markdown", &auto_md, &mut ctx);
    let json = weavon::ast::json::to_json(&orig);
    let copies: Vec<_> = (0..32).map(|_| orig.clone()).collect();
    let freed_addrs: Vec<_> = copies.iter().map(ptr_of).collect();
    drop(copies);
    let mut keep = Vec::new();
    let mut manual_hit = None;
    for _ in 0..256 {
        let manual = weavon::ast::json::from_json(&json).unwrap();
        assert_eq!(orig, manual);
        assert!(!table_of(&manual).col_specs.is_automatic());
        if freed_addrs.contains(&ptr_of(&manual)) {
            manual_hit = Some(manual);
            break;
        }
        keep.push(manual);
    }
    let manual = manual_hit.unwrap_or_else(|| keep.pop().unwrap());
    let mut manual_clone = manual.clone();
    assert!(!table_of(&manual_clone).col_specs.is_automatic());
    orig.blocks.append(&mut manual_clone.blocks);
    let rows = render_rows(&orig, &mut ctx);
    assert_eq!(rows.len(), 2);
    assert_pair("reuse-original-auto", &rows[0], 26.15, 441.85);
    assert_pair("reuse-json-explicit", &rows[1], 234.0, 234.0);

    let mut ctx_a = Context::pure().with_compat(CompatMode::Native);
    let src_a = read_text("markdown", &auto_md, &mut ctx_a);
    let mut ctx_b = Context::pure().with_compat(CompatMode::Native);
    let src_b = read_text("markdown", &auto_md, &mut ctx_b);
    let dropped_a: Vec<_> = (0..64).map(|_| src_a.clone()).collect();
    let freed_a: Vec<_> = dropped_a.iter().map(ptr_of).collect();
    drop(dropped_a);
    let mut reader_docs = Vec::new();
    let mut reader_manual = None;
    for _ in 0..128 {
        let decoded = read_text("json", &json, &mut Context::pure());
        assert_eq!(decoded, src_a);
        assert!(!table_of(&decoded).col_specs.is_automatic());
        if freed_a.contains(&ptr_of(&decoded)) {
            reader_manual = Some(decoded);
            break;
        }
        reader_docs.push(decoded);
    }
    let reader_manual = reader_manual.unwrap_or_else(|| reader_docs.pop().unwrap());
    assert_pair(
        "json-reader-reuse-in-a",
        &render_rows(&reader_manual, &mut ctx_a)[0],
        234.0,
        234.0,
    );
    assert_pair(
        "json-reader-reuse-clone-in-a",
        &render_rows(&reader_manual.clone(), &mut ctx_a)[0],
        234.0,
        234.0,
    );
    assert_pair(
        "src-a-still-auto",
        &render_rows(&src_a, &mut ctx_a)[0],
        26.15,
        441.85,
    );
    assert_pair(
        "src-b-still-auto",
        &render_rows(&src_b, &mut ctx_b)[0],
        26.15,
        441.85,
    );

    let mut fresh_ctx = Context::pure().with_compat(CompatMode::Native);
    assert_pair(
        "auto-in-fresh-context",
        &render_rows(&src_a.clone(), &mut fresh_ctx)[0],
        26.15,
        441.85,
    );
    assert_pair(
        "manual-in-ctx-b",
        &render_rows(&reader_manual, &mut ctx_b)[0],
        234.0,
        234.0,
    );

    let mut auto_box = Box::new(table_of(&src_a).clone());
    let mut manual_box = Box::new(table_of(&reader_manual).clone());
    std::mem::swap(&mut *auto_box, &mut *manual_box);
    assert!(!auto_box.col_specs.is_automatic());
    assert!(manual_box.col_specs.is_automatic());
    let swapped_doc = Pandoc {
        blocks: vec![Block::Table(auto_box), Block::Table(manual_box)],
        ..Pandoc::default()
    };
    let swapped_rows = render_rows(&swapped_doc, &mut fresh_ctx);
    assert_pair("mem-swap-manual", &swapped_rows[0], 234.0, 234.0);
    assert_pair("mem-swap-auto", &swapped_rows[1], 26.15, 441.85);

    let reboxed = Box::new(table_of(&src_a).clone());
    let reboxed = Box::new(*reboxed);
    assert!(reboxed.col_specs.is_automatic());
    let reboxed_doc = Pandoc {
        blocks: vec![Block::Table(reboxed)],
        ..Pandoc::default()
    };
    assert_pair(
        "reboxed-auto",
        &render_rows(&reboxed_doc, &mut fresh_ctx)[0],
        26.15,
        441.85,
    );

    let mut overwritten_box = Box::new(table_of(&src_a).clone());
    *overwritten_box = table_of(&reader_manual).clone();
    assert!(!overwritten_box.col_specs.is_automatic());
    let overwritten_doc = Pandoc {
        blocks: vec![Block::Table(overwritten_box)],
        ..Pandoc::default()
    };
    assert_pair(
        "in-place-overwrite-manual",
        &render_rows(&overwritten_doc, &mut fresh_ctx)[0],
        234.0,
        234.0,
    );

    let mut equal_write = src_a.clone();
    if let Block::Table(table) = &mut equal_write.blocks[0] {
        table.col_specs[0].width = ColWidth::ColWidth(0.5);
        assert!(!table.col_specs.is_automatic());
    }
    assert_pair(
        "deref-mut-equal-write",
        &render_rows(&equal_write, &mut fresh_ctx)[0],
        234.0,
        234.0,
    );

    let auto_table = table_of(&src_a);
    let carried = Table {
        col_specs: auto_table.col_specs.clone(),
        ..auto_table.clone()
    };
    let explicit = Table {
        col_specs: auto_table.col_specs.to_vec().into(),
        ..auto_table.clone()
    };
    assert!(carried.col_specs.is_automatic());
    assert!(!explicit.col_specs.is_automatic());
    let copy_doc = Pandoc {
        blocks: vec![
            Block::Table(Box::new(carried)),
            Block::Table(Box::new(explicit)),
        ],
        ..Pandoc::default()
    };
    let copy_rows = render_rows(&copy_doc, &mut fresh_ctx);
    assert_pair("struct-clone-auto", &copy_rows[0], 26.15, 441.85);
    assert_pair("struct-to-vec-explicit", &copy_rows[1], 234.0, 234.0);
}

#[test]
fn footnote_tables_preserve_auto_widths_without_repeating_headers_or_clipping() {
    let bin = env!("CARGO_BIN_EXE_weavon");
    let dir = std::env::temp_dir().join(format!("weavon-footnote-tables-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).unwrap();

    let cell = "many simple words in this cell ".repeat(8);
    let single_md = format!(
        "# Title\n\nFootnote[^1].\n\n[^1]: Note\n\n    | L | R |\n    | --- | --- |\n    | X | {cell}EndBravo |\n"
    );
    let mixed_md = format!(
        "# Title\n\nFootnote[^1].\n\n[^1]: Note\n\n\
         \x20   | L | R |\n\
         \x20   | --- | --- |\n\
         \x20   | X | {cell}EndAlpha |\n\n\
         \x20   Between\n\n\
         \x20   | L | R |\n\
         \x20   | --- | --------- |\n\
         \x20   | X | {cell}EndBravo |\n"
    );
    std::fs::write(dir.join("single.md"), &single_md).unwrap();
    std::fs::write(dir.join("mixed.md"), &mixed_md).unwrap();

    let assert_pair = |label: &str, row: &[f64], w0: f64, w1: f64| {
        assert_eq!(row.len(), 2, "{label}: expected 2 columns, got {row:?}");
        assert!(
            (row[0] - w0).abs() < 0.5 && (row[1] - w1).abs() < 0.5,
            "{label}: expected [{w0}, {w1}], got {row:?}"
        );
    };
    let min_y = |pdf: &[u8]| {
        pdf_text_origins(pdf)
            .into_iter()
            .map(|(_, y)| y)
            .fold(f64::INFINITY, f64::min)
    };
    let min_body_y = |pdf: &[u8]| {
        let body = inflate_pdf_streams(pdf);
        let needle = "BT 0.1 0.1 0.12 rg ";
        body.match_indices(needle)
            .filter_map(|(at, _)| {
                let (coords, _) = body[at + needle.len()..].split_once(" Td ")?;
                let y: f64 = coords.split_whitespace().nth(1)?.parse().ok()?;
                Some(y)
            })
            .fold(f64::INFINITY, f64::min)
    };
    let full_text = |pdf: &[u8]| {
        let surface = weavon_pdf::extract_pdf_audit_surface(pdf).unwrap();
        surface
            .page_texts
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n")
    };

    for (label, input, extra_args, expected_rows, markers, expected_many, margin_floor) in [
        (
            "single-book",
            "single.md",
            vec!["--pdf-preset=book"],
            vec![(14.30, 287.70)],
            vec!["EndBravo"],
            8usize,
            Some(54.0),
        ),
        (
            "single-default",
            "single.md",
            vec![],
            vec![(14.60, 431.40)],
            vec!["EndBravo"],
            8usize,
            None,
        ),
        (
            "mixed-book",
            "mixed.md",
            vec!["--pdf-preset=book"],
            vec![(14.30, 287.70), (75.50, 226.50)],
            vec!["EndAlpha", "EndBravo"],
            16usize,
            Some(54.0),
        ),
    ] {
        let out_name = format!("{label}.pdf");
        let out = weavon_command(bin, &dir, &dir)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .arg("--no-config")
            .arg(input)
            .args(&extra_args)
            .args(["-o", &out_name])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{label} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let pdf = std::fs::read(dir.join(&out_name)).unwrap();
        let rows = all_header_rect_rows(&pdf);
        assert_eq!(
            rows.len(),
            expected_rows.len(),
            "{label}: expected {} header row(s), got {}: {rows:?}",
            expected_rows.len(),
            rows.len()
        );
        for (idx, (w0, w1)) in expected_rows.iter().enumerate() {
            assert_pair(&format!("{label}-row-{idx}"), &rows[idx], *w0, *w1);
        }
        let lowest = min_y(&pdf);
        let lowest_body = min_body_y(&pdf);
        if let Some(floor) = margin_floor {
            assert!(
                lowest > floor,
                "{label}: lowest text baseline {lowest:.2} pt fell at or below {floor} pt"
            );
        } else {
            assert!(
                lowest > 0.0,
                "{label}: lowest text baseline {lowest:.2} pt fell at or below 0 pt"
            );
            assert!(
                lowest_body > 72.0,
                "{label}: lowest body/note baseline {lowest_body:.2} pt fell at or below 72 pt"
            );
        }
        let text = full_text(&pdf);
        for marker in markers {
            assert!(
                text.contains(marker),
                "{label}: missing marker {marker} in extracted text"
            );
        }
        assert_eq!(
            text.matches("many").count(),
            expected_many,
            "{label}: expected {expected_many} occurrences of 'many'"
        );
    }

    for (label, chapter, expected_rows, markers) in [
        (
            "book-single",
            &single_md,
            vec![(14.30, 287.70)],
            vec!["EndBravo"],
        ),
        (
            "book-mixed",
            &mixed_md,
            vec![(14.30, 287.70), (75.50, 226.50)],
            vec!["EndAlpha", "EndBravo"],
        ),
    ] {
        let book_dir = dir.join(label);
        std::fs::create_dir_all(&book_dir).unwrap();
        std::fs::write(
            book_dir.join("weavon.yaml"),
            "title: Example\nchapters:\n  - a.md\n  - b.md\ntargets:\n  - pdf\n",
        )
        .unwrap();
        std::fs::write(book_dir.join("a.md"), chapter).unwrap();
        std::fs::write(book_dir.join("b.md"), "# End\n\nEndMarker\n").unwrap();
        let mut pdfs = Vec::new();
        for pass in 0..2 {
            let out = weavon_command(bin, &book_dir, &dir)
                .env("SOURCE_DATE_EPOCH", "1700000000")
                .args(["build", "--config", "weavon.yaml", "--diagnostics=json"])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{label} pass {pass} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8(out.stdout).unwrap();
            let expected_cache = if pass == 0 {
                "\"ast\":{\"hits\":0,\"misses\":2}"
            } else {
                "\"ast\":{\"hits\":2,\"misses\":0}"
            };
            assert!(
                stdout.contains(expected_cache),
                "{label} pass {pass}: expected {expected_cache}, got {stdout}"
            );
            let pdf = std::fs::read(book_dir.join("dist/book.pdf")).unwrap();
            let rows = all_header_rect_rows(&pdf);
            assert_eq!(
                rows.len(),
                expected_rows.len(),
                "{label} pass {pass}: expected {} header row(s), got {}: {rows:?}",
                expected_rows.len(),
                rows.len()
            );
            for (idx, (w0, w1)) in expected_rows.iter().enumerate() {
                assert_pair(&format!("{label}-{pass}-row-{idx}"), &rows[idx], *w0, *w1);
            }
            let lowest = min_y(&pdf);
            assert!(
                lowest > 54.0,
                "{label} pass {pass}: lowest text baseline {lowest:.2} pt fell at or below 54 pt"
            );
            let text = full_text(&pdf);
            for marker in &markers {
                assert!(
                    text.contains(marker),
                    "{label} pass {pass}: missing {marker}"
                );
            }
            pdfs.push(pdf);
        }
        assert_eq!(
            pdfs[0], pdfs[1],
            "{label}: cold and warm cached book builds must be byte-identical"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
