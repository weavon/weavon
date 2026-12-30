//! Local Word review and native conversion predicates.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
#[path = "review_exchange/regressions.rs"]
mod regressions;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const SOURCE: &str = "The first clause.\n\nThe second clause.\n";

struct Work(PathBuf);
impl Work {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("exchange-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), SOURCE).unwrap();
        Self(dir)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env("WEAVON_REVIEW_HOME", self.0.join("private"))
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn send(&self) {
        self.ok(&["review", "send", "a.md", "-o", "return.docx"]);
    }
    fn rewrite(&self, from: &str, to: &str) {
        let input = fs::read(self.0.join("return.docx")).unwrap();
        let mut doc = Archive::open(&input, ArchiveLimits::default()).unwrap();
        let names: Vec<_> = doc.entry_names().into_iter().map(str::to_owned).collect();
        let mut writer = ArchiveWriter::new();
        for (index, name) in names.iter().enumerate() {
            let mut data = doc.read_index(index).unwrap();
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                assert!(xml.contains(from));
                data = xml
                    .replacen(from, to, 1)
                    .replace("One more premise.", "Another fruit.")
                    .into_bytes();
            }
            writer.write_deflated(name, &data).unwrap();
        }
        fs::write(self.0.join("changed.docx"), writer.finish().unwrap()).unwrap();
    }
    fn refuses(&self, file: &str) {
        let output = self.run(&["review", "pull", file, "-o", "bad.md"]);
        assert!(!output.status.success());
        assert!(!self.0.join("bad.md").exists());
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn repeated_pull_and_canonical_import_preserve_the_local_source() {
    let work = Work::new("repeat");
    work.send();
    assert_eq!(
        work.ok(&["review", "pull", "return.docx"]),
        SOURCE.as_bytes()
    );
    work.rewrite("first", "amended");
    for command in [["review", "pull"], ["diff", "--import-review"]] {
        assert_eq!(
            work.ok(&[command[0], command[1], "changed.docx"]),
            SOURCE.replace("first", "amended").as_bytes()
        );
    }
    assert_eq!(fs::read(work.0.join("a.md")).unwrap(), SOURCE.as_bytes());
    work.ok(&["review", "remove", "changed.docx", "-o", "clean.docx"]);
    work.refuses("clean.docx");
}

#[test]
fn no_pull_from_a_stale_missing_or_modified_local_manifest() {
    let work = Work::new("manifest");
    work.send();
    let source = work.0.join("a.md");
    fs::write(&source, "Local revision").unwrap();
    work.refuses("return.docx");
    assert_eq!(fs::read(&source).unwrap(), b"Local revision");
    fs::write(&source, SOURCE).unwrap();
    let entry = fs::read_dir(work.0.join("private"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifest = entry.join("manifest.json");
    let mut bytes = fs::read(&manifest).unwrap();
    bytes.push(b' ');
    fs::write(&manifest, bytes).unwrap();
    work.refuses("return.docx");
    fs::remove_file(&manifest).unwrap();
    work.refuses("return.docx");
}

#[test]
fn source_math_labels_precede_destination_checks() {
    let work = Work::new("access");
    fs::write(work.0.join("formula.md"), "Let $x^2 + 1$ be positive.").unwrap();
    work.ok(&["--accessible", "formula.md", "-o", "math.html"]);
    let html = fs::read_to_string(work.0.join("math.html")).unwrap();
    assert!(html.contains("<math") && html.contains("aria-label=\"x squared plus 1\""));
    work.ok(&["--accessible", "formula.md", "-o", "math.pdf"]);
    let pdf = fs::read(work.0.join("math.pdf")).unwrap();
    work.ok(&["check", "access", "math.pdf"]);
    assert_eq!(fs::read(work.0.join("math.pdf")).unwrap(), pdf);
    for (policy, status) in [("kdp", 1), ("factur-x", 2), ("no-such-destination", 4)] {
        let run = work.run(&[
            "--accessible",
            "--for",
            policy,
            "formula.md",
            "-o",
            "out.pdf",
        ]);
        assert_eq!(
            run.status.code(),
            Some(status),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(!work.0.join("out.pdf").exists());
    }
}

#[test]
fn exported_numbers_and_checked_numbers_are_the_same_graph() {
    let work = Work::new("truth");
    fs::write(
        work.0.join("table.md"),
        "| Item | USD |\n|---|---:|\n| North | 10 |\n| South | 20 |\n| Total | 32 |\n",
    )
    .unwrap();
    let numbers = work.ok(&["extract", "numbers", "table.md"]);
    let checked = work.run(&["check", "truth", "table.md"]);
    assert_eq!(checked.stdout, numbers);
    let graph: serde_json::Value = serde_json::from_slice(&numbers).unwrap();
    assert_eq!(graph["quantities"].as_array().unwrap().len(), 3);
    let cells: serde_json::Value =
        serde_json::from_slice(&work.ok(&["extract", "--format", "json", "table.md"])).unwrap();
    assert!(
        cells["cells"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["quote"] == "10" && !v["unit"].is_null() && v["locator"].is_string())
    );
}

#[test]
fn unrelated_text_and_ambiguous_duplicates_cannot_replace_the_source() {
    for (name, source, from, to) in [
        (
            "unrelated",
            "A key premise.\n\nOne more premise.\n",
            "A key premise.",
            "An orange.",
        ),
        (
            "duplicate",
            "A repeated paragraph.\n\nA repeated paragraph.\n",
            "repeated",
            "different",
        ),
    ] {
        let work = Work::new(name);
        fs::write(work.0.join("a.md"), source).unwrap();
        work.send();
        work.rewrite(from, to);
        work.refuses("changed.docx");
        assert_eq!(fs::read(work.0.join("a.md")).unwrap(), source.as_bytes());
    }
}

#[test]
fn the_review_uses_a_free_part_and_removal_keeps_unrelated_custom_xml() {
    let work = Work::new("existing-xml");
    work.ok(&["a.md", "-o", "base.docx"]);
    let original = fs::read(work.0.join("base.docx")).unwrap();
    let mut doc = Archive::open(&original, ArchiveLimits::default()).unwrap();
    let names: Vec<_> = doc.entry_names().into_iter().map(str::to_owned).collect();
    let mut writer = ArchiveWriter::new();
    for (i, name) in names.iter().enumerate() {
        writer
            .write_deflated(name, &doc.read_index(i).unwrap())
            .unwrap();
    }
    let private = b"<record>keep this part</record>";
    writer
        .write_deflated("customXml/item1.xml", private)
        .unwrap();
    let word = writer.finish().unwrap();
    fs::write(work.0.join("input.docx"), &word).unwrap();
    work.ok(&["review", "send", "input.docx", "-o", "review.docx"]);
    work.ok(&["review", "list", "review.docx"]);
    assert_eq!(
        work.ok(&["review", "pull", "review.docx", "-o", "copy.docx"]),
        b""
    );
    assert_eq!(fs::read(work.0.join("copy.docx")).unwrap(), word);
    work.ok(&["review", "remove", "review.docx", "-o", "clean.docx"]);
    let clean = fs::read(work.0.join("clean.docx")).unwrap();
    let mut doc = Archive::open(&clean, ArchiveLimits::default()).unwrap();
    assert_eq!(doc.read("customXml/item1.xml").unwrap().unwrap(), private);
    assert!(doc.read("customXml/item2.xml").unwrap().is_none());
}

fn rewrite_docx_parts(
    input: &[u8],
    mut edit: impl FnMut(&str, Vec<u8>) -> Vec<u8>,
    extra: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut doc = Archive::open(input, ArchiveLimits::default()).unwrap();
    let names: Vec<_> = doc.entry_names().into_iter().map(str::to_owned).collect();
    let mut writer = ArchiveWriter::new();
    for (index, name) in names.iter().enumerate() {
        if extra.iter().any(|(extra_name, _)| extra_name == name) {
            continue;
        }
        let data = edit(name, doc.read_index(index).unwrap());
        writer.write_deflated(name, &data).unwrap();
    }
    for (name, data) in extra {
        writer.write_deflated(name, data).unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn tracked_deletion_with_comment_on_other_or_deleted_paragraph_refuses() {
    let work = Work::new("review-comment-del");
    work.send();
    let sent = fs::read(work.0.join("return.docx")).unwrap();
    let comments_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="Counsel"><w:p><w:r><w:t>Verify clause two.</w:t></w:r></w:p></w:comment></w:comments>"#;

    let edited = rewrite_docx_parts(
        &sent,
        |name, data| {
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                let xml = xml.replacen(
                    "<w:t>The first clause.</w:t>",
                    r#"<w:del w:id="1" w:author="Counsel"><w:r><w:delText>The first clause.</w:delText></w:r></w:del>"#,
                    1,
                );
                let xml = xml.replacen("<w:r><w:del", "<w:del", 1);
                let xml = xml.replacen("</w:del></w:r>", "</w:del>", 1);
                let xml = xml.replacen(
                    "<w:t>The second clause.</w:t>",
                    r#"<w:commentRangeStart w:id="0"/><w:t>The second clause.</w:t><w:commentRangeEnd w:id="0"/><w:commentReference w:id="0"/>"#,
                    1,
                );
                xml.into_bytes()
            } else {
                data
            }
        },
        &[("word/comments.xml", comments_xml)],
    );
    fs::write(work.0.join("commented.docx"), &edited).unwrap();
    let out = work.run(&["review", "pull", "commented.docx", "-o", "out.md"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Verify clause two."),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!work.0.join("out.md").exists());

    let orphan = rewrite_docx_parts(
        &sent,
        |name, data| {
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                let xml = xml.replacen(
                    "<w:t>The first clause.</w:t>",
                    r#"<w:commentRangeStart w:id="0"/><w:del w:id="1" w:author="Counsel"><w:r><w:delText>The first clause.</w:delText></w:r></w:del><w:commentRangeEnd w:id="0"/><w:commentReference w:id="0"/>"#,
                    1,
                );
                let xml = xml.replacen("<w:r><w:commentRangeStart", "<w:commentRangeStart", 1);
                let xml = xml.replacen(
                    r#"<w:commentReference w:id="0"/></w:r>"#,
                    r#"<w:r><w:commentReference w:id="0"/></w:r>"#,
                    1,
                );
                xml.into_bytes()
            } else {
                data
            }
        },
        &[("word/comments.xml", comments_xml)],
    );
    fs::write(work.0.join("orphan.docx"), &orphan).unwrap();
    let out2 = work.run(&["review", "pull", "orphan.docx", "-o", "out2.md"]);
    assert_eq!(
        out2.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out2.stderr).contains("Verify clause two."),
        "{}",
        String::from_utf8_lossy(&out2.stderr)
    );
    assert!(!work.0.join("out2.md").exists());
}

#[test]
fn lists_and_tables_preserve_para_id_and_pull_edits() {
    let work = Work::new("review-lists-tables");
    let md = "- Item one\n- Item two\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nTail clause.\n";
    fs::write(work.0.join("a.md"), md).unwrap();
    work.send();
    work.rewrite("Tail clause.", "Tail amended.");
    let pulled = work.ok(&["review", "pull", "changed.docx"]);
    assert_eq!(
        String::from_utf8(pulled).unwrap(),
        md.replace("Tail clause.", "Tail amended.")
    );
}

#[test]
fn ambiguous_omml_equations_fall_back_to_latex_for_accessible_html_and_pdf() {
    let work = Work::new("access-dup-omml");
    fs::write(work.0.join("m.md"), "First $x$ and second $x$.\n").unwrap();
    work.ok(&["m.md", "-o", "base.docx"]);
    let base = fs::read(work.0.join("base.docx")).unwrap();
    let dup = rewrite_docx_parts(
        &base,
        |name, data| {
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                let mut parts: Vec<&str> = xml.split("<m:oMath>").collect();
                assert!(parts.len() >= 3, "expected two OMML equations in {xml}");
                let second =
                    parts[2].replacen("<m:t>x</m:t>", "<m:t xml:space=\"preserve\">x</m:t>", 1);
                let rebuilt = format!("{}<m:oMath>{}<m:oMath>{}", parts[0], parts[1], second);
                let rest = if parts.len() > 3 {
                    format!("<m:oMath>{}", parts.split_off(3).join("<m:oMath>"))
                } else {
                    String::new()
                };
                format!("{rebuilt}{rest}").into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(work.0.join("dup.docx"), &dup).unwrap();
    work.ok(&["--accessible", "dup.docx", "-o", "dup.html"]);
    let html = fs::read_to_string(work.0.join("dup.html")).unwrap();
    assert!(
        html.contains("<math") && html.contains("aria-label="),
        "{html}"
    );
    work.ok(&["check", "access", "dup.html"]);
    work.ok(&["--accessible", "dup.docx", "-o", "dup.pdf"]);
    work.ok(&["check", "access", "dup.pdf"]);
}

#[test]
fn markdown_splicing_deletes_heading_cleanly_and_handles_inline_markup_and_wraps() {
    let work = Work::new("review-heading-del");
    let src = "# First Heading\n\nBody paragraph.\n";
    fs::write(work.0.join("a.md"), src).unwrap();
    work.send();
    let sent = fs::read(work.0.join("return.docx")).unwrap();
    let deleted = rewrite_docx_parts(
        &sent,
        |name, data| {
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                let start = xml.find("<w:p").unwrap();
                let end = xml[start..].find("</w:p>").unwrap() + start + "</w:p>".len();
                format!("{}{}", &xml[..start], &xml[end..]).into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(work.0.join("del.docx"), &deleted).unwrap();
    let pulled = String::from_utf8(work.ok(&["review", "pull", "del.docx"])).unwrap();
    assert_eq!(pulled, "Body paragraph.\n");

    let work2 = Work::new("review-markup-wrap");
    let src2 = "Keep **bold** and [link](https://example.org).\n\nSecond paragraph\nwrapped across lines.\n";
    fs::write(work2.0.join("a.md"), src2).unwrap();
    work2.send();
    work2.rewrite("wrapped across lines.", "updated cleanly.");
    let pulled2 = String::from_utf8(work2.ok(&["review", "pull", "changed.docx"])).unwrap();
    assert_eq!(
        pulled2,
        "Keep **bold** and [link](https://example.org).\n\nSecond paragraph updated cleanly.\n"
    );
    work2.rewrite("bold", "strong");
    let refused = work2.run(&["review", "pull", "changed.docx", "-o", "bad.md"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(!work2.0.join("bad.md").exists());
}

#[test]
fn preexisting_review_relationship_id_allocates_free_id() {
    let work = Work::new("review-free-rid");
    work.ok(&["a.md", "-o", "base.docx"]);
    let base = fs::read(work.0.join("base.docx")).unwrap();
    let with_rid = rewrite_docx_parts(
        &base,
        |name, data| {
            if name == "word/_rels/document.xml.rels" {
                let xml = String::from_utf8(data).unwrap();
                xml.replacen(
                    "</Relationships>",
                    r#"<Relationship Id="rIdWeavonReview" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org" TargetMode="External"/></Relationships>"#,
                    1,
                )
                .into_bytes()
            } else {
                data
            }
        },
        &[],
    );
    fs::write(work.0.join("in.docx"), &with_rid).unwrap();
    work.ok(&["review", "send", "in.docx", "-o", "out.docx"]);
    let out = fs::read(work.0.join("out.docx")).unwrap();
    let mut arc = Archive::open(&out, ArchiveLimits::default()).unwrap();
    let rels =
        String::from_utf8(arc.read("word/_rels/document.xml.rels").unwrap().unwrap()).unwrap();
    assert!(rels.contains(r#"Id="rIdWeavonReview2""#), "{rels}");
}

#[test]
fn truth_access_destination_and_ixbrl_routing() {
    let work = Work::new("truth-access-dest");
    fs::write(
        work.0.join("nested.md"),
        "::: {.box}\n| Item | USD |\n|---|---:|\n| North | 10 |\n| South | 20 |\n| Total | 35 |\n:::\n",
    )
    .unwrap();
    let nested_out = work.run(&["check", "truth", "nested.md"]);
    assert_eq!(
        nested_out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&nested_out.stderr)
    );

    fs::write(
        work.0.join("neg.md"),
        "| Item | USD |\n|---|---:|\n| Revenue | 10 |\n| Loss | -20 |\n| Total | -5 |\n",
    )
    .unwrap();
    let neg_out = work.run(&["check", "truth", "neg.md"]);
    assert_eq!(neg_out.status.code(), Some(1));
    let neg_err = String::from_utf8_lossy(&neg_out.stderr);
    assert!(
        neg_err.contains("weavon.resolution") && neg_err.contains("-10"),
        "{neg_err}"
    );

    fs::write(work.0.join("doc.md"), "Let $x+1$ be positive.\n").unwrap();
    work.ok(&["--accessible", "doc.md", "-o", "doc.html"]);
    work.ok(&["--accessible", "doc.md", "-o", "doc.pdf"]);
    let bad_for = work.run(&["check", "--for", "no-such-destination", "doc.pdf"]);
    assert_eq!(bad_for.status.code(), Some(6));
    let after_for = work.run(&["check", "doc.pdf", "--for", "kdp"]);
    assert_eq!(after_for.status.code(), Some(1));

    let ok_html = work.ok(&["check", "access", "doc.html"]);
    let ok_json: serde_json::Value = serde_json::from_slice(&ok_html).unwrap();
    assert_eq!(ok_json["standard"], "html-access");
    assert_eq!(ok_json["passed"], true);
    fs::write(
        work.0.join("bad.html"),
        "<!DOCTYPE html><html><head><title>T</title></head><body><math><mi>x</mi></math></body></html>",
    )
    .unwrap();
    let bad_html = work.run(&["check", "access", "bad.html"]);
    assert_eq!(bad_html.status.code(), Some(1));
    fs::write(
        work.0.join("slash.html"),
        "<!DOCTYPE html><html lang=\"en\"><head><title>T</title></head><body><img src=\"a.png\" / alt=\"x\"></body></html>",
    )
    .unwrap();
    work.ok(&["check", "access", "slash.html"]);
    fs::write(
        work.0.join("svg-title.html"),
        "<!DOCTYPE html><html lang=\"en\"><head><title></title></head><body><svg><title>Chart</title></svg></body></html>",
    )
    .unwrap();
    let svg_title = work.run(&["check", "access", "svg-title.html"]);
    assert_eq!(svg_title.status.code(), Some(1));
    fs::write(work.0.join("plain.txt"), "hello").unwrap();
    let bad_txt = work.run(&["check", "access", "plain.txt"]);
    assert_eq!(bad_txt.status.code(), Some(6));

    fs::write(
        work.0.join("filing.xhtml"),
        r#"<html xmlns:ix="http://www.xbrl.org/2013/inlineXBRL"><body><ix:nonFraction name="us-gaap:Assets" contextRef="c1" unitRef="usd">10</ix:nonFraction></body></html>"#,
    )
    .unwrap();
    let ix = work.run(&["check", "truth", "filing.xhtml"]);
    assert!(!ix.status.success());
    let ix_err = String::from_utf8_lossy(&ix.stderr);
    assert!(
        ix_err.contains("press") && ix_err.contains("ixbrl.check"),
        "{ix_err}"
    );
}

fn minimal_image_pdf(rgb: [u8; 3]) -> Vec<u8> {
    let img_obj = [
        b"5 0 obj\n<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 >>\nstream\n"
            .as_slice(),
        &rgb,
        b"\nendstream\nendobj\n",
    ]
    .concat();
    let objs: [&[u8]; 5] = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>\nendobj\n",
        b"4 0 obj\n<< /Length 27 >>\nstream\nq 100 0 0 100 50 50 cm /Im1 Do Q\nendstream\nendobj\n",
        &img_obj,
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::with_capacity(objs.len());
    for obj in objs {
        offs.push(out.len());
        out.extend_from_slice(obj);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offs {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[test]
fn review_pull_preserves_crlf_bom_yaml_and_cr_line_endings() {
    let long_crlf: Vec<u8> = (1..=43)
        .flat_map(|i| format!("Paragraph {i} text.\r\n\r\n").into_bytes())
        .collect();
    let long_crlf_expected: Vec<u8> = (1..=43)
        .flat_map(|i| {
            if i == 2 {
                "Paragraph 2 edited.\r\n\r\n".as_bytes().to_vec()
            } else {
                format!("Paragraph {i} text.\r\n\r\n").into_bytes()
            }
        })
        .collect();
    type EolCase<'a> = (&'a str, &'a [u8], &'a str, &'a str, &'a [u8]);
    let cases: [EolCase<'_>; 8] = [
        (
            "lf",
            b"Alpha one.\n\nBravo two.\n\nCharlie three.\n",
            "Bravo two.",
            "Bravo 2.",
            b"Alpha one.\n\nBravo 2.\n\nCharlie three.\n",
        ),
        (
            "crlf",
            b"Alpha one.\r\n\r\nBravo two.\r\n\r\nCharlie three.\r\n",
            "Bravo two.",
            "Bravo 2.",
            b"Alpha one.\r\n\r\nBravo 2.\r\n\r\nCharlie three.\r\n",
        ),
        (
            "mixed",
            b"Alpha one.\r\n\r\nBravo two.\n\nCharlie three.\n",
            "Bravo two.",
            "Bravo 2.",
            b"Alpha one.\r\n\r\nBravo 2.\n\nCharlie three.\n",
        ),
        (
            "many-crlf",
            &long_crlf,
            "Paragraph 2 text.",
            "Paragraph 2 edited.",
            &long_crlf_expected,
        ),
        (
            "bom",
            b"\xef\xbb\xbfAlpha one.\n\nBravo two.\n\nCharlie three.\n",
            "Bravo two.",
            "Bravo 2.",
            b"\xef\xbb\xbfAlpha one.\n\nBravo 2.\n\nCharlie three.\n",
        ),
        (
            "bom-crlf",
            b"\xef\xbb\xbfAlpha one.\r\n\r\nBravo two.\r\n\r\nCharlie three.\r\n",
            "Bravo two.",
            "Bravo 2.",
            b"\xef\xbb\xbfAlpha one.\r\n\r\nBravo 2.\r\n\r\nCharlie three.\r\n",
        ),
        (
            "yaml-crlf",
            b"---\r\ntitle: Doc\r\n---\r\n\r\nAlpha one.\r\n\r\nBravo two.\r\n\r\nCharlie three.\r\n",
            "Bravo two.",
            "Bravo 2.",
            b"---\r\ntitle: Doc\r\n---\r\n\r\nAlpha one.\r\n\r\nBravo 2.\r\n\r\nCharlie three.\r\n",
        ),
        (
            "cr-only",
            b"Alpha one.\r\rBravo two.\r\rCharlie three.\r",
            "Bravo two.",
            "Bravo 2.",
            b"Alpha one.\r\rBravo 2.\r\rCharlie three.\r",
        ),
    ];
    for (name, src, from, to, expected) in cases {
        let work = Work::new(&format!("eol-{name}"));
        fs::write(work.0.join("a.md"), src).unwrap();
        work.send();
        work.rewrite(from, to);
        let pulled = work.ok(&["review", "pull", "changed.docx"]);
        assert_eq!(pulled, expected, "line-ending case {name}");
    }
}

#[test]
fn review_pull_anchors_comments_with_metadata_and_holds_on_legal_comment() {
    let comments_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="Legal"><w:p><w:r><w:t>Do not sign before legal approves.</w:t></w:r></w:p></w:comment></w:comments>"#;
    let cases = [
        (
            "no-title",
            "Alpha one.\n\nBravo two.\n",
            "Alpha one.",
            "#b1",
        ),
        (
            "yaml-title",
            "---\ntitle: Contract\n---\n\nAlpha one.\n\nBravo two.\n",
            "Alpha one.",
            "#b1",
        ),
        (
            "quote-two",
            "> Quote one.\n>\n> Quote two.\n\nAfter quote.\n",
            "Quote one.",
            "#b1",
        ),
        (
            "deflist",
            "Term\n: Definition body.\n\nAfter def.\n",
            "After def.",
            "#b2",
        ),
        (
            "title-author-date",
            "---\ntitle: Contract\nauthor: Jane\ndate: 2026-12-30\n---\n\nAlpha one.\n\nBravo two.\n",
            "Alpha one.",
            "#b1",
        ),
        (
            "table-caption",
            "Table: Cap\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nAfter table.\n",
            "After table.",
            "#b2",
        ),
        (
            "nested-list",
            "- Outer\n  - Inner\n\nAfter list.\n",
            "After list.",
            "#b2",
        ),
        (
            "loose-list",
            "- Item one.\n\n  Item one b.\n\n- Item two.\n\nAfter loose.\n",
            "After loose.",
            "#b2",
        ),
    ];
    for (name, md, target, expected_loc) in cases {
        let work = Work::new(&format!("anchor-{name}"));
        fs::write(work.0.join("a.md"), md).unwrap();
        work.send();
        let sent = fs::read(work.0.join("return.docx")).unwrap();
        let commented = rewrite_docx_parts(
            &sent,
            |part, data| {
                if part != "word/document.xml" {
                    return data;
                }
                let xml = String::from_utf8(data).unwrap();
                let needle = if xml.contains(&format!("<w:t>{target}</w:t>")) {
                    format!("<w:t>{target}</w:t>")
                } else {
                    format!(r#"<w:t xml:space="preserve">{target}</w:t>"#)
                };
                assert!(xml.contains(&needle), "missing {target} in {xml}");
                let replacement = format!(
                    r#"<w:commentRangeStart w:id="0"/>{needle}<w:commentRangeEnd w:id="0"/><w:commentReference w:id="0"/>"#
                );
                xml.replacen(&needle, &replacement, 1).into_bytes()
            },
            &[("word/comments.xml", comments_xml)],
        );
        fs::write(work.0.join("commented.docx"), &commented).unwrap();
        let out = work.run(&["review", "pull", "commented.docx", "-o", "out.md"]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{name}: {stderr}");
        assert!(stderr.contains(expected_loc), "{name}: {stderr}");
        assert!(!work.0.join("out.md").exists());
    }

    let hold = Work::new("yaml-legal-hold");
    fs::write(
        hold.0.join("a.md"),
        "---\ntitle: Contract\n---\n\nAlpha one.\n\nBravo two.\n",
    )
    .unwrap();
    hold.send();
    let sent = fs::read(hold.0.join("return.docx")).unwrap();
    let edited = rewrite_docx_parts(
        &sent,
        |part, data| {
            if part != "word/document.xml" {
                return data;
            }
            let xml = String::from_utf8(data).unwrap();
            let p1 = r#"<w:r><w:t xml:space="preserve">Alpha one.</w:t></w:r>"#;
            let p1_new = concat!(
                r#"<w:commentRangeStart w:id="0"/>"#,
                r#"<w:del w:id="1" w:author="Legal"><w:r><w:delText>Alpha one.</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="2" w:author="Legal"><w:r><w:t>Alpha one.</w:t></w:r></w:ins>"#,
                r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
            );
            let p2 = r#"<w:r><w:t xml:space="preserve">Bravo two.</w:t></w:r>"#;
            let p2_new = concat!(
                r#"<w:del w:id="3" w:author="Legal"><w:r><w:delText>Bravo two.</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="4" w:author="Legal"><w:r><w:t>Bravo 2.</w:t></w:r></w:ins>"#,
            );
            assert!(xml.contains(p1) && xml.contains(p2), "{xml}");
            xml.replacen(p1, p1_new, 1)
                .replacen(p2, p2_new, 1)
                .into_bytes()
        },
        &[("word/comments.xml", comments_xml)],
    );
    fs::write(hold.0.join("hold.docx"), &edited).unwrap();
    let res = hold.run(&["review", "pull", "hold.docx", "-o", "out.md"]);
    let stderr = String::from_utf8_lossy(&res.stderr);
    assert_eq!(res.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("#b1"), "{stderr}");
    assert!(
        stderr.contains("Do not sign before legal approves."),
        "{stderr}"
    );
    assert!(!hold.0.join("out.md").exists());
}

#[test]
fn review_pull_refuses_escapes_and_hard_breaks_and_escapes_reviewer_markup() {
    let esc = Work::new("review-src-escapes");
    fs::write(
        esc.0.join("a.md"),
        "Use \\<b\\> \\# tags \\*now\\*.\n\nKeep second.\n",
    )
    .unwrap();
    esc.send();
    esc.rewrite("Use &lt;b&gt;", "Try &lt;b&gt;");
    esc.ok(&["review", "pull", "changed.docx", "-o", "esc.md"]);
    let esc_ast: serde_json::Value =
        serde_json::from_slice(&esc.ok(&["esc.md", "-t", "json"])).unwrap();
    assert_eq!(
        ast_para_plain(&esc_ast, 0).as_deref(),
        Some("Try <b> # tags *now*.")
    );

    let br = Work::new("review-src-hardbreak");
    fs::write(br.0.join("a.md"), "Line one\\\nline two.\n\nKeep second.\n").unwrap();
    br.send();
    br.rewrite("line two.", "line 2.");
    br.refuses("changed.docx");

    for (name, typed) in [
        ("heading", "# 1 priority is safety"),
        ("ordered-list", "1. Pay on time"),
        ("raw-html", "<script>alert(1)</script>"),
        ("emphasis", "*args and **kwargs"),
    ] {
        let work = Work::new(&format!("review-esc-{name}"));
        fs::write(work.0.join("a.md"), "Alpha one.\n\nBravo two.\n").unwrap();
        work.send();
        let xml_typed = typed
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        work.rewrite("Bravo two.", &xml_typed);
        work.ok(&["review", "pull", "changed.docx", "-o", "rep.md"]);
        let ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["rep.md", "-t", "json"])).unwrap();
        assert_eq!(ast["blocks"][1]["t"], "Para", "{name}: {ast}");
        assert!(
            !ast["blocks"][1]["c"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| matches!(i["t"].as_str(), Some("RawInline" | "Emph" | "Strong"))),
            "{name}: {ast}"
        );
        let plain = String::from_utf8(work.ok(&["rep.md", "-t", "plain"])).unwrap();
        assert!(plain.contains(typed), "{name}: {plain}");

        let sent = fs::read(work.0.join("return.docx")).unwrap();
        let inserted = rewrite_docx_parts(
            &sent,
            |part, data| {
                if part != "word/document.xml" {
                    return data;
                }
                let xml = String::from_utf8(data).unwrap();
                xml.replacen(
                    "</w:body>",
                    &format!("<w:p><w:r><w:t>{xml_typed}</w:t></w:r></w:p></w:body>"),
                    1,
                )
                .into_bytes()
            },
            &[],
        );
        fs::write(work.0.join("ins.docx"), &inserted).unwrap();
        work.ok(&["review", "pull", "ins.docx", "-o", "ins.md"]);
        let ins_ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["ins.md", "-t", "json"])).unwrap();
        assert_eq!(
            ins_ast["blocks"][2]["t"], "Para",
            "{name} insert: {ins_ast}"
        );
        let ins_plain = String::from_utf8(work.ok(&["ins.md", "-t", "plain"])).unwrap();
        assert!(ins_plain.contains(typed), "{name} insert: {ins_plain}");
    }
}

#[test]
fn diff_matrix_and_pages_detect_changed_pdf_image_pixels() {
    let work = Work::new("diff-image-pixels");
    fs::write(work.0.join("r.pdf"), minimal_image_pdf([0xff, 0x00, 0x00])).unwrap();
    fs::write(work.0.join("r2.pdf"), minimal_image_pdf([0xff, 0x00, 0x00])).unwrap();
    fs::write(work.0.join("b.pdf"), minimal_image_pdf([0x00, 0x00, 0xff])).unwrap();

    for cmd in [
        &["diff", "matrix", "r.pdf", "b.pdf", "--exit-code"][..],
        &["diff", "pages", "r.pdf", "b.pdf", "--exit-code"][..],
    ] {
        let out = work.run(cmd);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{cmd:?}: {stdout}");
        assert!(!stdout.contains("are the same as"), "{cmd:?}: {stdout}");
        assert!(stdout.contains("differ from"), "{cmd:?}: {stdout}");
    }
    let same = work.run(&["diff", "pages", "r.pdf", "r2.pdf", "--exit-code"]);
    assert_eq!(same.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&same.stdout).contains("are the same as"));
}

#[test]
fn check_truth_covers_nested_cell_and_footnote_tables_with_valid_candidates() {
    let work = Work::new("truth-nested-and-signs");

    for (name, md, expected_substr) in [
        (
            "dollar-parens",
            "| Item | USD |\n|---|---:|\n| A | 50 |\n| B | -20 |\n| Total | $(10) |\n",
            "$30",
        ),
        (
            "dollar-parens-neg",
            "| Item | USD |\n|---|---:|\n| A | $10 |\n| B | $(20) |\n| Total | $(5) |\n",
            "$(10)",
        ),
        (
            "en-dash",
            "| Item | USD |\n|---|---:|\n| A | 50 |\n| B | -20 |\n| Total | \u{2013}10 |\n",
            "30",
        ),
        (
            "trailing-minus",
            "| Item | USD |\n|---|---:|\n| A | 50 |\n| B | -20 |\n| Total | 10- |\n",
            "30",
        ),
    ] {
        let file = format!("{name}.md");
        fs::write(work.0.join(&file), md).unwrap();
        let out = work.run(&["check", "truth", &file]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stderr}");
        assert!(
            !stderr.contains("-$(") && !stderr.contains("-\u{2013}") && !stderr.contains("--"),
            "{name}: {stderr}"
        );
        assert!(stderr.contains(expected_substr), "{name}: {stderr}");
    }

    fs::write(
        work.0.join("fn.md"),
        "See footnote.[^1]\n\n[^1]:\n    | Item | USD |\n    |---|---:|\n    | North | 10 |\n    | South | 20 |\n    | Total | 35 |\n\n| Item | USD |\n|---|---:|\n| East | 5 |\n| West | 6 |\n| Total | 11 |\n",
    )
    .unwrap();
    let fn_truth = work.run(&["check", "truth", "fn.md"]);
    assert_eq!(fn_truth.status.code(), Some(1));
    let graph: serde_json::Value = serde_json::from_slice(&fn_truth.stdout).unwrap();
    let extracted: serde_json::Value =
        serde_json::from_slice(&work.ok(&["extract", "--format", "json", "fn.md"])).unwrap();
    let mut truth_locs: Vec<_> = graph["quantities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["selection"]["locator"].as_str().unwrap().to_owned())
        .collect();
    truth_locs.sort();
    truth_locs.dedup();
    let mut cell_locs: Vec<_> = extracted["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["locator"].as_str().unwrap().to_owned())
        .collect();
    cell_locs.sort();
    cell_locs.dedup();
    assert_eq!(truth_locs, cell_locs);

    fs::write(
        work.0.join("nested_cell.html"),
        "<table><tr><td><table><thead><tr><th>Item</th><th>USD</th></tr></thead><tbody><tr><td>North</td><td>10</td></tr><tr><td>South</td><td>20</td></tr><tr><td>Total</td><td>35</td></tr></tbody></table></td></tr></table>",
    )
    .unwrap();
    let nested_cell = work.run(&["check", "truth", "nested_cell.html"]);
    assert_eq!(nested_cell.status.code(), Some(1));
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn ast_para_plain(ast: &serde_json::Value, idx: usize) -> Option<String> {
    let block = ast["blocks"].get(idx)?;
    if block["t"] != "Para" {
        return None;
    }
    let mut out = String::new();
    for inline in block["c"].as_array()? {
        match inline["t"].as_str()? {
            "Str" => out.push_str(inline["c"].as_str()?),
            "Space" | "SoftBreak" => out.push(' '),
            "LineBreak" => out.push('\n'),
            _ => return None,
        }
    }
    Some(out)
}

#[test]
fn review_pull_preserves_markdown_meaning_plain_sentences_and_nbsp() {
    let tricky = [
        r"Save it in C:\Users\bob\new for review.",
        "Costs are $5$ each.",
        "Water is H~2~O.",
        "Raise x^2^ here.",
        "Ask @jane for the file.",
        "Use a | b here.",
        "---",
        ": def",
        "-@smith",
        "[@a; @b]",
        "(@ex) y",
        "12345678901. x",
    ];
    for (idx, typed) in tricky.iter().enumerate() {
        let work = Work::new(&format!("review-tricky-{idx}"));
        fs::write(work.0.join("a.md"), "Alpha one.\n\nBravo two.\n").unwrap();
        work.send();
        let xml_typed = xml_escape(typed);
        work.rewrite("Bravo two.", &xml_typed);
        let rep = work.run(&["review", "pull", "changed.docx", "-o", "rep.md"]);
        assert_eq!(
            rep.status.code(),
            Some(0),
            "replace {typed:?}: {}",
            String::from_utf8_lossy(&rep.stderr)
        );
        let rep_ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["rep.md", "-t", "json"])).unwrap();
        assert_eq!(
            ast_para_plain(&rep_ast, 1).as_deref(),
            Some(*typed),
            "replace meaning changed for {typed:?}: {rep_ast}"
        );

        let sent = fs::read(work.0.join("return.docx")).unwrap();
        let inserted = rewrite_docx_parts(
            &sent,
            |part, data| {
                if part != "word/document.xml" {
                    return data;
                }
                let xml = String::from_utf8(data).unwrap();
                xml.replacen(
                    "</w:body>",
                    &format!("<w:p><w:r><w:t>{xml_typed}</w:t></w:r></w:p></w:body>"),
                    1,
                )
                .into_bytes()
            },
            &[],
        );
        fs::write(work.0.join("ins.docx"), &inserted).unwrap();
        let ins = work.run(&["review", "pull", "ins.docx", "-o", "ins.md"]);
        assert_eq!(
            ins.status.code(),
            Some(0),
            "insert {typed:?}: {}",
            String::from_utf8_lossy(&ins.stderr)
        );
        let ins_ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["ins.md", "-t", "json"])).unwrap();
        assert_eq!(
            ast_para_plain(&ins_ast, 2).as_deref(),
            Some(*typed),
            "insert meaning changed for {typed:?}: {ins_ast}"
        );
    }

    let plain_cases = [
        ("It's due here.", "It's due now."),
        ("We don't pay here.", "We don't pay now."),
        ("Pay $5 here.", "Pay $5 now."),
        ("Wait... here.", "Wait... now."),
        ("Use A -- B here.", "Use A -- B now."),
        ("Use my_var here.", "Use my_var now."),
        ("Check a < b here.", "Check a < b now."),
        ("See [1] here.", "See [1] now."),
        ("Keep * here.", "Keep * now."),
        ("Order #4 here.", "Order #4 now."),
        ("Keep ` here.", "Keep ` now."),
    ];
    for (idx, (source_line, edited_line)) in plain_cases.iter().enumerate() {
        let work = Work::new(&format!("review-plain-{idx}"));
        fs::write(
            work.0.join("a.md"),
            format!("{source_line}\n\nKeep tail.\n"),
        )
        .unwrap();
        work.send();
        work.rewrite("here.", "now.");
        let out = work.run(&["review", "pull", "changed.docx", "-o", "out.md"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "plain sentence refused for {source_line:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let expected_ast: serde_json::Value = {
            fs::write(work.0.join("exp.md"), format!("{edited_line}\n")).unwrap();
            serde_json::from_slice(&work.ok(&["exp.md", "-t", "json"])).unwrap()
        };
        let actual_ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["out.md", "-t", "json"])).unwrap();
        assert_eq!(
            actual_ast["blocks"][0], expected_ast["blocks"][0],
            "plain sentence mismatch for {source_line:?}"
        );
    }

    let nbsp = Work::new("review-nbsp");
    fs::write(nbsp.0.join("a.md"), "Distance is 50 km.\n\nKeep tail.\n").unwrap();
    nbsp.send();
    nbsp.rewrite("50 km.", "100\u{00A0}km.");
    let pulled = String::from_utf8(nbsp.ok(&["review", "pull", "changed.docx"])).unwrap();
    assert!(
        pulled.contains("100\u{00A0}km.") || pulled.contains("100\\ km."),
        "expected preserved no-break space in {pulled:?}"
    );
    fs::write(nbsp.0.join("pulled.md"), &pulled).unwrap();
    let nbsp_ast: serde_json::Value =
        serde_json::from_slice(&nbsp.ok(&["pulled.md", "-t", "json"])).unwrap();
    assert_eq!(
        ast_para_plain(&nbsp_ast, 0).as_deref(),
        Some("Distance is 100\u{00A0}km.")
    );
}

#[test]
fn review_pull_exits_2_on_edited_title_author_footnote_or_code_block() {
    let src = concat!(
        "---\n",
        "title: Original Title\n",
        "author: Jane Doe\n",
        "---\n\n",
        "Intro with note.[^1]\n\n",
        "```rust\n",
        "let amount = 100;\n",
        "```\n\n",
        "Tail paragraph.\n\n",
        "[^1]: Footnote amount is 100.\n",
    );
    let base = Work::new("review-unreconciled-base");
    fs::write(base.0.join("a.md"), src).unwrap();
    base.send();
    assert_eq!(
        base.ok(&["review", "pull", "return.docx"]),
        src.as_bytes(),
        "unmodified doc with metadata, footnote, and code block should pull cleanly"
    );
    base.rewrite("Tail paragraph.", "Tail updated.");
    assert_eq!(
        base.ok(&["review", "pull", "changed.docx"]),
        src.replace("Tail paragraph.", "Tail updated.").as_bytes(),
        "editing an unrelated paragraph should pull cleanly"
    );

    let sent = fs::read(base.0.join("return.docx")).unwrap();
    for (part_name, xml_part, from, to, label) in [
        (
            "title",
            "word/document.xml",
            "Original Title",
            "Revised Title",
            "title",
        ),
        (
            "author",
            "word/document.xml",
            "Jane Doe",
            "John Smith",
            "author",
        ),
        (
            "footnote",
            "word/footnotes.xml",
            "Footnote amount is 100.",
            "Footnote amount is 200.",
            "footnote",
        ),
        ("code", "word/document.xml", ">100<", ">200<", "code block"),
    ] {
        let edited = rewrite_docx_parts(
            &sent,
            |part, data| {
                if part != xml_part {
                    return data;
                }
                let xml = String::from_utf8(data).unwrap();
                assert!(xml.contains(from), "{part_name}: missing {from} in {xml}");
                xml.replacen(from, to, 1).into_bytes()
            },
            &[],
        );
        let edited_name = format!("edited-{part_name}.docx");
        let out_name = format!("out-{part_name}.md");
        fs::write(base.0.join(&edited_name), &edited).unwrap();
        let res = base.run(&["review", "pull", &edited_name, "-o", &out_name]);
        let stderr = String::from_utf8_lossy(&res.stderr).to_ascii_lowercase();
        assert_eq!(
            res.status.code(),
            Some(2),
            "{part_name}: expected rc 2, got {:?}, stderr={stderr}",
            res.status.code()
        );
        assert!(
            stderr.contains(label),
            "{part_name}: expected stderr to name {label:?}, got {stderr:?}"
        );
        assert!(!base.0.join(&out_name).exists());
    }
}

fn build_pdf_objs(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::with_capacity(objs.len());
    for obj in objs {
        offs.push(out.len());
        out.extend_from_slice(obj);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offs {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn pdf_with_image_objects(
    content_stream: &[u8],
    img_dict_extra: &str,
    img_bytes: &[u8],
    extra_objs: &[Vec<u8>],
) -> Vec<u8> {
    let content_obj = [
        format!("4 0 obj\n<< /Length {} >>\nstream\n", content_stream.len()).into_bytes(),
        content_stream.to_vec(),
        b"\nendstream\nendobj\n".to_vec(),
    ]
    .concat();
    let img_obj = [
        format!(
            "5 0 obj\n<< /Type /XObject /Subtype /Image {img_dict_extra} /Length {} >>\nstream\n",
            img_bytes.len()
        )
        .into_bytes(),
        img_bytes.to_vec(),
        b"\nendstream\nendobj\n".to_vec(),
    ]
    .concat();
    let mut objs = vec![
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>\nendobj\n".to_vec(),
        content_obj,
        img_obj,
    ];
    objs.extend_from_slice(extra_objs);
    build_pdf_objs(&objs)
}

fn smask_obj(num: u32, extra: &str, data: &[u8]) -> Vec<u8> {
    [
        format!(
            "{num} 0 obj\n<< /Type /XObject /Subtype /Image {extra} /Length {} >>\nstream\n",
            data.len()
        )
        .into_bytes(),
        data.to_vec(),
        b"\nendstream\nendobj\n".to_vec(),
    ]
    .concat()
}

#[test]
fn diff_pages_and_matrix_detect_masks_decode_matte_and_image_mask_fill() {
    let work = Work::new("diff-image-masks");
    let draw = b"q 100 0 0 100 50 50 cm /Im1 Do Q";
    let rgb = [200u8, 30, 40];
    let cmyk = [20u8, 180, 160, 10];
    let rgb_base = "/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8";
    let cmyk_base = "/Width 1 /Height 1 /ColorSpace /DeviceCMYK /BitsPerComponent 8";

    let pairs: [(&str, Vec<u8>, Vec<u8>); 9] = [
        (
            "mismatched-smask-opaque-vs-clear",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                    &[255, 255, 255, 255],
                )],
            ),
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                    &[0, 0, 0, 0],
                )],
            ),
        ),
        (
            "mismatched-smask-vs-none",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
                    &[0, 0, 0, 0],
                )],
            ),
            pdf_with_image_objects(draw, rgb_base, &rgb, &[]),
        ),
        (
            "one-bit-smask",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 1",
                    &[0x80],
                )],
            ),
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 1",
                    &[0x00],
                )],
            ),
        ),
        (
            "mask-stream",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /Mask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ImageMask true /BitsPerComponent 1",
                    &[0x00],
                )],
            ),
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /Mask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ImageMask true /BitsPerComponent 1",
                    &[0x80],
                )],
            ),
        ),
        (
            "mask-color-key",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /Mask [200 200 30 30 40 40]"),
                &rgb,
                &[],
            ),
            pdf_with_image_objects(draw, &format!("{rgb_base} /Mask [0 0 0 0 0 0]"), &rgb, &[]),
        ),
        (
            "decode-rgb",
            pdf_with_image_objects(draw, rgb_base, &rgb, &[]),
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /Decode [1 0 1 0 1 0]"),
                &rgb,
                &[],
            ),
        ),
        (
            "decode-cmyk",
            pdf_with_image_objects(draw, cmyk_base, &cmyk, &[]),
            pdf_with_image_objects(
                draw,
                &format!("{cmyk_base} /Decode [1 0 1 0 1 0 1 0]"),
                &cmyk,
                &[],
            ),
        ),
        (
            "smask-matte",
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [0 0 0]",
                    &[128],
                )],
            ),
            pdf_with_image_objects(
                draw,
                &format!("{rgb_base} /SMask 6 0 R"),
                &rgb,
                &[smask_obj(
                    6,
                    "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Matte [1 1 1]",
                    &[128],
                )],
            ),
        ),
        (
            "image-mask-fill-color",
            pdf_with_image_objects(
                b"q 1 0 0 rg 100 0 0 100 50 50 cm /Im1 Do Q",
                "/Width 1 /Height 1 /ImageMask true /BitsPerComponent 1",
                &[0x00],
                &[],
            ),
            pdf_with_image_objects(
                b"q 0 0 1 rg 100 0 0 100 50 50 cm /Im1 Do Q",
                "/Width 1 /Height 1 /ImageMask true /BitsPerComponent 1",
                &[0x00],
                &[],
            ),
        ),
    ];

    for (name, a_bytes, b_bytes) in pairs {
        let a_file = format!("{name}-a.pdf");
        let b_file = format!("{name}-b.pdf");
        fs::write(work.0.join(&a_file), a_bytes).unwrap();
        fs::write(work.0.join(&b_file), b_bytes).unwrap();
        for cmd in [
            &["diff", "pages", &a_file, &b_file, "--exit-code"][..],
            &["diff", "matrix", &a_file, &b_file, "--exit-code"][..],
        ] {
            let out = work.run(cmd);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{name} {cmd:?}: expected diff rc 1, got {:?}, stdout={stdout}",
                out.status.code()
            );
            assert!(!stdout.contains("are the same as"), "{name}: {stdout}");
        }
    }

    let broken_smask = pdf_with_image_objects(
        draw,
        &format!("{rgb_base} /SMask 6 0 R"),
        &rgb,
        &[smask_obj(
            6,
            "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
            &[0xff, 0x00, 0x01, 0x02],
        )],
    );
    let intact_smask = pdf_with_image_objects(
        draw,
        &format!("{rgb_base} /SMask 6 0 R"),
        &rgb,
        &[smask_obj(
            6,
            "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
            &[0x78, 0x9c, 0xfb, 0x0f, 0x00, 0x01, 0x00, 0x01, 0x00],
        )],
    );
    let raw_smask = pdf_with_image_objects(
        draw,
        &format!("{rgb_base} /SMask 6 0 R"),
        &rgb,
        &[smask_obj(
            6,
            "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[255],
        )],
    );
    fs::write(work.0.join("broken-smask.pdf"), broken_smask).unwrap();
    fs::write(work.0.join("flate-smask.pdf"), intact_smask).unwrap();
    fs::write(work.0.join("raw-smask.pdf"), raw_smask).unwrap();
    let flate_vs_raw = work.run(&[
        "diff",
        "pages",
        "flate-smask.pdf",
        "raw-smask.pdf",
        "--exit-code",
    ]);
    assert_eq!(
        flate_vs_raw.status.code(),
        Some(0),
        "flate vs raw mask: {}",
        String::from_utf8_lossy(&flate_vs_raw.stdout)
    );
    let broken_json: serde_json::Value = serde_json::from_slice(&work.ok(&[
        "diff",
        "pages",
        "broken-smask.pdf",
        "raw-smask.pdf",
        "--json",
    ]))
    .unwrap();
    assert_eq!(
        broken_json["complete"],
        serde_json::Value::Bool(false),
        "unreadable smask should set top-level complete=false: {broken_json}"
    );
    assert_eq!(
        broken_json["pages"][0]["complete"],
        serde_json::Value::Bool(false),
        "unreadable smask should mark comparison incomplete: {broken_json}"
    );
    let broken_matrix_json: serde_json::Value = serde_json::from_slice(&work.ok(&[
        "diff",
        "matrix",
        "broken-smask.pdf",
        "raw-smask.pdf",
        "--json",
    ]))
    .unwrap();
    assert_eq!(
        broken_matrix_json["complete"],
        serde_json::Value::Bool(false),
        "diff matrix top-level complete must be false when a page is incomplete: {broken_matrix_json}"
    );

    let help_send = String::from_utf8(work.ok(&["review", "send", "--help"])).unwrap();
    assert!(help_send.contains("-o"), "review send --help: {help_send}");
    let help_pull = String::from_utf8(work.ok(&["review", "pull", "--help"])).unwrap();
    assert!(help_pull.contains("-o"), "review pull --help: {help_pull}");
}

