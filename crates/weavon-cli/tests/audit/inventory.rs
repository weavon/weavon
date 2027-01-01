use serde_json::Value;

use super::{TINY_PNG, Work, json, text, tracked_docx};

pub(super) fn write_zip(work: &Work, name: &str, entries: &[(&str, &[u8])]) {
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    for &(path, bytes) in entries {
        writer
            .write_deflated(path, bytes)
            .expect("zip entry is written");
    }
    let bytes = writer.finish().expect("zip archive finishes");
    std::fs::write(work.0.join(name), bytes).expect("zip file is written");
}

pub(super) const DOCX_ROOT_RELS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

pub(super) const DOCX_CONTENT_TYPES: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#;

pub(super) fn find_inventory<'a>(
    report: &'a Value,
    kind: &str,
    source: Option<&str>,
) -> Option<&'a Value> {
    report["inventory"].as_array()?.iter().find(|item| {
        item["kind"] == kind && (source.is_none() || item["source"].as_str() == source)
    })
}

#[test]
fn docx_header_loss_is_detected_and_fails_strict_audit() {
    let work = Work::new("docx-header-loss");
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
</Relationships>"#;
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:r><w:t>Master Services Agreement body text.</w:t></w:r></w:p>
    <w:sectPr>
      <w:headerReference w:type="default" r:id="rId1"/>
      <w:footerReference w:type="default" r:id="rId2"/>
    </w:sectPr>
  </w:body>
</w:document>"#;
    let header = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p><w:r><w:t>Liability cap: GBP 25M</w:t></w:r></w:p>
</w:hdr>"#;
    let footer = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p><w:r><w:t>Confidential commercial terms</w:t></w:r></w:p>
</w:ftr>"#;
    write_zip(
        &work,
        "contract.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document),
            ("word/header1.xml", header),
            ("word/footer1.xml", footer),
        ],
    );

    let out = work.run(&[
        "audit",
        "contract.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    let header_item =
        find_inventory(&report, "header", Some("word/header1.xml")).expect("header inventory item");
    assert_eq!(header_item["state"], "lost", "{report}");
    let footer_item =
        find_inventory(&report, "footer", Some("word/footer1.xml")).expect("footer inventory item");
    assert_eq!(footer_item["state"], "lost", "{report}");
    assert_eq!(report["summary"]["status"], "dropped", "{report}");

    let convert = work.run(&[
        "contract.docx",
        "-t",
        "markdown",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(convert.status.code(), Some(1), "{}", text(&convert.stderr));
    let convert_report = json(&convert.stderr);
    assert_eq!(
        find_inventory(&convert_report, "header", Some("word/header1.xml"))
            .expect("header in loss-report")["state"],
        "lost"
    );
}

#[test]
fn docx_renamed_xml_namespace_prefix_comment_is_detected_and_preserved() {
    let work = Work::new("docx-renamed-ns");
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>
</Relationships>"#;
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:commentRangeStart w:id="0"/>
      <w:r><w:t>Reviewed clause.</w:t></w:r>
      <w:commentRangeEnd w:id="0"/>
      <w:r><w:commentReference w:id="0"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
    let comments = br#"<?xml version="1.0" encoding="UTF-8"?>
<foo:comments xmlns:foo="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <foo:comment foo:id="0" foo:author="Counsel" foo:date="2026-01-01T00:00:00Z">
    <foo:p><foo:r><foo:t>Check indemnity carveout</foo:t></foo:r></foo:p>
  </foo:comment>
</foo:comments>"#;
    write_zip(
        &work,
        "renamed.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document),
            ("word/comments.xml", comments),
        ],
    );

    let out = work.run(&[
        "audit",
        "renamed.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    let codes: Vec<&str> = report["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["code"].as_str())
        .collect();
    assert!(codes.contains(&"office-comment-dropped"), "{report}");
    let comment_item = find_inventory(&report, "comments", Some("word/comments.xml"))
        .expect("comments inventory item");
    assert_eq!(comment_item["state"], "lost", "{report}");

    let kept = work.run(&[
        "renamed.docx",
        "-t",
        "markdown",
        "--track-changes=all",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(kept.status.code(), Some(0), "{}", text(&kept.stderr));
    let markdown = text(&kept.stdout);
    assert!(
        markdown.contains("Check indemnity carveout"),
        "comment text missing from output: {markdown}"
    );
    let kept_report = json(&kept.stderr);
    assert_eq!(
        find_inventory(&kept_report, "comments", Some("word/comments.xml"))
            .expect("kept comments item")["state"],
        "kept"
    );
}

#[test]
fn docx_unknown_opc_part_is_inventoried_as_not_checked_and_fails_strict() {
    let work = Work::new("docx-unknown-part");
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Body text.</w:t></w:r></w:p></w:body>
</w:document>"#;
    let custom =
        br#"<?xml version="1.0" encoding="UTF-8"?><custom><clause>Secret</clause></custom>"#;
    write_zip(
        &work,
        "custom.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/document.xml", document),
            ("customXml/item1.xml", custom),
        ],
    );

    let strict = work.run(&[
        "audit",
        "custom.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(strict.status.code(), Some(1), "{}", text(&strict.stdout));
    let report = json(&strict.stdout);
    let part = find_inventory(&report, "opc-part", Some("customXml/item1.xml"))
        .expect("unknown part in inventory");
    assert_eq!(part["state"], "not_checked", "{report}");
    assert_eq!(report["summary"]["status"], "not_checked", "{report}");

    let dropped_only = work.run(&[
        "audit",
        "custom.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        dropped_only.status.code(),
        Some(0),
        "{}",
        text(&dropped_only.stdout)
    );

    let replayed = work.run(&[
        "audit",
        "custom.docx",
        "--to",
        "docx",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        replayed.status.code(),
        Some(0),
        "{}",
        text(&replayed.stdout)
    );
    let replayed_report = json(&replayed.stdout);
    assert_eq!(
        find_inventory(&replayed_report, "opc-part", Some("customXml/item1.xml"))
            .expect("replayed part")["state"],
        "kept"
    );
}

#[test]
fn pdf_page_layout_is_not_checked_and_fails_strict_audit() {
    let work = Work::new("pdf-layout-not-checked");
    work.write(
        "paper.md",
        "---\npdf-columns: 2\n---\n\n# Paper\n\nFirst column text.\n\nSecond column text.\n",
    );
    let pdf = work.run(&["paper.md", "-o", "paper.pdf"]);
    assert!(pdf.status.success(), "{}", text(&pdf.stderr));

    let out = work.run(&[
        "audit",
        "paper.pdf",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    let layout = find_inventory(&report, "page-layout", None).expect("page-layout inventory item");
    assert_eq!(layout["state"], "not_checked", "{report}");
    assert_eq!(report["summary"]["status"], "not_checked", "{report}");

    let convert = work.run(&[
        "paper.pdf",
        "-t",
        "markdown",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(convert.status.code(), Some(1), "{}", text(&convert.stderr));
    let convert_report = json(&convert.stderr);
    assert_eq!(
        find_inventory(&convert_report, "page-layout", None).expect("page-layout")["state"],
        "not_checked"
    );
}

#[test]
fn pptx_excluded_speaker_notes_and_hidden_slide_are_omitted_on_purpose() {
    let work = Work::new("pptx-omitted-on-purpose");
    let root_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
    let pres = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
</p:presentation>"#;
    let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
</Relationships>"#;
    let slide1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Public deck headline</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#;
    let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
</Relationships>"#;
    let notes1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Internal speaker note</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>
</p:notes>"#;
    let slide2_hidden = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld show="0" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Hidden appendix slide</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#;
    write_zip(
        &work,
        "deck.pptx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", root_rels),
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide1),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
            ("ppt/notesSlides/notesSlide1.xml", notes1),
            ("ppt/slides/slide2.xml", slide2_hidden),
        ],
    );

    let out = work.run(&[
        "audit",
        "deck.pptx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    assert_eq!(
        find_inventory(&report, "speaker-notes", None).expect("speaker-notes")["state"],
        "omitted_on_purpose",
        "{report}"
    );
    assert_eq!(
        find_inventory(&report, "hidden-slides", None).expect("hidden-slides")["state"],
        "omitted_on_purpose",
        "{report}"
    );
    assert_eq!(
        find_inventory(&report, "slides", None).expect("visible slides")["state"],
        "kept",
        "{report}"
    );
}

#[test]
fn clean_markdown_to_html_passes_strict_fail_on_any_with_all_kept() {
    let work = Work::new("md-html-strict");
    work.write("doc.md", "# Quarterly Update\n\nRevenue grew cleanly.\n");
    let out = work.run(&[
        "doc.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let report = json(&out.stderr);
    assert_eq!(
        report["summary"]["status"], "no_recorded_events",
        "{report}"
    );
    assert_eq!(report["summary"]["inventory"]["lost"], 0, "{report}");
    assert_eq!(report["summary"]["inventory"]["not_checked"], 0, "{report}");
    assert_eq!(
        find_inventory(&report, "body", None).expect("body item")["state"],
        "kept",
        "{report}"
    );
}

#[test]
fn docx_renamed_q_prefix_on_document_and_header_is_resolved_by_namespace_uri() {
    let work = Work::new("docx-renamed-q");
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
</Relationships>"#;
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<q:document xmlns:q="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <q:body>
    <q:p>
      <q:r><q:t>Primary clause text. </q:t></q:r>
      <q:ins q:id="1" q:author="Reviewer"><q:r><q:t>Added obligation.</q:t></q:r></q:ins>
    </q:p>
    <q:sectPr><q:headerReference q:type="default" rel:id="rId1"/></q:sectPr>
  </q:body>
</q:document>"#;
    let header = br#"<?xml version="1.0" encoding="UTF-8"?>
<q:hdr xmlns:q="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <q:p><q:r><q:t>Header cap GBP 10M</q:t></q:r></q:p>
</q:hdr>"#;
    write_zip(
        &work,
        "renamed_q.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document),
            ("word/header1.xml", header),
        ],
    );

    let out = work.run(&[
        "audit",
        "renamed_q.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    let codes: Vec<&str> = report["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["code"].as_str())
        .collect();
    assert!(codes.contains(&"office-tracked-change-dropped"), "{report}");
    assert!(codes.contains(&"office-header-lost"), "{report}");
    assert_eq!(
        find_inventory(&report, "body", Some("word/document.xml")).expect("body")["state"],
        "kept",
        "{report}"
    );
    assert_eq!(
        find_inventory(&report, "header", Some("word/header1.xml")).expect("header")["state"],
        "lost",
        "{report}"
    );
    assert_eq!(
        find_inventory(&report, "tracked-changes", Some("word/document.xml")).expect("changes")["state"],
        "lost",
        "{report}"
    );
}

#[cfg(feature = "lua")]
#[test]
fn output_check_detects_dropped_body_even_when_other_loss_events_exist() {
    let work = Work::new("dropped-body-output-check");
    work.write(
        "doc.md",
        "# Contract\n\nLiability cap is twenty five million pounds.\n\n```{=latex}\n\\newpage\n```\n",
    );
    work.write(
        "drop_writer.lua",
        "function Writer(doc, opts) return 'stub' end\n",
    );
    let out = work.run(&[
        "doc.md",
        "-t",
        "./drop_writer.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let report = json(&out.stderr);
    assert_eq!(
        find_inventory(&report, "body", Some("doc.md")).expect("body")["state"],
        "lost",
        "{report}"
    );
    let codes: Vec<&str> = report["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["code"].as_str())
        .collect();
    assert!(codes.contains(&"source-body-lost"), "{report}");
}

#[test]
fn pdf_output_marks_page_layout_not_checked_and_fails_strict_audit() {
    let work = Work::new("pdf-target-layout");
    work.write("doc.md", "# Brief\n\nSimple body paragraph.\n");
    let out = work.run(&[
        "audit",
        "doc.md",
        "--to",
        "pdf",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    let report = json(&out.stdout);
    assert_eq!(
        find_inventory(&report, "page-layout", None).expect("page-layout")["state"],
        "not_checked",
        "{report}"
    );
    assert_eq!(report["summary"]["status"], "not_checked", "{report}");
}

#[cfg(feature = "lua")]
#[test]
fn strict_inventory_catches_missing_truncated_duplicated_and_mutated_body() {
    let work = Work::new("strict-body-checks");
    work.write(
        "head.md",
        "The customer may cancel this agreement immediately.\n\nPenalty applies.\n",
    );
    work.write(
        "writer.lua",
        "function Writer(doc, opts) return 'The customer may cancel this agreement immediately.' end\n",
    );
    for (args, use_stderr) in [
        (
            vec![
                "head.md",
                "-t",
                "./writer.lua",
                "--loss-report=json",
                "--fail-on",
                "any",
            ],
            true,
        ),
        (
            vec![
                "audit",
                "head.md",
                "-t",
                "./writer.lua",
                "--format",
                "json",
                "--fail-on",
                "any",
            ],
            false,
        ),
        (
            vec![
                "check",
                "audit",
                "head.md",
                "-t",
                "./writer.lua",
                "--format",
                "json",
                "--fail-on",
                "any",
            ],
            false,
        ),
    ] {
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{args:?}: {}",
            text(&out.stderr)
        );
        let report = json(if use_stderr { &out.stderr } else { &out.stdout });
        assert_eq!(
            find_inventory(&report, "body", None).expect("body")["state"],
            "lost",
            "{args:?}: {report}"
        );
    }

    work.write(
        "drop_second.lua",
        "function Pandoc(doc) doc.blocks:remove(2) return doc end\n",
    );
    let filtered = work.run(&[
        "head.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_second.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        filtered.status.code(),
        Some(1),
        "{}",
        text(&filtered.stderr)
    );
    let filtered_report = json(&filtered.stderr);
    assert_eq!(
        find_inventory(&filtered_report, "body", None).expect("body")["state"],
        "lost",
        "{filtered_report}"
    );

    work.write(
        "only_first.html",
        "<!DOCTYPE html><html><body><p>The customer may cancel this agreement immediately.</p></body></html>\n",
    );
    let templated = work.run(&[
        "head.md",
        "-t",
        "html",
        "--template",
        "only_first.html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        templated.status.code(),
        Some(1),
        "{}",
        text(&templated.stderr)
    );
    assert_eq!(
        find_inventory(&json(&templated.stderr), "body", None).expect("body")["state"],
        "lost"
    );

    work.write(
        "raw_and_drop.md",
        "The customer may cancel this agreement immediately.\n\nPenalty applies.\n\n```{=latex}\n\\newpage\n```\n",
    );
    let raw_drop = work.run(&[
        "raw_and_drop.md",
        "-t",
        "./writer.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(raw_drop.status.code(), Some(1));
    assert_eq!(
        find_inventory(&json(&raw_drop.stderr), "body", None).expect("body")["state"],
        "lost"
    );

    let prefix: String = (1..=34)
        .map(|i| format!("token{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    work.write("long.md", &format!("{prefix}\n\nAppendix clause.\n"));
    work.write(
        "trunc.lua",
        &format!("function Writer(doc, opts) return '{prefix}' end\n"),
    );
    let trunc = work.run(&[
        "long.md",
        "-t",
        "./trunc.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(trunc.status.code(), Some(1), "{}", text(&trunc.stderr));
    assert_eq!(
        find_inventory(&json(&trunc.stderr), "body", None).expect("body")["state"],
        "lost"
    );

    work.write(
        "dup.md",
        "The customer may cancel this agreement immediately.\n\nThe customer may cancel this agreement immediately.\n",
    );
    let dup = work.run(&[
        "dup.md",
        "-t",
        "./writer.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(dup.status.code(), Some(1), "{}", text(&dup.stderr));
    assert_eq!(
        find_inventory(&json(&dup.stderr), "body", None).expect("body")["state"],
        "lost"
    );

    work.write("debit.md", "Debit 4500 dollars.\n");
    work.write(
        "mutate.lua",
        "function Writer(doc, opts) return 'dollars 45000 debited.' end\n",
    );
    let mutated = work.run(&[
        "debit.md",
        "-t",
        "./mutate.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mutated.status.code(), Some(1), "{}", text(&mutated.stderr));
    assert_eq!(
        find_inventory(&json(&mutated.stderr), "body", None).expect("body")["state"],
        "lost"
    );
}

#[test]
fn folder_and_build_propagate_loss_fail_on_to_exit_code_and_json_receipt() {
    let work = Work::new("folder-fail-on");
    work.write("drop.md", "[Terms](https://example.org/terms)\n");

    let dir_fail = work.run(&[
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        dir_fail.status.code(),
        Some(1),
        "{}",
        text(&dir_fail.stderr)
    );

    let dir_json = work.run(&[
        "--json",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out_json",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        dir_json.status.code(),
        Some(1),
        "{}",
        text(&dir_json.stderr)
    );
    let summary = json(&dir_json.stdout);
    assert_eq!(summary["failed"], 1, "{summary}");
    assert_eq!(summary["succeeded"], 0, "{summary}");

    let build_fail = work.run(&[
        "build",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out2",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        build_fail.status.code(),
        Some(1),
        "{}",
        text(&build_fail.stderr)
    );

    let build_json = work.run(&[
        "--json",
        "build",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out2_json",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        build_json.status.code(),
        Some(1),
        "{}",
        text(&build_json.stderr)
    );
    let build_summary = json(&build_json.stdout);
    assert_eq!(build_summary["failed"], 1, "{build_summary}");
    assert_eq!(build_summary["succeeded"], 0, "{build_summary}");

    let never = work.run(&[
        "--json",
        "build",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out_never",
        "--loss-report=json",
        "--fail-on",
        "never",
    ]);
    assert_eq!(never.status.code(), Some(0), "{}", text(&never.stderr));
    let never_summary = json(&never.stdout);
    assert_eq!(never_summary["succeeded"], 1, "{never_summary}");
    assert_eq!(never_summary["failed"], 0, "{never_summary}");

    work.write("clean.md", "Preserved paragraph.\n");
    let mixed = work.run(&[
        "--json",
        "build",
        "clean.md",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out_mixed",
        "--keep-going",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mixed.status.code(), Some(1), "{}", text(&mixed.stderr));
    let mixed_summary = json(&mixed.stdout);
    assert_eq!(mixed_summary["total"], 2, "{mixed_summary}");
    assert_eq!(mixed_summary["succeeded"], 1, "{mixed_summary}");
    assert_eq!(mixed_summary["failed"], 1, "{mixed_summary}");

    let repeat = work.run(&[
        "--json",
        "build",
        "drop.md",
        "-t",
        "plain",
        "--output-dir",
        "out2_json",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(repeat.status.code(), Some(1), "{}", text(&repeat.stderr));
    let repeat_summary = json(&repeat.stdout);
    assert_eq!(repeat_summary["failed"], 1, "{repeat_summary}");
    assert_eq!(repeat_summary["succeeded"], 0, "{repeat_summary}");
}

#[cfg(feature = "lua")]
#[test]
fn pre_filter_structure_and_json_key_order_are_verified() {
    let work = Work::new("structure-and-json");
    std::fs::write(work.0.join("pixel.png"), TINY_PNG).expect("png");
    work.write("link.md", "[Terms](https://example.org/terms)\n");
    work.write("drop_link.lua", "function Link(el) return el.content end\n");
    let link = work.run(&[
        "link.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_link.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(link.status.code(), Some(1), "{}", text(&link.stderr));

    work.write("img.md", "Before ![](pixel.png) after.\n");
    work.write("drop_img.lua", "function Image(el) return {} end\n");
    let img = work.run(&[
        "img.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_img.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(img.status.code(), Some(1), "{}", text(&img.stderr));

    work.write("math1.md", "Math $y$.\n");
    work.write(
        "math2.md",
        "One two three four five six seven eight.\n\n$$x + 1$$\n",
    );
    work.write("drop_math.lua", "function Math(el) return {} end\n");
    for file in ["math1.md", "math2.md"] {
        let out = work.run(&[
            file,
            "-t",
            "html",
            "--lua-filter",
            "drop_math.lua",
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(out.status.code(), Some(1), "{file}: {}", text(&out.stderr));
    }

    work.write("tbl.md", "X | Y\n---|---\nA | B\n");
    work.write("drop_tbl.lua", "function Table(el) return {} end\n");
    let tbl = work.run(&[
        "tbl.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_tbl.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(tbl.status.code(), Some(1), "{}", text(&tbl.stderr));

    work.write(
        "meta.md",
        "---\ntitle: CriticalTitle\nauthor: RealAuthor\n---\n\nVisible body.\n",
    );
    work.write("drop_meta.lua", "function Meta(meta) return {} end\n");
    let meta_ok = work.run(&[
        "-s",
        "meta.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(meta_ok.status.code(), Some(0), "{}", text(&meta_ok.stderr));
    let meta_drop = work.run(&[
        "-s",
        "meta.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_meta.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        meta_drop.status.code(),
        Some(1),
        "{}",
        text(&meta_drop.stderr)
    );

    work.write("stub.lua", "function Writer(doc, opts) return 'stub' end\n");
    work.write(
        "eq.tex",
        "\\begin{document}\n\\begin{equation}y\\end{equation}\n\\end{document}\n",
    );
    let eq_ok = work.run(&[
        "eq.tex",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(eq_ok.status.code(), Some(0), "{}", text(&eq_ok.stderr));
    let eq = work.run(&[
        "eq.tex",
        "-t",
        "./stub.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(eq.status.code(), Some(1), "{}", text(&eq.stderr));
    assert_eq!(
        find_inventory(&json(&eq.stderr), "math", None).expect("math")["state"],
        "lost"
    );

    work.write(
        "c_first.json",
        r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"c":"LostAlpha","t":"Str"}]}]}"#,
    );
    for args in [
        vec![
            "c_first.json",
            "-t",
            "./stub.lua",
            "--loss-report=json",
            "--fail-on",
            "any",
        ],
        vec![
            "audit",
            "c_first.json",
            "-t",
            "./stub.lua",
            "--format",
            "json",
            "--fail-on",
            "any",
        ],
        vec![
            "check",
            "audit",
            "c_first.json",
            "-t",
            "./stub.lua",
            "--format",
            "json",
            "--fail-on",
            "any",
        ],
    ] {
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
}

#[cfg(feature = "lua")]
#[test]
fn office_inventory_verifies_part_multiplicity_media_revisions_and_comments() {
    let work = Work::new("office-strict-parts");
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
</Relationships>"#;
    let same_word_doc = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:r><w:t>Contract</w:t></w:r></w:p>
    <w:sectPr><w:headerReference w:type="default" r:id="rId1"/><w:footerReference w:type="default" r:id="rId2"/></w:sectPr>
  </w:body>
</w:document>"#;
    let hdr_same = br#"<?xml version="1.0" encoding="UTF-8"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Contract</w:t></w:r></w:p></w:hdr>"#;
    let ftr_same = br#"<?xml version="1.0" encoding="UTF-8"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Contract</w:t></w:r></w:p></w:ftr>"#;
    write_zip(
        &work,
        "same_word.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", same_word_doc),
            ("word/header1.xml", hdr_same),
            ("word/footer1.xml", ftr_same),
        ],
    );
    let same = work.run(&[
        "audit",
        "same_word.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(same.status.code(), Some(1), "{}", text(&same.stdout));
    let same_report = json(&same.stdout);
    assert_eq!(
        find_inventory(&same_report, "header", Some("word/header1.xml")).expect("header")["state"],
        "lost",
        "{same_report}"
    );
    assert_eq!(
        find_inventory(&same_report, "footer", Some("word/footer1.xml")).expect("footer")["state"],
        "lost",
        "{same_report}"
    );

    let hdr_x = br#"<?xml version="1.0" encoding="UTF-8"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>X</w:t></w:r></w:p></w:hdr>"#;
    let ftr_y = br#"<?xml version="1.0" encoding="UTF-8"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Y</w:t></w:r></w:p></w:ftr>"#;
    write_zip(
        &work,
        "short_hf.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", same_word_doc),
            ("word/header1.xml", hdr_x),
            ("word/footer1.xml", ftr_y),
        ],
    );
    let short_hf = work.run(&[
        "audit",
        "short_hf.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        short_hf.status.code(),
        Some(1),
        "{}",
        text(&short_hf.stdout)
    );
    let short_report = json(&short_hf.stdout);
    assert_eq!(
        find_inventory(&short_report, "header", Some("word/header1.xml")).expect("header")["state"],
        "lost"
    );
    assert_eq!(
        find_inventory(&short_report, "footer", Some("word/footer1.xml")).expect("footer")["state"],
        "lost"
    );

    let odt_content = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:text><text:p>RealBody</text:p></office:text></office:body>
</office:document-content>"#;
    let odt_styles = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:master-styles><style:master-page style:name="Standard">
    <style:header><text:p>RealBody</text:p></style:header>
    <style:footer><text:p>RealBody</text:p></style:footer>
  </style:master-page></office:master-styles>
</office:document-styles>"#;
    write_zip(
        &work,
        "same.odt",
        &[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", odt_content),
            ("styles.xml", odt_styles),
        ],
    );
    let odt_out = work.run(&[
        "audit",
        "same.odt",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(odt_out.status.code(), Some(1), "{}", text(&odt_out.stdout));
    let odt_report = json(&odt_out.stdout);
    assert_eq!(
        find_inventory(&odt_report, "header", None).expect("odt header")["state"],
        "lost"
    );
    assert_eq!(
        find_inventory(&odt_report, "footer", None).expect("odt footer")["state"],
        "lost"
    );

    std::fs::write(work.0.join("pixel.png"), TINY_PNG).expect("png");
    work.write("img_src.md", "Before ![](pixel.png) after.\n");
    let mk_docx = work.run(&["img_src.md", "-o", "img.docx"]);
    assert!(mk_docx.status.success(), "{}", text(&mk_docx.stderr));
    work.write(
        "text_only.lua",
        "function Writer(doc, opts) return 'Before after.' end\n",
    );
    work.write("drop_img.lua", "function Image(el) return {} end\n");
    let media_writer = work.run(&[
        "img.docx",
        "-t",
        "./text_only.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        media_writer.status.code(),
        Some(1),
        "{}",
        text(&media_writer.stderr)
    );
    assert_eq!(
        find_inventory(&json(&media_writer.stderr), "media", None).expect("media")["state"],
        "lost"
    );
    let media_filter = work.run(&[
        "img.docx",
        "-t",
        "html",
        "--lua-filter",
        "drop_img.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        media_filter.status.code(),
        Some(1),
        "{}",
        text(&media_filter.stderr)
    );
    assert_eq!(
        find_inventory(&json(&media_filter.stderr), "media", None).expect("media")["state"],
        "lost"
    );

    tracked_docx(&work);
    let tracked_html_ok = work.run(&[
        "tracked.docx",
        "-t",
        "html",
        "--track-changes=all",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        tracked_html_ok.status.code(),
        Some(0),
        "{}",
        text(&tracked_html_ok.stderr)
    );
    work.write(
        "strip_span.lua",
        "function Span(el) return el.content end\n",
    );
    let stripped = work.run(&[
        "tracked.docx",
        "-t",
        "markdown",
        "--track-changes=all",
        "--lua-filter",
        "strip_span.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        stripped.status.code(),
        Some(1),
        "{}",
        text(&stripped.stderr)
    );
    let stripped_report = json(&stripped.stderr);
    assert_eq!(
        find_inventory(&stripped_report, "tracked-changes", None).expect("tracked-changes")["state"],
        "lost",
        "{stripped_report}"
    );
    assert_eq!(
        find_inventory(&stripped_report, "comments", None).expect("comments")["state"],
        "lost",
        "{stripped_report}"
    );
}

#[cfg(feature = "lua")]
#[test]
fn intact_xlsx_and_markdown_pass_strict_audit_and_pdf_stub_fails() {
    let work = Work::new("xlsx-md-pdf");
    let xl_root_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let workbook = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#;
    let shared = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
  <si><t>Alpha</t></si>
  <si><t>Bravo</t></si>
</sst>"#;
    let sheet_inline = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>Alpha</t></is></c><c r="B1" t="inlineStr"><is><t>Bravo</t></is></c></row>
</sheetData></worksheet>"#;
    let sheet_shared = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
</sheetData></worksheet>"#;
    let sheet_num = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1"><c r="A1"><v>123</v></c><c r="B1"><v>456</v></c></row>
</sheetData></worksheet>"#;

    for (name, sheet) in [
        ("inline.xlsx", sheet_inline.as_slice()),
        ("shared.xlsx", sheet_shared.as_slice()),
        ("num.xlsx", sheet_num.as_slice()),
    ] {
        write_zip(
            &work,
            name,
            &[
                ("[Content_Types].xml", DOCX_CONTENT_TYPES),
                ("_rels/.rels", xl_root_rels),
                ("xl/workbook.xml", workbook),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/sharedStrings.xml", shared),
                ("xl/worksheets/sheet1.xml", sheet),
            ],
        );
        let out = work.run(&[
            name,
            "-t",
            "markdown",
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", text(&out.stderr));
        let report = json(&out.stderr);
        assert_eq!(
            find_inventory(&report, "worksheets", None).expect("worksheets")["state"],
            "kept",
            "{name}: {report}"
        );
    }

    for (name, md) in [
        ("ordered.md", "1. First\n2. Second\n"),
        ("entity.md", "Bread &amp; Butter\n"),
        (
            "reflink.md",
            "[Terms][ref]\n\n[ref]: https://example.org/terms\n",
        ),
        ("footnote.md", "Note.[^abc]\n\n[^abc]: Text.\n"),
    ] {
        work.write(name, md);
        let out = work.run(&[name, "-t", "html", "--loss-report=json", "--fail-on", "any"]);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", text(&out.stderr));
        assert_eq!(
            find_inventory(&json(&out.stderr), "body", None).expect("body")["state"],
            "kept"
        );
    }

    work.write(
        "pdf_src.md",
        "The customer may cancel this agreement immediately.\n",
    );
    let mk_pdf = work.run(&["pdf_src.md", "-o", "pdf_src.pdf"]);
    assert!(mk_pdf.status.success(), "{}", text(&mk_pdf.stderr));
    work.write("stub.lua", "function Writer(doc, opts) return 'stub' end\n");
    let xlsx_stub = work.run(&[
        "shared.xlsx",
        "-t",
        "./stub.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        xlsx_stub.status.code(),
        Some(1),
        "{}",
        text(&xlsx_stub.stderr)
    );
    assert_eq!(
        find_inventory(&json(&xlsx_stub.stderr), "worksheets", None).expect("worksheets")["state"],
        "lost"
    );
    let pdf_ok = work.run(&[
        "pdf_src.pdf",
        "-t",
        "markdown",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(pdf_ok.status.code(), Some(0), "{}", text(&pdf_ok.stderr));
    assert_eq!(
        find_inventory(&json(&pdf_ok.stderr), "body", None).expect("body")["state"],
        "kept"
    );
    let pdf_stub = work.run(&[
        "pdf_src.pdf",
        "-t",
        "./stub.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        pdf_stub.status.code(),
        Some(1),
        "{}",
        text(&pdf_stub.stderr)
    );
    let pdf_report = json(&pdf_stub.stderr);
    assert_eq!(
        find_inventory(&pdf_report, "body", None).expect("body")["state"],
        "lost",
        "{pdf_report}"
    );
}

#[test]
fn docx_unrelated_w_prefix_alongside_real_wordml_uri_converts_and_audits() {
    let work = Work::new("docx-unrelated-w");
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<q:document xmlns:w="urn:unrelated" xmlns:q="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <q:body><q:p><q:r><q:t>ValidBody</q:t></q:r></q:p></q:body>
</q:document>"#;
    write_zip(
        &work,
        "unrelated_w.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/document.xml", document),
        ],
    );
    let conv = work.run(&["unrelated_w.docx", "-t", "markdown"]);
    assert_eq!(conv.status.code(), Some(0), "{}", text(&conv.stderr));
    assert!(
        text(&conv.stdout).contains("ValidBody"),
        "{}",
        text(&conv.stdout)
    );

    let audit = work.run(&[
        "audit",
        "unrelated_w.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(audit.status.code(), Some(0), "{}", text(&audit.stderr));

    let check = work.run(&[
        "check",
        "audit",
        "unrelated_w.docx",
        "--to",
        "markdown",
        "--format",
        "json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stderr));
}
