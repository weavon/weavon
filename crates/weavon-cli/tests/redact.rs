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

#[test]
fn a_redacted_pdf_uses_only_style_sheets_from_the_folder_of_the_document() {
    let work = Work::new("pdf-css");
    fs::create_dir(work.0.join("doc")).unwrap();
    let sheet = "@page { size: a5; }\n";
    fs::write(work.0.join("outside.css"), sheet).unwrap();
    fs::write(work.0.join("doc/inside.css"), sheet).unwrap();
    let absolute = work.0.join("outside.css");
    let mut sheets = vec![
        ("doc/inside.css", true),
        ("doc/../doc/inside.css", true),
        ("outside.css", false),
        ("doc/../outside.css", false),
        ("doc\\..\\outside.css", false),
        (absolute.to_str().unwrap(), false),
    ];
    if cfg!(unix) {
        #[cfg(unix)]
        std::os::unix::fs::symlink("../outside.css", work.0.join("doc/link.css")).unwrap();
        sheets.push(("doc/link.css", false));
    }
    for (value, inside) in sheets {
        let source = format!("---\npdf-css: {value:?}\n---\n\nText.\n");
        fs::write(work.0.join("doc/in.md"), source).unwrap();
        for verify in [&[][..], &["--verify"]] {
            let args = [
                &["doc/in.md", "--profile", "pii", "-o", "out.pdf"][..],
                verify,
            ]
            .concat();
            let out = work.redact(&args);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{value}: {stderr}");
            let pdf = fs::read(work.0.join("out.pdf")).unwrap();
            fs::remove_file(work.0.join("out.pdf")).unwrap();
            let styled = String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419.53 595.28]");
            assert_eq!(styled, inside, "{value}: {stderr}");
            assert_eq!(
                stderr.contains("W_PDF_CSS_UNAVAILABLE"),
                !inside,
                "{value}: {stderr}"
            );
        }
    }
}

#[test]
fn a_document_from_standard_input_reads_no_file_of_the_working_folder() {
    let work = Work::new("stdin-files");
    let sheet = "@page { size: a5; }\np { color: magenta; }\n";
    fs::write(work.0.join("outside.css"), sheet).unwrap();
    fs::write(work.0.join("outside.gif"), CLEAN_GIF).unwrap();
    let source = concat!(
        "---\ntitle: T\npdf-css: outside.css\ncss: outside.css\n",
        "cover-image: outside.gif\n---\n\nText. ![a](outside.gif)\n",
    );
    fs::write(work.0.join("in.md"), source).unwrap();
    for (input, reads) in [("in.md", true), ("-", false)] {
        for output in ["out.md", "out.pdf", "out.epub"] {
            let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
                .current_dir(&work.0)
                .env_remove("WEAVON_COMPAT")
                .args(["redact", input, "-f", "markdown", "--profile", "pii"])
                .args(["-o", output])
                .stdin(fs::File::open(work.0.join("in.md")).unwrap())
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            let written = fs::read(work.0.join(output)).unwrap_or_default();
            if output == "out.md" {
                let markdown = String::from_utf8_lossy(&written);
                assert!(out.status.success(), "{input}: {stderr}");
                assert_eq!(markdown.contains("data:image/gif"), reads, "{markdown}");
            } else if output == "out.pdf" {
                assert!(out.status.success(), "{input}: {stderr}");
                let pdf = String::from_utf8_lossy(&written);
                assert_eq!(pdf.contains("/MediaBox [0 0 419.53 595.28]"), reads);
                assert_eq!(stderr.contains("W_PDF_CSS_UNAVAILABLE"), !reads, "{stderr}");
            } else if reads {
                assert!(out.status.success(), "{stderr}");
                assert!(epub_parts(&written).contains("magenta"));
                assert!(epub_parts(&written).contains("GIF89a"));
            } else {
                assert!(!out.status.success());
                assert!(stderr.contains("outside.css"), "{stderr}");
                assert!(written.is_empty());
            }
            let _ = fs::remove_file(work.0.join(output));
        }
    }
}

fn epub_parts(bytes: &[u8]) -> String {
    let mut zip = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    (0..zip.len())
        .map(|index| String::from_utf8_lossy(&zip.read_index(index).unwrap()).into_owned())
        .collect()
}