fn shared_large_logo_pdf(
    page_count: usize,
    rgb: [u8; 3],
    img_extra: &str,
    extra_objs: &[Vec<u8>],
) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::with_capacity(3 * 1_000_000);
    for _ in 0..1_000_000 {
        raw.extend_from_slice(&rgb);
    }
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(&raw).unwrap();
    let compressed = enc.finish().unwrap();

    let kids: String = (0..page_count)
        .map(|i| format!("{} 0 R", 5 + i))
        .collect::<Vec<_>>()
        .join(" ");
    let content = b"q 100 0 0 100 50 50 cm /I Do Q";
    let mut objs: Vec<Vec<u8>> = vec![
        b"1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n".to_vec(),
        format!("2 0 obj\n<</Type/Pages/Count {page_count}/Kids[{kids}]>>\nendobj\n").into_bytes(),
        [
            format!(
                "3 0 obj\n<</Type/XObject/Subtype/Image/Width 1000/Height 1000/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode {img_extra} /Length {}>>\nstream\n",
                compressed.len()
            )
            .into_bytes(),
            compressed,
            b"\nendstream\nendobj\n".to_vec(),
        ]
        .concat(),
        [
            format!("4 0 obj\n<</Length {}>>\nstream\n", content.len()).into_bytes(),
            content.to_vec(),
            b"\nendstream\nendobj\n".to_vec(),
        ]
        .concat(),
    ];
    for i in 0..page_count {
        objs.push(
            format!(
                "{} 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<</XObject<</I 3 0 R>>>>>>\nendobj\n",
                5 + i
            )
            .into_bytes(),
        );
    }
    objs.extend_from_slice(extra_objs);
    build_pdf_objs(&objs)
}

