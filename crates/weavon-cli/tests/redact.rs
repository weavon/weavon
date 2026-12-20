//! `weavon redact` never writes over the file that it reads.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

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