#[test]
fn a_docx_with_an_encrypted_part_that_no_command_reads_is_refused() {
    let work = Work::new("encrypted-part");
    work.docx("plain.docx", &[("word/media/unused.bin", "data")]);
    let plain = fs::read(work.0.join("plain.docx")).unwrap();
    let at = |signature: &[u8]| {
        let mut headers = plain.windows(4).enumerate().rev();
        headers.find(|(_, bytes)| *bytes == signature).unwrap().0
    };
    let local = (at(b"PK\x03\x04") + 6, 1);
    let central = (at(b"PK\x01\x02") + 8, 1);
    let run = |compat: &[&str], args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .env_remove("WEAVON_COMPAT")
            .args(compat)
            .args(args)
            .output()
            .unwrap()
    };
    for (flags, code) in [
        (&[][..], 0),
        (&[local], 63),
        (&[central], 63),
        (&[local, central], 63),
    ] {
        let mut bytes = plain.clone();
        for &(offset, flag) in flags {
            bytes[offset] |= flag;
        }
        fs::write(work.0.join("in.docx"), bytes).unwrap();
        for args in [
            &["in.docx", "-t", "plain"][..],
            &["check", "in.docx"],
            &["redact", "in.docx", "-o", "out.md"],
        ] {
            let out = run(&[], args);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                out.status.code(),
                Some(if code != 0 && args[0] == "check" {
                    2
                } else {
                    code
                }),
                "{flags:?} {args:?}: {stderr}"
            );
            if args[0] == "redact" && code == 0 {
                fs::remove_file(work.0.join("out.md")).unwrap();
            }
            assert_eq!(stderr.contains("encrypted"), code != 0, "{stderr}");
        }
        let out = run(&["--compat=pandoc"], &["in.docx", "-t", "plain"]);
        assert_eq!(out.status.code(), Some(0), "{flags:?}: {out:?}");
    }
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
    let stderr = work.stderr(
        &["plain.docx", "--profile", "pii", "-o", "plain-out.docx"],
        0,
    );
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
            let text = text
                .replace("Body text.", "FALCON.")
                .replace("media/used.svg", &format!("media/{file}"));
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
        let _ = fs::remove_file(work.0.join("out.docx"));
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
const PNG_WITH_TEXT: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0atEXtA\x00FALCON!!\x00\x00\x00\x00\x00\x00\x00\x00IEND\xae\x42\x60\x82";
const JPEG_WITH_EXIF: &[u8] = b"\xff\xd8\xff\xe1\x00\x0eExif\x00\x00FALCON\xff\xd9";

/// `kind` is 1 for an icon and 2 for a cursor.
fn icon(kind: u8) -> Vec<u8> {
    let mut icon = vec![0, 0, kind, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0];
    icon.extend([40, 0, 0, 0, 22, 0, 0, 0]);
    icon.extend([0; 40]);
    icon
}

fn svg_base64(content: &str) -> String {
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9">{content}</svg>"#);
    base64_encode(svg.as_bytes())
}