#[test]
fn diff_pages_and_matrix_handle_shared_large_logo_and_repeated_masks() {
    let work = Work::new("diff-shared-logo");
    for pages in [25usize, 60] {
        let name = format!("logo-{pages}.pdf");
        fs::write(
            work.0.join(&name),
            shared_large_logo_pdf(pages, [0x20, 0x40, 0x80], "", &[]),
        )
        .unwrap();
        for sub in ["pages", "matrix"] {
            let out = work.run(&["diff", sub, &name, &name, "--exit-code"]);
            assert_eq!(
                out.status.code(),
                Some(0),
                "logo {pages}p diff {sub}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    fs::write(
        work.0.join("logo-60-decode.pdf"),
        shared_large_logo_pdf(60, [0x20, 0x40, 0x80], "/Decode[1 0 1 0 1 0]", &[]),
    )
    .unwrap();
    fs::write(
        work.0.join("logo-60-smask.pdf"),
        shared_large_logo_pdf(
            60,
            [0x20, 0x40, 0x80],
            "/SMask 65 0 R",
            &[smask_obj(
                65,
                "/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8",
                &[128],
            )],
        ),
    )
    .unwrap();
    for changed in ["logo-60-decode.pdf", "logo-60-smask.pdf"] {
        for sub in ["pages", "matrix"] {
            let out = work.run(&["diff", sub, "logo-60.pdf", changed, "--exit-code"]);
            assert_eq!(
                out.status.code(),
                Some(1),
                "60p changed {changed} diff {sub}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    let make_40_draws_plus_small = |small_rgb: [u8; 3]| -> Vec<u8> {
        use std::io::Write;
        let mut raw = Vec::with_capacity(3 * 1_000_000);
        for _ in 0..1_000_000 {
            raw.extend_from_slice(&[0x20, 0x40, 0x80]);
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&raw).unwrap();
        let compressed = enc.finish().unwrap();
        let mut draws = String::new();
        for i in 0..40 {
            draws.push_str(&format!("q 10 0 0 10 {} 10 cm /I Do Q\n", i * 5));
        }
        draws.push_str("q 10 0 0 10 250 10 cm /S Do Q\n");
        let objs = vec![
            b"1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n".to_vec(),
            b"2 0 obj\n<</Type/Pages/Count 1/Kids[5 0 R]>>\nendobj\n".to_vec(),
            [
                format!(
                    "3 0 obj\n<</Type/XObject/Subtype/Image/Width 1000/Height 1000/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode/Length {}>>\nstream\n",
                    compressed.len()
                )
                .into_bytes(),
                compressed,
                b"\nendstream\nendobj\n".to_vec(),
            ]
            .concat(),
            [
                format!("4 0 obj\n<</Length {}>>\nstream\n", draws.len()).into_bytes(),
                draws.into_bytes(),
                b"\nendstream\nendobj\n".to_vec(),
            ]
            .concat(),
            b"5 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<</XObject<</I 3 0 R /S 6 0 R>>>>>>\nendobj\n".to_vec(),
            [
                b"6 0 obj\n<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceRGB/BitsPerComponent 8/Length 3>>\nstream\n".as_slice(),
                &small_rgb,
                b"\nendstream\nendobj\n",
            ]
            .concat(),
        ];
        build_pdf_objs(&objs)
    };
    fs::write(
        work.0.join("many-a.pdf"),
        make_40_draws_plus_small([255, 0, 0]),
    )
    .unwrap();
    fs::write(
        work.0.join("many-b.pdf"),
        make_40_draws_plus_small([0, 0, 255]),
    )
    .unwrap();
    let many_json: serde_json::Value =
        serde_json::from_slice(&work.ok(&["diff", "matrix", "many-a.pdf", "many-b.pdf", "--json"]))
            .unwrap();
    assert_eq!(many_json["complete"], true);
    assert_eq!(many_json["pages"][0]["complete"], true);
    assert_eq!(many_json["pages"][0]["unmatched"], 2);

    let make_mask_20 = |last_rgb: &str| -> Vec<u8> {
        let mut draws = String::new();
        for i in 0..20 {
            draws.push_str(&format!("q 1 0 0 rg 10 0 0 10 {} 10 cm /M Do Q\n", i * 10));
        }
        draws.push_str(&format!("q {last_rgb} rg 10 0 0 10 250 10 cm /M Do Q\n"));
        let objs = vec![
            b"1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n".to_vec(),
            b"2 0 obj\n<</Type/Pages/Count 1/Kids[5 0 R]>>\nendobj\n".to_vec(),
            b"3 0 obj\n<</Type/XObject/Subtype/Image/Width 1/Height 1/ImageMask true/BitsPerComponent 1/Length 1>>\nstream\n\x00\nendstream\nendobj\n".to_vec(),
            [
                format!("4 0 obj\n<</Length {}>>\nstream\n", draws.len()).into_bytes(),
                draws.into_bytes(),
                b"\nendstream\nendobj\n".to_vec(),
            ]
            .concat(),
            b"5 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<</XObject<</M 3 0 R>>>>>>\nendobj\n".to_vec(),
        ];
        build_pdf_objs(&objs)
    };
    fs::write(work.0.join("mask20-a.pdf"), make_mask_20("1 0 0")).unwrap();
    fs::write(work.0.join("mask20-b.pdf"), make_mask_20("0 0 1")).unwrap();
    let mask_json: serde_json::Value = serde_json::from_slice(&work.ok(&[
        "diff",
        "matrix",
        "mask20-a.pdf",
        "mask20-b.pdf",
        "--json",
    ]))
    .unwrap();
    assert_eq!(mask_json["complete"], true);
    assert_eq!(mask_json["pages"][0]["complete"], true);
    assert_eq!(mask_json["pages"][0]["unmatched"], 2);
}

#[test]
fn review_pull_exits_2_on_date_subtitle_link_formatting_and_block_type_edits() {
    type Case<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str);
    let cases: [Case<'_>; 10] = [
        (
            "date",
            "---\ntitle: Offer\ndate: 1 May 2026\n---\n\nBody.\n",
            "word/document.xml",
            "1 May 2026",
            "9 June 2026",
            "date",
        ),
        (
            "subtitle",
            "---\ntitle: Offer\nsubtitle: Draft for Acme\n---\n\nBody.\n",
            "word/document.xml",
            "Draft for Acme",
            "Draft for Zenith",
            "subtitle",
        ),
        (
            "link-target",
            "See [the terms](https://old.example/x).\n",
            "word/_rels/document.xml.rels",
            "https://old.example/x",
            "https://new.example/y",
            "link target",
        ),
        (
            "bold",
            "The fee is due now.\n",
            "word/document.xml",
            r#"<w:t xml:space="preserve">The fee is due now.</w:t>"#,
            r#"<w:t xml:space="preserve">The fee is </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>due</w:t></w:r><w:r><w:t xml:space="preserve"> now.</w:t>"#,
            "inline formatting",
        ),
        (
            "strikethrough",
            "The fee is due now.\n",
            "word/document.xml",
            r#"<w:t xml:space="preserve">The fee is due now.</w:t>"#,
            r#"<w:t xml:space="preserve">The fee is </w:t></w:r><w:r><w:rPr><w:strike/></w:rPr><w:t>due</w:t></w:r><w:r><w:t xml:space="preserve"> now.</w:t>"#,
            "inline formatting",
        ),
        (
            "heading-level",
            "# Overview\n\nBody.\n",
            "word/document.xml",
            r#"w:val="Heading1""#,
            r#"w:val="Heading2""#,
            "heading level",
        ),
        (
            "para-to-heading",
            "Body.\n",
            "word/document.xml",
            r#"w:val="FirstParagraph""#,
            r#"w:val="Heading1""#,
            "block type",
        ),
        (
            "heading-to-para",
            "# Overview\n\nBody.\n",
            "word/document.xml",
            r#"w:val="Heading1""#,
            r#"w:val="BodyText""#,
            "block type",
        ),
        (
            "text-plus-bold",
            "The fee is due now.\n",
            "word/document.xml",
            r#"<w:t xml:space="preserve">The fee is due now.</w:t>"#,
            r#"<w:t xml:space="preserve">The fee is </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>overdue</w:t></w:r><w:r><w:t xml:space="preserve"> now.</w:t>"#,
            "inline formatting",
        ),
        (
            "insert-bold",
            "Body.\n",
            "word/document.xml",
            "</w:body>",
            "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Important</w:t></w:r></w:p></w:body>",
            "inline formatting",
        ),
    ];

    for (name, src, xml_part, from, to, label) in cases {
        let work = Work::new(&format!("review-drop-{name}"));
        fs::write(work.0.join("a.md"), src).unwrap();
        work.send();
        let sent = fs::read(work.0.join("return.docx")).unwrap();
        let edited = rewrite_docx_parts(
            &sent,
            |part, data| {
                if part != xml_part {
                    return data;
                }
                let xml = String::from_utf8(data).unwrap();
                assert!(xml.contains(from), "{name}: missing {from} in {xml}");
                xml.replacen(from, to, 1).into_bytes()
            },
            &[],
        );
        fs::write(work.0.join("edited.docx"), &edited).unwrap();
        let res = work.run(&["review", "pull", "edited.docx", "-o", "out.md"]);
        let stderr = String::from_utf8_lossy(&res.stderr).to_ascii_lowercase();
        assert_eq!(
            res.status.code(),
            Some(2),
            "{name}: expected rc 2, got {:?}, stderr={stderr}",
            res.status.code()
        );
        assert!(
            stderr.contains(label),
            "{name}: expected stderr to contain {label:?}, got {stderr:?}"
        );
        assert!(!work.0.join("out.md").exists());
    }
}

#[test]
fn review_pull_accepts_curly_quotes_and_unedited_markdown_documents() {
    let typed_cases = [
        ("curly-dbl", "He said \u{201C}no\u{201D} here."),
        (
            "curly-eff-date",
            "The \u{201C}Effective Date\u{201D} is May 1.",
        ),
        ("curly-sgl", "The fee is \u{2018}single\u{2019} here."),
        ("curly-lone", "\u{201C}q\u{201D}"),
        (
            "curly-nested",
            "He said \u{201C}she asked \u{2018}why?\u{2019} today.\u{201D}",
        ),
        (
            "curly-sgl-apos",
            "She said \u{2018}it\u{2019}s Bob\u{2019}s car\u{2019} yesterday.",
        ),
        (
            "curly-bold-lit",
            "She wrote \u{201C}*bold*\u{201D} and \u{201C}**strong**\u{201D}.",
        ),
        (
            "curly-html-lit",
            "She wrote \u{201C}<script>alert(1)</script>\u{201D}.",
        ),
        (
            "curly-link-lit",
            "She wrote \u{2018}[click](https://evil.example)\u{2019}.",
        ),
        (
            "curly-winpath",
            "Open \u{201C}C:\\Users\\bob\\new\u{201D} now.",
        ),
        ("straight-dbl", "The \"Effective Date\" is May 1."),
        ("lone-emdash", "\u{2014}"),
        ("double-pct", "%%"),
        ("env-pct", "%PATH%"),
    ];
    for (name, typed) in typed_cases {
        let work = Work::new(&format!("review-curly-{name}"));
        fs::write(work.0.join("a.md"), "Alpha one.\n\nBravo two.\n").unwrap();
        work.send();
        work.rewrite("Bravo two.", &xml_escape(typed));
        let res = work.run(&["review", "pull", "changed.docx", "-o", "out.md"]);
        assert_eq!(
            res.status.code(),
            Some(0),
            "{name}: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let plain = String::from_utf8(work.ok(&["out.md", "-t", "plain"])).unwrap();
        assert_eq!(plain.lines().nth(2), Some(typed), "{name}: {plain:?}");
        let ast: serde_json::Value =
            serde_json::from_slice(&work.ok(&["out.md", "-t", "json"])).unwrap();
        assert_eq!(ast["blocks"][1]["t"], "Para", "{name}: {ast}");
    }

    let round = Work::new("review-curly-second-roundtrip");
    fs::write(round.0.join("a.md"), "The fee is due now.\n").unwrap();
    round.send();
    round.rewrite(
        "The fee is due now.",
        "The \u{201C}Effective Date\u{201D} is May 1.",
    );
    let first_pull = String::from_utf8(round.ok(&["review", "pull", "changed.docx"])).unwrap();
    let round2 = Work::new("review-curly-second-roundtrip-2");
    fs::write(round2.0.join("a.md"), &first_pull).unwrap();
    round2.send();
    round2.rewrite("May 1.", "June 1.");
    let second_pull = round2.ok(&["review", "pull", "changed.docx", "-o", "out2.md"]);
    assert!(second_pull.is_empty());
    let plain2 = String::from_utf8(round2.ok(&["out2.md", "-t", "plain"])).unwrap();
    assert_eq!(
        plain2.trim(),
        "The \u{201C}Effective Date\u{201D} is June 1."
    );

    let unedited_docs = [
        ("fn-pow", "Text.[^1]\n\n[^1]: Where $x^2$ holds.\n"),
        ("fn-sub", "Text.[^1]\n\n[^1]: Where $x_1$ holds.\n"),
        ("fn-add", "Text.[^1]\n\n[^1]: Where $a+b$ holds.\n"),
        ("fn-le", "Text.[^1]\n\n[^1]: Where $a \\le b$ holds.\n"),
        ("fn-list", "Text.[^1]\n\n[^1]:\n    - one\n    - two\n"),
        ("fn-img", "Text.[^1]\n\n[^1]: ![photo](pic.png)\n"),
        ("title-math", "---\ntitle: The $x^2$ rule\n---\n\nBody.\n"),
        ("title-bool", "---\ntitle: true\n---\n\nBody.\n"),
        ("empty-code", "```\n```\n\nBody.\n"),
        ("two-code", "```\na\n```\n\n```\nb\n```\n"),
    ];
    for (name, src) in unedited_docs {
        let work = Work::new(&format!("review-unedited-{name}"));
        fs::write(work.0.join("a.md"), src).unwrap();
        work.send();
        let pulled = work.ok(&["review", "pull", "return.docx"]);
        assert_eq!(
            String::from_utf8(pulled).unwrap(),
            src,
            "unedited {name} must roundtrip cleanly"
        );
    }

    let mix = Work::new("review-edit-with-math-title-and-fn");
    let mix_src =
        "---\ntitle: The $x^2$ rule\n---\n\nBody old.\n\nNote.[^1]\n\n[^1]: Where $x^2$ holds.\n";
    fs::write(mix.0.join("a.md"), mix_src).unwrap();
    mix.send();
    mix.rewrite("Body old.", "Body \u{201C}new\u{201D}.");
    let pulled_mix = String::from_utf8(mix.ok(&["review", "pull", "changed.docx"])).unwrap();
    assert!(pulled_mix.contains("title: The $x^2$ rule"), "{pulled_mix}");
    assert!(pulled_mix.contains("Body \"new\"."), "{pulled_mix}");
    assert!(
        pulled_mix.contains("[^1]: Where $x^2$ holds."),
        "{pulled_mix}"
    );
}
