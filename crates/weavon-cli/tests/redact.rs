//! `weavon redact` never writes over the file that it reads.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use weavon_archive::media::base64_encode;
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-redact-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("in.md"), SOURCE).unwrap();
        Work(dir)
    }

    fn redact(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .arg("redact")
            .args(args)
            .output()
            .unwrap()
    }

    fn assert_refused(&self, input: &str, output: &str, more: &[&str]) {
        let args = [&[input, "-o", output], more].concat();
        let out = self.redact(&args);
        assert_eq!(out.status.code(), Some(6), "{args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().trim_end(),
            "The output would replace the input.",
            "{args:?}"
        );
        assert_eq!(fs::read_to_string(self.0.join("in.md")).unwrap(), SOURCE);
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str = "Write to jane@example.org now.\n";

#[test]
fn an_output_that_names_the_input_is_refused() {
    let work = Work::new("same");
    let full = work.0.join("in.md");
    for output in ["in.md", "./in.md", "sub/../in.md", full.to_str().unwrap()] {
        work.assert_refused("in.md", output, &[]);
        work.assert_refused("in.md", output, &["--verify"]);
    }
}

#[cfg(unix)]
#[test]
fn an_output_that_reaches_the_input_through_a_link_is_refused() {
    let work = Work::new("link");
    std::os::unix::fs::symlink("in.md", work.0.join("link.md")).unwrap();
    std::os::unix::fs::symlink("..", work.0.join("sub/up")).unwrap();
    fs::hard_link(work.0.join("in.md"), work.0.join("hard.md")).unwrap();
    for output in ["link.md", "sub/up/in.md", "hard.md"] {
        work.assert_refused("in.md", output, &[]);
    }
    work.assert_refused("link.md", "in.md", &[]);
}

#[test]
fn another_output_and_standard_output_hold_the_redacted_text() {
    let work = Work::new("other");
    let out = work.redact(&["in.md", "-o", "out.md"]);
    assert!(out.status.success(), "{out:?}");
    let written = fs::read_to_string(work.0.join("out.md")).unwrap();
    assert!(!written.contains("jane@example.org"), "{written}");
    let out = work.redact(&["in.md", "-o", "-"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), written);
    assert_eq!(fs::read_to_string(work.0.join("in.md")).unwrap(), SOURCE);
}

#[test]
fn a_redacted_pdf_keeps_the_page_settings_of_the_document() {
    let work = Work::new("pdf-page");
    let source = "---\npapersize: a5\npdf-watermark: FALCON draft\n---\n\nText of FALCON.\n";
    fs::write(work.0.join("in.md"), source).unwrap();
    let mut args = vec!["in.md", "--profile", "pii", "--term", "FALCON"];
    args.extend(["-o", "out.pdf", "--verify"]);
    let out = work.redact(&args);
    assert!(out.status.success(), "{out:?}");
    let pdf = fs::read(work.0.join("out.pdf")).unwrap();
    let pdf = String::from_utf8_lossy(&pdf);
    assert!(pdf.contains("/MediaBox [0 0 419.53 595.28]"), "{pdf}");
}

const DOCX_PARTS: [(&str, &str); 4] = [
    (
        "_rels/.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
    ),
    (
        "word/document.xml",
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body text.</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="900000" cy="900000"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="s1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#,
    ),
    (
        "word/_rels/document.xml.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="s1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/used.svg"/></Relationships>"#,
    ),
    (
        "word/media/used.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><path d="M1.5.3.2.4"/><text>FALCON</text></svg>"#,
    ),
];

impl Work {
    fn docx(&self, name: &str, more: &[(&str, &str)]) {
        let mut zip = ArchiveWriter::new();
        for (part, text) in DOCX_PARTS.iter().chain(more) {
            zip.write_deflated(part, text.as_bytes()).unwrap();
        }
        fs::write(self.0.join(name), zip.finish().unwrap()).unwrap();
    }

    fn stderr(&self, args: &[&str], code: i32) -> String {
        let out = self.redact(args);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {stderr}");
        stderr
    }
}

#[test]
fn a_docx_names_the_embedded_files_and_svg_images_that_it_omits() {
    let work = Work::new("omitted");
    work.docx(
        "in.docx",
        &[
            ("word/embeddings/sheet.xlsx", "FALCON"),
            ("word/media/unused.svg", "<svg/>"),
        ],
    );
    let stderr = work.stderr(&["in.docx", "--term", "FALCON", "-o", "out.docx"], 0);
    assert!(
        stderr.contains("1 embedded file(s) and 1 SVG image(s)"),
        "{stderr}"
    );
    let out = work.redact(&["in.docx", "--dry-run", "--report", "json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["omitted_parts"]["embedded_files"], 1, "{report}");
    assert_eq!(report["omitted_parts"]["svg_images"], 1, "{report}");

    work.docx("plain.docx", &[]);
    let stderr = work.stderr(&["plain.docx", "--term", "FALCON", "-o", "out.docx"], 0);
    assert!(!stderr.contains("omits"), "{stderr}");
}

#[test]
fn a_term_in_an_svg_image_of_a_docx_is_redacted_and_the_drawing_stays() {
    let work = Work::new("svg");
    work.docx("in.docx", &[]);
    work.stderr(
        &["in.docx", "--term", "FALCON", "--verify", "-o", "out.docx"],
        0,
    );
    let bytes = fs::read(work.0.join("out.docx")).unwrap();
    let mut zip = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let name = zip
        .entry_names()
        .into_iter()
        .find(|name| name.ends_with(".svg"))
        .unwrap()
        .to_owned();
    let svg = String::from_utf8(zip.read(&name).unwrap().unwrap().to_vec()).unwrap();
    assert!(
        svg.contains(r#"<path d="M1.5.3.2.4"/><text>[REDACTED]</text>"#),
        "{svg}"
    );
}

#[test]
fn a_format_that_redaction_cannot_write_gets_a_plain_error() {
    let work = Work::new("format");
    for args in [
        &["in.md", "-o", "out.xlsx"][..],
        &["in.md", "-t", "xlsx"],
        &["in.md", "-t", "xlsx", "--verify", "-o", "out.bin"],
    ] {
        assert_eq!(
            work.stderr(args, 6),
            "weavon redact cannot write xlsx. Use -o or -t with a format such as docx, pdf, html or markdown.\n",
            "{args:?}"
        );
    }
    assert!(!work.0.join("out.xlsx").exists());
    let stderr = work.stderr(&["in.md", "-t", "docux"], 22);
    assert!(stderr.contains("Did you mean 'docx'?"), "{stderr}");
}

#[test]
fn a_docx_names_the_charts_smartart_and_macros_that_it_omits() {
    let work = Work::new("omitted-parts");
    work.docx(
        "in.docx",
        &[
            ("word/charts/chart1.xml", "<c/>"),
            ("word/charts/_rels/chart1.xml.rels", "<r/>"),
            ("word/diagrams/data1.xml", "<d/>"),
            ("word/diagrams/layout1.xml", "<d/>"),
            ("word/vbaProject.bin", "FALCON"),
            ("word/vbaData.xml", "<v/>"),
            ("word/_rels/vbaProject.bin.rels", "<r/>"),
        ],
    );
    let stderr = work.stderr(&["in.docx", "-o", "out.docx"], 0);
    assert!(
        stderr.contains("1 chart part(s), 2 SmartArt part(s) and 2 macro part(s)"),
        "{stderr}"
    );
    let out = work.redact(&["in.docx", "--dry-run", "--report", "json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for (key, count) in [("charts", 1), ("smartart", 2), ("macros", 2)] {
        assert_eq!(report["omitted_parts"][key], count, "{report}");
    }
    let out = work.redact(&["in.docx", "--dry-run", "--report", "text"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Omitted SmartArt parts 2\n"), "{text}");
}

#[test]
fn an_image_that_redaction_cannot_check_is_named_and_does_not_pass_verify() {
    let work = Work::new("unchecked");
    let image = |file: &str, bytes: &[u8]| {
        let mut zip = ArchiveWriter::new();
        for (part, text) in &DOCX_PARTS[..3] {
            let text = text.replace("media/used.svg", &format!("media/{file}"));
            zip.write_deflated(part, text.as_bytes()).unwrap();
        }
        zip.write_deflated(&format!("word/media/{file}"), bytes)
            .unwrap();
        fs::write(work.0.join("in.docx"), zip.finish().unwrap()).unwrap();
    };
    let unchecked = || {
        let out = work.redact(&["in.docx", "--dry-run", "--report", "json"]);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        report["unchecked_images"].clone()
    };
    let verify = |output: &str, code: i32| {
        let _ = fs::remove_file(work.0.join(output));
        let args = ["in.docx", "--term", "FALCON", "--verify", "-o", output];
        let stderr = work.stderr(&args, code);
        assert_eq!(work.0.join(output).exists(), code == 0, "{stderr}");
        stderr
    };

    for file in ["a.emf", "a.wmf", "a.tiff", "a.webp", "a.bmp"] {
        image(file, b"FALCON");
        let stderr = work.stderr(&["in.docx", "--profile", "metadata", "-o", "out.docx"], 0);
        assert!(stderr.contains("cannot check 1 image(s)"), "{stderr}");
        assert_eq!(unchecked(), 1, "{file}");
        for output in ["verified.docx", "verified.md"] {
            let stderr = verify(output, 1);
            assert!(stderr.contains("AUDIT_INCOMPLETE"), "{file}: {stderr}");
        }
    }

    image("a.gif", b"GIF89a\x01\x00\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b");
    assert_eq!(unchecked(), 0);
    for output in ["verified.docx", "verified.md"] {
        let stderr = verify(output, 0);
        assert!(!stderr.contains("cannot check"), "{stderr}");
    }
}

const CLEAN_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";
const TIFF: &[u8] = b"II*\x00\x08\x00\x00\x00 FALCON";

fn svg_base64(content: &str) -> String {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9">{content}</svg>"#);
    base64_encode(svg.as_bytes())
}

impl Work {
    fn verify_markup(&self, markup: &str, code: i32) -> String {
        fs::write(self.0.join("page.md"), format!("Text.\n\n{markup}\n")).unwrap();
        let mut report = String::new();
        for output in ["page.out.html", "page.out.md"] {
            let _ = fs::remove_file(self.0.join(output));
            let args = [
                "page.md", "--term", "FALCON", "--verify", "--report", "json", "-o", output,
            ];
            let out = self.redact(&args);
            report = String::from_utf8(out.stdout).unwrap();
            assert_eq!(out.status.code(), Some(code), "{markup}: {report}");
            assert_eq!(self.0.join(output).exists(), code == 0, "{markup}");
        }
        report
    }
}

#[test]
fn verify_reads_the_bytes_of_a_data_uri_and_not_its_media_type() {
    let work = Work::new("uri-bytes");
    let png =
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0atEXtA\x00FALCON!!\x00\x00\x00\x00\x00\x00\x00\x00IEND\xae\x42\x60\x82";
    let jpeg = b"\xff\xd8\xff\xe1\x00\x0eExif\x00\x00FALCON\xff\xd9";
    for (bytes, category) in [
        (&png[..], "IMAGE_METADATA"),
        (&jpeg[..], "IMAGE_METADATA"),
        (TIFF, "AUDIT_INCOMPLETE"),
        (b"<html/>", "AUDIT_INCOMPLETE"),
    ] {
        let uri = format!("data:image/svg+xml;base64,{}", base64_encode(bytes));
        let report = work.verify_markup(&format!(r#"<img src="{uri}" />"#), 1);
        assert!(report.contains(category), "{report}");
    }
    let gif = base64_encode(CLEAN_GIF);
    for uri in [
        format!("data:image/svg+xml;base64,{gif}"),
        format!("data:image/svg+xml;base64,{}", svg_base64("<g/>")),
        "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E".to_owned(),
    ] {
        work.verify_markup(&format!(r#"<img src="{uri}" />"#), 0);
    }
    let percent: String = CLEAN_GIF.iter().map(|b| format!("%{b:02X}")).collect();
    let tiff = base64_encode(TIFF);
    for first in [
        format!("data:image/gif;base64,{gif}"),
        format!("data:image/gif,{percent}"),
        "data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'/%3E".to_owned(),
    ] {
        for (second, code) in [(&gif, 0), (&tiff, 1)] {
            let list = format!("{first} 1x, data:image/gif;base64,{second} 2x");
            for equals in ["=", " = "] {
                work.verify_markup(&format!(r#"<img srcset{equals}"{list}" />"#), code);
            }
        }
    }
}

#[test]
fn verify_reads_the_text_and_the_images_of_an_svg_data_uri() {
    let work = Work::new("uri-svg");
    let nest = |inner: &str, levels: usize| {
        (0..levels).fold(inner.to_owned(), |uri, _| {
            let content = format!(r#"<image href="{uri}"/>"#);
            format!("data:image/svg+xml;base64,{}", svg_base64(&content))
        })
    };
    let img = |uri: &str| format!(r#"<img src="{uri}" />"#);
    for content in [
        "<text>FALCON</text>",
        "<text>FAL<tspan>CON</tspan></text>",
        "<!-- FALCON -->",
        r#"<path d="FALCON"/>"#,
        "<?note FALCON?>",
    ] {
        let uri = format!("data:image/svg+xml;base64,{}", svg_base64(content));
        work.verify_markup(&img(&uri), 1);
        work.verify_markup(&img(&nest(&uri, 2)), 1);
    }
    let tiff = format!("data:image/tiff;base64,{}", base64_encode(TIFF));
    let gif = format!("data:image/gif;base64,{}", base64_encode(CLEAN_GIF));
    for levels in [1, 3] {
        let report = work.verify_markup(&img(&nest(&tiff, levels)), 1);
        assert!(report.contains("AUDIT_INCOMPLETE"), "{report}");
        work.verify_markup(&img(&nest(&gif, levels)), 0);
    }
    let report = work.verify_markup(&img(&nest(&gif, 8)), 1);
    assert!(report.contains("AUDIT_INCOMPLETE"), "{report}");

    let drawing = r#"<g transform="matrix(1.5.3.2.4.1)"><path d="M 1.5.3.2"/><polygon points="555 123 4567"/></g>"#;
    let uri = format!("data:image/svg+xml;base64,{}", svg_base64(drawing));
    work.verify_markup(&img(&uri), 0);
}

#[test]
fn verify_finds_each_spelling_of_an_image_data_uri() {
    let work = Work::new("uri-spelling");
    let gif = base64_encode(CLEAN_GIF);
    let tiff = base64_encode(TIFF);
    for start in [
        "data:image/tiff;base64,",
        "DATA:image/tiff;base64,",
        "Data:IMAGE/TIFF;base64,",
        "data:image/tiff;BASE64,",
        "data:image/tiff;name=a;Base64,",
        "data:image/tiff; base64 ,",
        " data: image/tiff;base64,",
        "&#100;ata:image/tiff;base64,",
    ] {
        let markup = |data: &str| format!(r#"<img src="{start}{data}" />"#);
        let report = work.verify_markup(&markup(&tiff), 1);
        assert!(report.contains("AUDIT_INCOMPLETE"), "{start}: {report}");
        work.verify_markup(&markup(&gif), 0);
    }
    let report = work.verify_markup(r#"<img src="data:image/tiff;base64,SUkqAAgAAAA*" />"#, 1);
    assert!(report.contains("AUDIT_INCOMPLETE"), "{report}");
    work.verify_markup("The prefix `data:image/` starts an image.", 0);
}

#[test]
fn a_docx_names_the_parts_that_it_omits_in_each_letter_case() {
    let work = Work::new("omitted-case");
    work.docx(
        "in.docx",
        &[
            ("word/Header1.xml", "<h/>"),
            ("word/Footer1.xml", "<f/>"),
            ("customXML/item1.xml", "<c/>"),
            ("word/Charts/chart1.xml", "<c/>"),
            ("word/Charts/_Rels/chart1.xml.rels", "<r/>"),
            ("word/Diagrams/data1.xml", "<d/>"),
            ("word/VBAProject.bin", "FALCON"),
            ("word/activeX/activeX1.xml", "<a/>"),
            ("word/activeX/_rels/activeX1.xml.rels", "<r/>"),
            ("word/Embeddings/secret.xlsx", "FALCON"),
            ("word/Media/pic.SVG", "<svg/>"),
            ("docProps/thumbnail.jpeg", "FALCON"),
        ],
    );
    let out = work.redact(&["in.docx", "--dry-run", "--report", "json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["omitted_parts"],
        serde_json::json!({
            "headers": 1, "footers": 1, "custom_xml": 1, "charts": 1, "smartart": 1,
            "macros": 2, "embedded_files": 1, "svg_images": 1, "thumbnails": 1,
        }),
        "{report}"
    );

    let mut zip = ArchiveWriter::new();
    for (part, text) in DOCX_PARTS {
        let part = part.replace("media/used.svg", "Media/used.SVG");
        let text = text.replace("media/used.svg", "Media/used.SVG");
        zip.write_deflated(&part, text.as_bytes()).unwrap();
    }
    fs::write(work.0.join("used.docx"), zip.finish().unwrap()).unwrap();
    let out = work.redact(&["used.docx", "--dry-run", "--report", "json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["counts"], serde_json::json!({}), "{report}");
    assert_eq!(report["omitted_parts"]["svg_images"], 0, "{report}");
}

#[test]
fn the_json_report_warns_about_images_that_redaction_cannot_check() {
    let work = Work::new("json-warning");
    let report = |image: &[u8]| -> serde_json::Value {
        let mut zip = ArchiveWriter::new();
        for (part, text) in &DOCX_PARTS[..3] {
            let text = text.replace("media/used.svg", "media/a.tiff");
            zip.write_deflated(part, text.as_bytes()).unwrap();
        }
        zip.write_deflated("word/media/a.tiff", image).unwrap();
        fs::write(work.0.join("in.docx"), zip.finish().unwrap()).unwrap();
        let out = work.redact(&["in.docx", "--dry-run", "--report", "json"]);
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let unchecked = report(TIFF);
    assert_eq!(unchecked["unchecked_images"], 1, "{unchecked}");
    let warning = unchecked["warning"].as_str().expect("a warning");
    assert!(warning.contains("cannot check 1 image(s)"), "{warning}");
    assert_eq!(report(CLEAN_GIF).get("warning"), None);
}