impl Work {
    fn verify_markup(&self, markup: &str, code: i32) -> String {
        fs::write(self.0.join("page.md"), format!("FALCON.\n\n{markup}\n")).unwrap();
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
    for (bytes, category) in [
        (PNG_WITH_TEXT, "IMAGE_METADATA"),
        (JPEG_WITH_EXIF, "IMAGE_METADATA"),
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
fn verify_finds_an_image_in_a_data_uri_of_each_media_type() {
    let work = Work::new("uri-type");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><text>FALCON</text></svg>"#;
    let clean_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9"/>"#;
    for media_type in ["application/octet-stream", "x/y", "", "text/plain"] {
        let markup = |bytes: &[u8]| {
            let data = base64_encode(bytes);
            format!(r#"<img src="data:{media_type};base64,{data}" />"#)
        };
        for (bytes, category) in [
            (PNG_WITH_TEXT, "IMAGE_METADATA"),
            (JPEG_WITH_EXIF, "IMAGE_METADATA"),
            (TIFF, "AUDIT_INCOMPLETE"),
            (&b"MM\x00*\x00\x00\x00\x08"[..], "AUDIT_INCOMPLETE"),
            (b"RIFF\x04\x00\x00\x00WEBPVP8 ", "AUDIT_INCOMPLETE"),
            (svg.as_bytes(), "TERM"),
            (&icon(1), "AUDIT_INCOMPLETE"),
            (&icon(2), "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x18ftypavif\0\0\0\0mif1miaf", "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x18ftypavis\0\0\0\0isomiso8", "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x18ftypheic\0\0\0\0isomiso8", "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x18ftyphevx\0\0\0\0isomiso8", "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x18ftypisom\0\0\0\0msf1avif", "AUDIT_INCOMPLETE"),
            (b"\0\0\0\x01ftyp\0\0\0\0\0\0\0\x18avif", "AUDIT_INCOMPLETE"),
            (b"\xff\x0a\xfa\x1f FALCON", "AUDIT_INCOMPLETE"),
            (
                b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl ",
                "AUDIT_INCOMPLETE",
            ),
        ] {
            let report = work.verify_markup(&markup(bytes), 1);
            assert!(report.contains(category), "{media_type}: {report}");
        }
        let indices: Vec<u8> = (0..600u16).flat_map(u16::to_le_bytes).collect();
        for bytes in [
            CLEAN_GIF,
            clean_svg.as_bytes(),
            b"\x00\x01plain data",
            &indices,
            b"\0\0\x01\0\x02\0\0\0",
            b"\0\0\x01\0\0\0\0\0\x05\0\0\0\0\0\0\0\0\0\x09\0\0\0",
            b"\0\0\0\x18ftypisom\0\0\0\0isommp42 avif heic",
            b"The file type ftypavif names an image.",
            b"\xff\x0b",
        ] {
            work.verify_markup(&markup(bytes), 0);
        }
    }
    for uri in [
        "data:font/woff2;base64,d09GMgABAAAAAA==",
        "data:text/css,a%7B%7D",
        "data:,plain",
    ] {
        work.verify_markup(&format!(r#"<img src="{uri}" />"#), 0);
    }
    work.verify_markup(
        "The data: prefix starts an address, and data:text/plain, too.",
        0,
    );
}

#[test]
fn the_deep_scrub_of_a_docx_refuses_an_image_that_it_cannot_read() {
    let scrub = |name: &str, bytes: &[u8]| {
        let mut zip = ArchiveWriter::new();
        zip.write_deflated(name, bytes).unwrap();
        let docx = zip.finish().unwrap();
        weavon_cli::subcommands::redact::deep_scrub_docx(&docx, true)
    };
    let cut = |bytes: &'static [u8]| &bytes[..bytes.len() - 9];
    for (name, bytes) in [
        ("word/media/a.png", cut(PNG_WITH_TEXT)),
        ("word/media/a.bin", cut(PNG_WITH_TEXT)),
        ("word/media/a.jpg", cut(JPEG_WITH_EXIF)),
        ("word/media/a.gif", cut(CLEAN_GIF)),
        ("word/media/a.PNG", TIFF),
    ] {
        let error = scrub(name, bytes).unwrap_err().to_string();
        assert!(error.contains(name), "{error}");
    }
    for (name, bytes) in [
        ("word/media/a.gif", CLEAN_GIF),
        ("word/media/a.tiff", TIFF),
        ("word/media/a.emf", b"drawing"),
        ("word/media/a.svg", b"<svg/>"),
    ] {
        let docx = scrub(name, bytes).unwrap();
        assert!(!docx.is_empty(), "{name}");
    }
}

#[test]
fn verify_reads_the_images_inside_an_svg_image_of_a_docx() {
    let work = Work::new("docx-svg-image");
    let verify = |content: &str, code: i32| {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9">{content}</svg>"#);
        let mut zip = ArchiveWriter::new();
        for (part, text) in &DOCX_PARTS[..3] {
            zip.write_deflated(part, text.replace("Body text.", "FALCON.").as_bytes())
                .unwrap();
        }
        zip.write_deflated("word/media/used.svg", svg.as_bytes())
            .unwrap();
        fs::write(work.0.join("in.docx"), zip.finish().unwrap()).unwrap();
        let _ = fs::remove_file(work.0.join("out.docx"));
        let stderr = work.stderr(&["in.docx", "--profile", "metadata", "-o", "out.docx"], 0);
        let warns = stderr.contains("cannot check 1 image(s)");
        assert_eq!(warns, code != 0, "{stderr}");
        let args = ["in.docx", "--term", "FALCON", "--verify", "-o", "out.docx"];
        fs::remove_file(work.0.join("out.docx")).unwrap();
        let stderr = work.stderr(&args, code);
        assert_eq!(work.0.join("out.docx").exists(), code == 0, "{stderr}");
        stderr
    };
    let image = |media_type: &str, bytes: &[u8]| {
        let data = base64_encode(bytes);
        format!(r#"<image href="data:{media_type};base64,{data}"/>"#)
    };
    let stderr = verify(&image("image/png", PNG_WITH_TEXT), 1);
    assert!(stderr.contains("IMAGE_METADATA"), "{stderr}");
    let stderr = verify(&image("image/tiff", TIFF), 1);
    assert!(stderr.contains("AUDIT_INCOMPLETE"), "{stderr}");
    verify(&image("image/gif", CLEAN_GIF), 0);
    verify("<g/>", 0);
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
        let text = text
            .replace("Body text.", "FALCON.")
            .replace("media/used.svg", "Media/used.SVG");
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
            let text = text
                .replace("Body text.", "FALCON.")
                .replace("media/used.svg", "media/a.tiff");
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

#[test]
fn a_pdf_uses_the_style_sheet_in_the_folder_of_the_input() {
    let work = Work::new("pdf-css-input-folder");
    let source = format!("---\npdf-css: inside.css\n---\n\n{SOURCE}");
    fs::write(work.0.join("sub/in.md"), source).unwrap();
    fs::write(work.0.join("sub/inside.css"), "@page { size: A5 }").unwrap();
    fs::write(work.0.join("inside.css"), "@page { size: 310pt 400pt }").unwrap();
    let out = work.redact(&["sub/in.md", "--profile", "pii", "-o", "out.pdf"]);
    assert!(out.status.success(), "{out:?}");
    let pdf = fs::read(work.0.join("out.pdf")).unwrap();
    let pdf = String::from_utf8_lossy(&pdf);
    assert!(pdf.contains("/MediaBox [0 0 419."), "{out:?}");
}

#[test]
fn an_empty_term_is_refused_and_writes_no_output() {
    let work = Work::new("empty-term");
    let files = [
        ("empty.txt", ""),
        ("blank.txt", "\u{feff}\n  \n\t\n"),
        ("hidden.txt", "\u{ad}\u{200b}\n"),
        ("spaces.txt", "\u{200b} \u{feff}\n"),
        ("names.txt", "\n  \njane@example.org\n\n"),
    ];
    for (name, text) in files {
        fs::write(work.0.join(name), text).unwrap();
    }
    let hidden = "A redaction term needs a visible character.";
    for (value, message) in [
        ("", "--term needs a value."),
        (" ", "--term needs a value."),
        ("\t\u{a0}", "--term needs a value."),
        ("\u{ad}\u{200b}", hidden),
        ("\u{200b} \u{feff}", hidden),
    ] {
        let args = ["in.md", "--term", value, "--verify", "-o", "out.md"];
        assert_eq!(work.stderr(&args, 6).trim_end(), message);
        assert!(!work.0.join("out.md").exists(), "{value:?}");
    }
    let stderr = work.stderr(&["in.md", "--term=", "--term", "jane", "-o", "out.md"], 6);
    assert_eq!(stderr.trim_end(), "--term needs a value.");
    for (file, message) in [
        ("empty.txt", "The terms file has no terms."),
        ("blank.txt", "The terms file has no terms."),
        ("hidden.txt", hidden),
        ("spaces.txt", hidden),
    ] {
        let args = ["in.md", "--terms-file", file, "--verify", "-o", "out.md"];
        assert_eq!(work.stderr(&args, 6).trim_end(), message, "{file}");
        assert!(!work.0.join("out.md").exists(), "{file}");
    }
    let args = [
        "in.md",
        "--profile",
        "metadata",
        "--terms-file",
        "names.txt",
        "--verify",
        "-o",
        "out.md",
    ];
    work.stderr(&args, 0);
    assert_eq!(
        fs::read_to_string(work.0.join("out.md")).unwrap(),
        "Write to \\[REDACTED\\] now.\n"
    );
}
