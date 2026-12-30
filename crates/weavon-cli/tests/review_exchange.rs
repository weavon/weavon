//! Local Word review and native conversion predicates.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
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
fn b1_tracked_deletion_with_comment_on_other_or_deleted_paragraph_refuses() {
    let work = Work::new("b1-comment-del");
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
fn b1_lists_and_tables_preserve_para_id_and_pull_edits() {
    let work = Work::new("b1-lists-tables");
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
fn b2_ambiguous_omml_equations_fall_back_to_latex_for_accessible_html_and_pdf() {
    let work = Work::new("b2-dup-omml");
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
fn b3_markdown_splicing_deletes_heading_cleanly_and_handles_inline_markup_and_wraps() {
    let work = Work::new("b3-heading-del");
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

    let work2 = Work::new("b3-markup-wrap");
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
fn d3_preexisting_review_relationship_id_allocates_free_id() {
    let work = Work::new("d3-free-rid");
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
fn m1_m5_m6_m7_and_b4_truth_access_destination_and_ixbrl_routing() {
    let work = Work::new("m1-m7-b4");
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
