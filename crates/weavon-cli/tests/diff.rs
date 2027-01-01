//! Integration tests for surgical Word comparison and DOCX redaction allowlist checks.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert directly on command outputs and fixtures"
)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-diff-word-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        fs::write(self.0.join(rel), bytes).unwrap();
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        fs::read(self.0.join(rel)).unwrap()
    }

    fn exists(&self, rel: &str) -> bool {
        self.0.join(rel).exists()
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join("home"))
            .stdin(Stdio::null())
            .output()
            .expect("run weavon");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn one_pixel_gif(rgb: [u8; 3]) -> Vec<u8> {
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00".to_vec();
    bytes.extend_from_slice(&rgb);
    bytes.extend_from_slice(b"\x00\x00\x00");
    bytes.extend_from_slice(b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b");
    bytes
}

struct RichDocxSpec<'a> {
    header_word: &'a str,
    footer_date: &'a str,
    footnote_text: &'a str,
    payment_text: &'a str,
    table_amount: &'a str,
    include_obsolete: bool,
    extra_para: Option<&'a str>,
    extra_table_row: bool,
    extra_header2: bool,
    link_url: &'a str,
    num_id: &'a str,
    edit_inside_comment: bool,
    edit_inside_revision: bool,
    edit_inside_field: bool,
}

impl Default for RichDocxSpec<'_> {
    fn default() -> Self {
        Self {
            header_word: "Draft",
            footer_date: "2026-12-31",
            footnote_text: "Footnote text.",
            payment_text: "Pay within 30 days.",
            table_amount: "USD 100",
            include_obsolete: true,
            extra_para: None,
            extra_table_row: false,
            extra_header2: false,
            link_url: "https://example.org/spec",
            num_id: "1",
            edit_inside_comment: false,
            edit_inside_revision: false,
            edit_inside_field: false,
        }
    }
}

fn build_rich_docx(spec: &RichDocxSpec<'_>) -> Vec<u8> {
    let comment_text = if spec.edit_inside_comment {
        "changed comment span"
    } else {
        "reviewed clause"
    };
    let rev_text = if spec.edit_inside_revision {
        "mutated"
    } else {
        "kept"
    };
    let field_result = if spec.edit_inside_field {
        "Section 9"
    } else {
        "Section 1"
    };
    let obsolete = if spec.include_obsolete {
        "<w:p><w:r><w:t>Obsolete clause.</w:t></w:r></w:p>"
    } else {
        ""
    };
    let extra = spec
        .extra_para
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .unwrap_or_default();
    let extra_row = if spec.extra_table_row {
        "<w:tr><w:tc><w:p><w:r><w:t>Bonus</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>USD 50</w:t></w:r></w:p></w:tc></w:tr>"
    } else {
        ""
    };

    let body = format!(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Intro </w:t></w:r>"#,
            r#"<w:commentRangeStart w:id="1"/><w:r><w:t>{comment_text}</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Prior </w:t></w:r>"#,
            r#"<w:del w:id="2" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>old</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="3" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>{rev_text}</w:t></w:r></w:ins></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>First numbered item.</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Read </w:t></w:r><w:hyperlink r:id="rIdLink"><w:r><w:t>the spec</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF sec1 </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{field_result}</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> for details.</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Logo"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="logo.gif"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>{payment_text}</w:t></w:r></w:p>"#,
            r#"{obsolete}{extra}"#,
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Amount</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>{table_amount}</w:t></w:r></w:p></w:tc></w:tr>{extra_row}</w:tbl>"#,
            r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHdr"/><w:footerReference w:type="default" r:id="rIdFtr"/></w:sectPr>"#
        ),
        comment_text = comment_text,
        rev_text = rev_text,
        num_id = spec.num_id,
        field_result = field_result,
        payment_text = spec.payment_text,
        obsolete = obsolete,
        extra = extra,
        table_amount = spec.table_amount,
        extra_row = extra_row,
    );

    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}"><w:body>{body}</w:body></w:document>"#
    );
    let header1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}"><w:p><w:r><w:t xml:space="preserve">Confidential {word} page </w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:hdr>"#,
        word = spec.header_word
    );
    let footer1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="{W_NS}"><w:p><w:r><w:t xml:space="preserve">Updated </w:t></w:r><w:fldSimple w:instr="DATE"><w:r><w:t>{date}</w:t></w:r></w:fldSimple></w:p></w:ftr>"#,
        date = spec.footer_date
    );
    let footnotes = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="{W_NS}"><w:footnote w:id="1"><w:p><w:r><w:t>{note}</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        note = spec.footnote_text
    );
    let comments = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="{W_NS}"><w:comment w:id="1" w:author="QA" w:date="2026-01-01T00:00:00Z"><w:p><w:r><w:t>Looks good.</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W_NS}"><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let custom_xml =
        br#"<?xml version="1.0" encoding="UTF-8"?><customMeta><tag>preserve-me</tag></customMeta>"#;
    let hdr2_rel = if spec.extra_header2 {
        r#"<Relationship Id="rIdHdr2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/>"#
    } else {
        ""
    };
    let doc_rels = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rIdHdr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>"#,
            r#"{hdr2_rel}"#,
            r#"<Relationship Id="rIdFtr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>"#,
            r#"<Relationship Id="rIdFn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>"#,
            r#"<Relationship Id="rIdCmt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>"#,
            r#"<Relationship Id="rIdSty" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
            r#"<Relationship Id="rIdNum" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
            r#"<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/logo.gif"/>"#,
            r#"<Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="{link_url}" TargetMode="External"/>"#,
            r#"</Relationships>"#
        ),
        hdr2_rel = hdr2_rel,
        link_url = spec.link_url,
    );
    let content_types = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        r#"<Default Extension="gif" ContentType="image/gif"/>"#,
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
        r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#,
        r#"<Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/>"#,
        r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#,
        r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#,
        r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
        r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#,
        r#"</Types>"#,
    );
    let root_rels = concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
        r#"</Relationships>"#,
    );

    let mut zip = ArchiveWriter::new();
    zip.write_deflated("[Content_Types].xml", content_types.as_bytes())
        .unwrap();
    zip.write_deflated("_rels/.rels", root_rels.as_bytes())
        .unwrap();
    zip.write_deflated("word/document.xml", document.as_bytes())
        .unwrap();
    zip.write_deflated("word/_rels/document.xml.rels", doc_rels.as_bytes())
        .unwrap();
    zip.write_deflated("word/header1.xml", header1.as_bytes())
        .unwrap();
    if spec.extra_header2 {
        let header2 = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}"><w:p><w:r><w:t>Extra header</w:t></w:r></w:p></w:hdr>"#
        );
        zip.write_deflated("word/header2.xml", header2.as_bytes())
            .unwrap();
    }
    zip.write_deflated("word/footer1.xml", footer1.as_bytes())
        .unwrap();
    zip.write_deflated("word/footnotes.xml", footnotes.as_bytes())
        .unwrap();
    zip.write_deflated("word/comments.xml", comments.as_bytes())
        .unwrap();
    zip.write_deflated("word/styles.xml", styles.as_bytes())
        .unwrap();
    zip.write_deflated("word/numbering.xml", numbering.as_bytes())
        .unwrap();
    zip.write_deflated("customXml/item1.xml", custom_xml)
        .unwrap();
    zip.write_stored("word/media/logo.gif", &one_pixel_gif([12, 34, 56]))
        .unwrap();
    zip.finish().unwrap()
}

fn read_part(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut arc = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    arc.read(name).unwrap().expect(name)
}

#[test]
fn docx_diff_with_itself_preserves_every_part_byte_for_byte() {
    let work = Work::new("same");
    let orig = build_rich_docx(&RichDocxSpec::default());
    work.write("old.docx", &orig);
    work.write("new.docx", &orig);
    let (code, _, stderr) = work.run(&[
        "diff",
        "old.docx",
        "new.docx",
        "--exit-code",
        "-o",
        "same.docx",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(work.read("same.docx"), orig);
}

#[test]
fn docx_diff_preserves_opc_parts_and_roundtrips_accept_and_reject() {
    let work = Work::new("surgical");
    let old_bytes = build_rich_docx(&RichDocxSpec::default());
    let new_bytes = build_rich_docx(&RichDocxSpec {
        header_word: "Final",
        payment_text: "Pay within 45 business days.",
        table_amount: "USD 250",
        include_obsolete: false,
        extra_para: Some("Late fee applies."),
        ..RichDocxSpec::default()
    });
    work.write("old.docx", &old_bytes);
    work.write("new.docx", &new_bytes);

    let (code, _, stderr) = work.run(&[
        "diff",
        "old.docx",
        "new.docx",
        "--author",
        "Reviewer",
        "--date",
        "2026-12-31T00:00:00Z",
        "-o",
        "diff.docx",
    ]);
    assert_eq!(code, 0, "{stderr}");
    let diff_bytes = work.read("diff.docx");

    for untouched in [
        "word/footer1.xml",
        "word/footnotes.xml",
        "word/comments.xml",
        "word/styles.xml",
        "word/numbering.xml",
        "word/media/logo.gif",
        "word/_rels/document.xml.rels",
        "customXml/item1.xml",
    ] {
        assert_eq!(
            read_part(&diff_bytes, untouched),
            read_part(&old_bytes, untouched),
            "untouched part {untouched} must survive byte-for-byte"
        );
    }

    let hdr = String::from_utf8(read_part(&diff_bytes, "word/header1.xml")).unwrap();
    assert!(hdr.contains(r#"<w:fldSimple w:instr="PAGE">"#), "{hdr}");
    assert!(hdr.contains("Draft</w:delText>"), "{hdr}");
    assert!(hdr.contains(">Final<"), "{hdr}");

    let doc_xml = String::from_utf8(read_part(&diff_bytes, "word/document.xml")).unwrap();
    assert!(
        doc_xml.contains(r#"<w:hyperlink r:id="rIdLink">"#),
        "{doc_xml}"
    );
    assert!(doc_xml.contains(r#"REF sec1"#), "{doc_xml}");
    assert!(doc_xml.contains(r#"<w:numId w:val="1"/>"#), "{doc_xml}");
    assert!(doc_xml.contains(r#"r:embed="rIdImg""#), "{doc_xml}");
    assert!(
        doc_xml.contains(r#"<w:commentRangeStart w:id="1"/>"#),
        "{doc_xml}"
    );
    assert!(doc_xml.contains(r#"w:author="Alice""#), "{doc_xml}");
    assert!(doc_xml.contains(r#"w:author="Reviewer""#), "{doc_xml}");

    let (_, old_plain, err) = work.run(&["old.docx", "--track-changes=reject", "-t", "plain"]);
    assert!(err.is_empty(), "{err}");
    let (_, new_plain, err) = work.run(&["new.docx", "--track-changes=accept", "-t", "plain"]);
    assert!(err.is_empty(), "{err}");
    let (c_acc, diff_accepted, err) =
        work.run(&["diff.docx", "--track-changes=accept", "-t", "plain"]);
    assert_eq!(c_acc, 0, "{err}");
    let (c_rej, diff_rejected, err) =
        work.run(&["diff.docx", "--track-changes=reject", "-t", "plain"]);
    assert_eq!(c_rej, 0, "{err}");

    assert_eq!(diff_accepted, new_plain, "accept-all must match new.docx");
    assert_eq!(diff_rejected, old_plain, "reject-all must match old.docx");
}

#[test]
fn docx_diff_fails_closed_on_unsupported_structural_mutations() {
    let old_bytes = build_rich_docx(&RichDocxSpec::default());
    let cases = [
        (
            "table-row",
            RichDocxSpec {
                extra_table_row: true,
                ..RichDocxSpec::default()
            },
        ),
        (
            "added-header",
            RichDocxSpec {
                extra_header2: true,
                ..RichDocxSpec::default()
            },
        ),
        (
            "inside-comment",
            RichDocxSpec {
                edit_inside_comment: true,
                ..RichDocxSpec::default()
            },
        ),
        (
            "inside-revision",
            RichDocxSpec {
                edit_inside_revision: true,
                ..RichDocxSpec::default()
            },
        ),
        (
            "numbering-changed",
            RichDocxSpec {
                num_id: "2",
                ..RichDocxSpec::default()
            },
        ),
        (
            "inside-field",
            RichDocxSpec {
                edit_inside_field: true,
                ..RichDocxSpec::default()
            },
        ),
    ];
    for (name, spec) in cases {
        let work = Work::new(name);
        work.write("old.docx", &old_bytes);
        work.write("new.docx", &build_rich_docx(&spec));
        let (code, _, stderr) = work.run(&["diff", "old.docx", "new.docx", "-o", "diff.docx"]);
        assert_ne!(code, 0, "{name}: expected fail-closed error, got exit 0");
        assert!(
            !stderr.trim().is_empty(),
            "{name}: expected diagnostic on stderr"
        );
        assert!(
            !work.exists("diff.docx"),
            "{name}: must not write partial output"
        );
    }
}

fn build_md_docx(work: &Work, md: &str, name: &str) {
    let md_name = format!("{name}.md");
    work.write(&md_name, md.as_bytes());
    let (code, _, stderr) = work.run(&[&md_name, "-f", "markdown", "-o", name]);
    assert_eq!(code, 0, "{name}: {stderr}");
}

fn read_md(work: &Work, docx: &str, mode: &str) -> String {
    let (code, stdout, stderr) =
        work.run(&[docx, &format!("--track-changes={mode}"), "-t", "markdown"]);
    assert_eq!(code, 0, "{docx} {mode}: {stderr}");
    stdout.trim().to_owned()
}

fn replace_doc_xml(bytes: &[u8], transform: impl Fn(&str) -> String) -> Vec<u8> {
    let mut arc = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = arc.entry_names().into_iter().map(str::to_owned).collect();
    let mut zip = ArchiveWriter::new();
    for name in names {
        let data = arc.read(&name).unwrap().unwrap();
        if name == "word/document.xml" {
            let updated = transform(&String::from_utf8(data).unwrap());
            zip.write_deflated(&name, updated.as_bytes()).unwrap();
        } else {
            zip.write_deflated(&name, &data).unwrap();
        }
    }
    zip.finish().unwrap()
}

fn attr_values(xml: &str, elem: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let needle = format!("<{elem}");
    let mut rest = xml;
    while let Some(pos) = rest.find(&needle) {
        let after = &rest[pos + needle.len()..];
        let Some(end) = after.find('>') else { break };
        let tag = &after[..end];
        let attr_pat = format!(r#"{attr}=""#);
        if let Some(ap) = tag.find(&attr_pat) {
            let val_rest = &tag[ap + attr_pat.len()..];
            if let Some(q) = val_rest.find('"') {
                out.push(val_rest[..q].to_owned());
            }
        }
        rest = &after[end + 1..];
    }
    out
}

#[test]
fn docx_diff_reconciles_inserted_and_restarted_lists() {
    let work = Work::new("lists");
    for (label, old_md, new_md) in [
        (
            "insert-ordered",
            "Heading\n",
            "Heading\n\n4. Intro\n5. Exit\n",
        ),
        ("insert-bullet", "Heading\n", "Heading\n\n- Intro\n- Exit\n"),
        (
            "restart-ordered",
            "1. First\n2. Second\n",
            "4. First\n5. Second\n",
        ),
        (
            "restart-and-insert",
            "1. First\n2. Second\n",
            "4. First\n5. Second\n6. Third\n",
        ),
    ] {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        build_md_docx(&work, old_md, &a);
        build_md_docx(&work, new_md, &b);
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");
        let bytes = work.read(&out);
        assert_ne!(
            bytes,
            work.read(&a),
            "{label}: output must not equal old bytes"
        );

        let doc_xml = String::from_utf8(read_part(&bytes, "word/document.xml")).unwrap();
        let num_xml = String::from_utf8(read_part(&bytes, "word/numbering.xml")).unwrap();
        let used = attr_values(&doc_xml, "w:numId", "w:val");
        let defined = attr_values(&num_xml, "w:num", "w:numId");
        for id in &used {
            assert!(
                id == "0" || defined.contains(id),
                "{label}: unresolved w:numId={id}; defined={defined:?}"
            );
        }

        if label == "restart-and-insert" {
            let mut active_xml = doc_xml.clone();
            while let Some(s) = active_xml.find("<w:pPrChange") {
                let Some(rel_e) = active_xml[s..].find("</w:pPrChange>") else {
                    break;
                };
                active_xml.replace_range(s..s + rel_e + "</w:pPrChange>".len(), "");
            }
            let active_nums = attr_values(&active_xml, "w:numId", "w:val");
            assert_eq!(active_nums.len(), 3, "{active_nums:?}");
            assert!(
                active_nums.iter().all(|id| id == &active_nums[0]),
                "restarted and inserted items must share one w:numId: {active_nums:?}"
            );
        }

        let want_new = read_md(&work, &b, "accept");
        let want_old = read_md(&work, &a, "reject");
        assert_eq!(read_md(&work, &out, "accept"), want_new, "{label}: accept");
        assert_eq!(read_md(&work, &out, "reject"), want_old, "{label}: reject");
    }
}

fn strip_tag_blocks(xml: &str, open_prefix: &str, close_tag: &str) -> String {
    let mut stripped = xml.to_owned();
    while let Some(s) = stripped.find(open_prefix) {
        let Some(rel_e) = stripped[s..].find(close_tag) else {
            break;
        };
        stripped.replace_range(s..s + rel_e + close_tag.len(), "");
    }
    stripped
}

#[test]
fn docx_diff_keeps_retained_list_counters_and_separates_distinct_lists() {
    let work = Work::new("lists-retained-counters");
    let cases = [
        (
            "split-restart-append",
            "1. First\n2. Second\n3. Red\n4. Blue\n",
            "4. First\n5. Second\n6. Third\n\nBreak\n\n1. Red\n2. Blue\n3. Black\n",
            Some((3usize, 3usize)),
        ),
        (
            "prepend-and-append",
            "1. Red\n2. Blue\n",
            "1. Alpha\n2. Beta\n\nBreak\n\n1. Red\n2. Blue\n3. Black\n",
            Some((2usize, 3usize)),
        ),
        (
            "split-identical-defs",
            "1. First\n2. Second\n3. Red\n4. Blue\n",
            "1. First\n2. Second\n\nBreak\n\n1. Red\n2. Blue\n3. Black\n",
            Some((2usize, 3usize)),
        ),
        (
            "merge-identical-defs",
            "1. First\n2. Second\n\nBreak\n\n1. Red\n2. Blue\n",
            "1. First\n2. Second\n3. Red\n4. Blue\n",
            None,
        ),
    ];

    for (label, old_md, new_md, expected_split) in cases {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        build_md_docx(&work, old_md, &a);
        build_md_docx(&work, new_md, &b);
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let bytes = work.read(&out);
        let doc_xml = String::from_utf8(read_part(&bytes, "word/document.xml")).unwrap();
        let num_xml = String::from_utf8(read_part(&bytes, "word/numbering.xml")).unwrap();
        let used = attr_values(&doc_xml, "w:numId", "w:val");
        let defined = attr_values(&num_xml, "w:num", "w:numId");
        for id in &used {
            assert!(
                id == "0" || defined.contains(id),
                "{label}: unresolved w:numId={id}; defined={defined:?}"
            );
        }

        let active_xml = strip_tag_blocks(&doc_xml, "<w:pPrChange", "</w:pPrChange>");
        let active_nums = attr_values(&active_xml, "w:numId", "w:val");
        if let Some((first_len, second_len)) = expected_split {
            assert_eq!(
                active_nums.len(),
                first_len + second_len,
                "{label}: {active_nums:?}"
            );
            let first_id = &active_nums[0];
            let second_id = &active_nums[first_len];
            assert_ne!(
                first_id, second_id,
                "{label}: distinct lists must not share one w:numId: {active_nums:?}"
            );
            assert!(
                active_nums[..first_len].iter().all(|id| id == first_id),
                "{label}: first list split across w:numIds: {active_nums:?}"
            );
            assert!(
                active_nums[first_len..].iter().all(|id| id == second_id),
                "{label}: second list split across w:numIds: {active_nums:?}"
            );
        } else {
            assert_eq!(active_nums.len(), 4, "{label}: {active_nums:?}");
            assert!(
                active_nums.iter().all(|id| id == &active_nums[0]),
                "{label}: merged list must share one w:numId: {active_nums:?}"
            );
        }

        assert_eq!(
            read_md(&work, &out, "accept"),
            read_md(&work, &b, "accept"),
            "{label}: accept"
        );
        assert_eq!(
            read_md(&work, &out, "reject"),
            read_md(&work, &a, "reject"),
            "{label}: reject"
        );
    }
}

#[test]
fn docx_diff_places_simple_field_data_inside_begin_fld_char() {
    let work = Work::new("field-data");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_inline = |field: &str| {
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };
    let make_para = |field: &str| {
        replace_doc_xml(&literal, |xml| {
            xml.replacen("<w:sectPr>", &format!("<w:p>{field}</w:p><w:sectPr>"), 1)
        })
    };

    let field_a = r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData>YQ==</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#;
    let field_b = r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData>Yg==</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#;
    let field_empty =
        r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData>YQ==</w:fldData></w:fldSimple>"#;

    work.write("data.docx", &make_inline(field_a));
    work.write("data-b.docx", &make_inline(field_b));
    work.write("data-empty.docx", &make_inline(field_empty));
    work.write("datapara.docx", &make_para(field_a));

    let want_literal = read_md(&work, "literal.docx", "accept");
    let want_data = read_md(&work, "data.docx", "accept");
    let want_data_b = read_md(&work, "data-b.docx", "accept");
    let want_datapara = read_md(&work, "datapara.docx", "accept");

    for (label, old_f, new_f, want_accept, want_reject, expected_data) in [
        (
            "add",
            "literal.docx",
            "data.docx",
            &want_data,
            &want_literal,
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData>YQ==</w:fldData></w:fldChar>",
        ),
        (
            "remove",
            "data.docx",
            "literal.docx",
            &want_literal,
            &want_data,
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData>YQ==</w:fldData></w:fldChar>",
        ),
        (
            "data-change",
            "data.docx",
            "data-b.docx",
            &want_data_b,
            &want_data,
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData>Yg==</w:fldData></w:fldChar>",
        ),
        (
            "insert-para",
            "literal.docx",
            "datapara.docx",
            &want_datapara,
            &want_literal,
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData>YQ==</w:fldData></w:fldChar>",
        ),
        (
            "delete-para",
            "datapara.docx",
            "literal.docx",
            &want_literal,
            &want_datapara,
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData>YQ==</w:fldData></w:fldChar>",
        ),
    ] {
        let out = format!("data-{label}-out.docx");
        let (code, _, stderr) = work.run(&["diff", old_f, new_f, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let doc_xml = String::from_utf8(read_part(&work.read(&out), "word/document.xml")).unwrap();
        assert!(
            doc_xml.contains(expected_data),
            "{label}: expected fldData inside opening w:fldChar: {doc_xml}"
        );
        assert!(
            !doc_xml.contains("<w:fldSimple"),
            "{label}: tracked simple field must expand to complex field runs: {doc_xml}"
        );
        assert!(
            !doc_xml.contains("</w:r><w:fldData"),
            "{label}: w:fldData must not appear directly under w:ins or w:del: {doc_xml}"
        );
        assert_eq!(
            &read_md(&work, &out, "accept"),
            want_accept,
            "{label}: accept"
        );
        assert_eq!(
            &read_md(&work, &out, "reject"),
            want_reject,
            "{label}: reject"
        );
    }

    let (code, _, stderr) = work.run(&[
        "diff",
        "literal.docx",
        "data-empty.docx",
        "-t",
        "docx",
        "-o",
        "data-empty-out.docx",
    ]);
    assert_eq!(code, 0, "empty-with-data: {stderr}");
    let empty_doc = String::from_utf8(read_part(
        &work.read("data-empty-out.docx"),
        "word/document.xml",
    ))
    .unwrap();
    assert!(
        empty_doc
            .contains("<w:fldChar w:fldCharType=\"begin\"><w:fldData>YQ==</w:fldData></w:fldChar>"),
        "empty-with-data: {empty_doc}"
    );
    assert!(
        !empty_doc.contains(r#"fldCharType="separate""#),
        "empty-with-data must not emit empty separator: {empty_doc}"
    );
}

fn replace_parts(bytes: &[u8], updates: &[(&str, &[u8])]) -> Vec<u8> {
    let mut arc = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = arc.entry_names().into_iter().map(str::to_owned).collect();
    let mut zip = ArchiveWriter::new();
    for name in &names {
        let replacement = updates
            .iter()
            .find(|(part, _)| *part == name.as_str())
            .map(|(_, data)| *data);
        if let Some(data) = replacement {
            zip.write_deflated(name, data).unwrap();
        } else {
            let data = arc.read(name).unwrap().unwrap();
            zip.write_deflated(name, &data).unwrap();
        }
    }
    for (part, data) in updates {
        if !names.iter().any(|name| name == part) {
            zip.write_deflated(part, data).unwrap();
        }
    }
    zip.finish().unwrap()
}

#[test]
fn docx_diff_counts_unchanged_parts_when_resolving_cross_part_list_splits() {
    let work = Work::new("cross-part-unchanged-lists");
    let md =
        "1. One\n2. Two\n3. Three\n\nSee note.[^1]\n\n[^1]: Items\n\n    1. Red\n    2. Blue\n";
    build_md_docx(&work, md, "notes-b.docx");
    let notes_b = work.read("notes-b.docx");
    let footnotes_b = String::from_utf8(read_part(&notes_b, "word/footnotes.xml")).unwrap();
    assert!(
        footnotes_b.contains(r#"w:val="1002""#),
        "fixture footnote must use numId 1002: {footnotes_b}"
    );
    let footnotes_a = footnotes_b.replace(r#"w:val="1002""#, r#"w:val="1001""#);
    let notes_a = replace_parts(&notes_b, &[("word/footnotes.xml", footnotes_a.as_bytes())]);
    let mut doc_with_newline = read_part(&notes_b, "word/document.xml");
    doc_with_newline.push(b'\n');
    let notes_space = replace_parts(&notes_b, &[("word/document.xml", &doc_with_newline)]);

    work.write("notes-a.docx", &notes_a);
    work.write("notes-space.docx", &notes_space);

    for (label, target) in [("bare", "notes-b.docx"), ("newline", "notes-space.docx")] {
        let out = format!("notes-{label}-out.docx");
        let (code, _, stderr) = work.run(&[
            "diff",
            "notes-a.docx",
            target,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &out,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");
        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/document.xml"),
            read_part(&notes_a, "word/document.xml"),
            "{label}: unchanged body must stay byte-for-byte identical"
        );
        let out_footnotes = String::from_utf8(read_part(&out_bytes, "word/footnotes.xml")).unwrap();
        assert_eq!(
            out_footnotes.matches("<w:pPrChange ").count(),
            2,
            "{label}: expected two w:pPrChange elements in footnotes: {out_footnotes}"
        );
        let active_xml = strip_tag_blocks(&out_footnotes, "<w:pPrChange", "</w:pPrChange>");
        assert_eq!(
            attr_values(&active_xml, "w:numId", "w:val"),
            vec!["1002", "1002"],
            "{label}: active footnote list must stay on 1002: {out_footnotes}"
        );
        assert_eq!(
            attr_values(&out_footnotes, "w:numId", "w:val"),
            vec!["1002", "1001", "1002", "1001"],
            "{label}: footnotes must record prior 1001 beside active 1002: {out_footnotes}"
        );
    }
    assert_eq!(
        read_part(&work.read("notes-bare-out.docx"), "word/footnotes.xml"),
        read_part(&work.read("notes-newline-out.docx"), "word/footnotes.xml"),
        "footnote diff must not depend on trailing XML whitespace in an unchanged body"
    );

    let header_rows = |num_id: &str| {
        format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<w:hdr xmlns:w="{W_NS}">"#,
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>H1</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>H2</w:t></w:r></w:p>"#,
                r#"</w:hdr>"#
            ),
            W_NS = W_NS,
            num_id = num_id,
        )
    };
    let doc_xml = String::from_utf8(read_part(&notes_a, "word/document.xml")).unwrap();
    let doc_with_hdr = doc_xml.replacen(
        "<w:sectPr>",
        r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHdr88"/>"#,
        1,
    );
    let ct_xml = String::from_utf8(read_part(&notes_a, "[Content_Types].xml")).unwrap();
    let ct_with_hdr = ct_xml.replacen(
        "</Types>",
        r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#,
        1,
    );
    let rels_xml = String::from_utf8(read_part(&notes_a, "word/_rels/document.xml.rels")).unwrap();
    let rels_with_hdr = rels_xml.replacen(
        "</Relationships>",
        r#"<Relationship Id="rIdHdr88" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
        1,
    );
    let hdr_a_xml = header_rows("1001");
    let hdr_b_xml = header_rows("1002");
    let header_a = replace_parts(
        &notes_a,
        &[
            ("word/document.xml", doc_with_hdr.as_bytes()),
            ("word/header1.xml", hdr_a_xml.as_bytes()),
            ("[Content_Types].xml", ct_with_hdr.as_bytes()),
            ("word/_rels/document.xml.rels", rels_with_hdr.as_bytes()),
        ],
    );
    let header_b = replace_parts(&header_a, &[("word/header1.xml", hdr_b_xml.as_bytes())]);
    let mut hdr_doc_space = doc_with_hdr.into_bytes();
    hdr_doc_space.push(b'\n');
    let header_space = replace_parts(&header_b, &[("word/document.xml", &hdr_doc_space)]);

    work.write("header-a.docx", &header_a);
    work.write("header-b.docx", &header_b);
    work.write("header-space.docx", &header_space);

    for (label, target) in [("bare", "header-b.docx"), ("newline", "header-space.docx")] {
        let out = format!("header-{label}-out.docx");
        let (code, _, stderr) = work.run(&[
            "diff",
            "header-a.docx",
            target,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &out,
        ]);
        assert_eq!(code, 0, "header {label}: {stderr}");
        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/document.xml"),
            read_part(&header_a, "word/document.xml"),
            "header {label}: unchanged body must stay byte-for-byte identical"
        );
        assert_eq!(
            read_part(&out_bytes, "word/footnotes.xml"),
            read_part(&header_a, "word/footnotes.xml"),
            "header {label}: unchanged footnotes must stay byte-for-byte identical"
        );
        let out_hdr = String::from_utf8(read_part(&out_bytes, "word/header1.xml")).unwrap();
        assert_eq!(
            out_hdr.matches("<w:pPrChange ").count(),
            2,
            "header {label}: expected two w:pPrChange elements in header1: {out_hdr}"
        );
        let active_xml = strip_tag_blocks(&out_hdr, "<w:pPrChange", "</w:pPrChange>");
        assert_eq!(
            attr_values(&active_xml, "w:numId", "w:val"),
            vec!["1002", "1002"],
            "header {label}: active header list must stay on 1002: {out_hdr}"
        );
        assert_eq!(
            attr_values(&out_hdr, "w:numId", "w:val"),
            vec!["1002", "1001", "1002", "1001"],
            "header {label}: header must record prior 1001 beside active 1002: {out_hdr}"
        );
    }
    assert_eq!(
        read_part(&work.read("header-bare-out.docx"), "word/header1.xml"),
        read_part(&work.read("header-newline-out.docx"), "word/header1.xml"),
        "header diff must not depend on trailing XML whitespace in an unchanged body"
    );
}

#[test]
fn docx_diff_tracks_cdata_only_field_data_changes() {
    let work = Work::new("field-data-cdata");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_inline = |payload: &str| {
        let field = format!(
            r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData><![CDATA[{payload}]]></w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#
        );
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };

    work.write("cdata-a.docx", &make_inline("YQ=="));
    work.write("cdata-b.docx", &make_inline("Yg=="));

    let (code, _, stderr) = work.run(&[
        "diff",
        "cdata-a.docx",
        "cdata-b.docx",
        "-t",
        "docx",
        "-o",
        "cdata-out.docx",
    ]);
    assert_eq!(code, 0, "{stderr}");

    let out_bytes = work.read("cdata-out.docx");
    let doc_xml = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
    assert!(
        !doc_xml.contains("<w:fldSimple"),
        "CDATA-only fldData change must expand into tracked complex field runs: {doc_xml}"
    );
    assert!(
        doc_xml.contains("<w:del "),
        "expected tracked deletion for old CDATA fldData: {doc_xml}"
    );
    assert!(
        doc_xml.contains("<w:ins "),
        "expected tracked insertion for new CDATA fldData: {doc_xml}"
    );
    assert!(
        doc_xml.contains(
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData><![CDATA[YQ==]]></w:fldData></w:fldChar>"
        ),
        "expected deleted CDATA payload inside opening w:fldChar: {doc_xml}"
    );
    assert!(
        doc_xml.contains(
            "<w:fldChar w:fldCharType=\"begin\"><w:fldData><![CDATA[Yg==]]></w:fldData></w:fldChar>"
        ),
        "expected inserted CDATA payload inside opening w:fldChar: {doc_xml}"
    );
    assert_eq!(
        read_md(&work, "cdata-out.docx", "accept"),
        read_md(&work, "cdata-b.docx", "accept"),
        "accept"
    );
    assert_eq!(
        read_md(&work, "cdata-out.docx", "reject"),
        read_md(&work, "cdata-a.docx", "reject"),
        "reject"
    );
}

#[test]
fn docx_diff_tracks_math_links_formatting_comments_and_fields() {
    let work = Work::new("rich-inline");
    for (label, old_md, new_md) in [
        ("math", "Pay $x+1$ now\n", "Pay $x+2$ now\n"),
        (
            "link-move",
            "[x](https://example.org) tail\n",
            "x [tail](https://example.org)\n",
        ),
        ("bold", "Keep the draft.\n", "Keep the **draft**.\n"),
        ("word-and-bold", "Text one\n", "Text **two**\n"),
    ] {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        build_md_docx(&work, old_md, &a);
        build_md_docx(&work, new_md, &b);
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_eq!(
            read_md(&work, &out, "accept"),
            read_md(&work, &b, "accept"),
            "{label}: accept"
        );
        assert_eq!(
            read_md(&work, &out, "reject"),
            read_md(&work, &a, "reject"),
            "{label}: reject"
        );
    }

    let old_rich = build_rich_docx(&RichDocxSpec::default());
    let new_rich = build_rich_docx(&RichDocxSpec {
        link_url: "https://example.org/changed",
        ..RichDocxSpec::default()
    });
    work.write("link-target-a.docx", &old_rich);
    work.write("link-target-b.docx", &new_rich);
    let (code, _, stderr) = work.run(&[
        "diff",
        "link-target-a.docx",
        "link-target-b.docx",
        "-o",
        "link-target-out.docx",
    ]);
    assert_eq!(code, 0, "hyperlink-target: {stderr}");
    let link_out = work.read("link-target-out.docx");
    let link_rels =
        String::from_utf8(read_part(&link_out, "word/_rels/document.xml.rels")).unwrap();
    assert!(
        link_rels.contains("https://example.org/changed"),
        "{link_rels}"
    );
    assert!(
        read_md(&work, "link-target-out.docx", "accept").contains("https://example.org/changed")
    );
    assert!(read_md(&work, "link-target-out.docx", "reject").contains("https://example.org/spec"));

    build_md_docx(&work, "Keep the draft.\n", "base.docx");
    for (term, out_name) in [("draft", "cmt-old.docx"), ("Keep", "cmt-new.docx")] {
        let (code, _, stderr) = work.run(&[
            "edit",
            "comment",
            "base.docx",
            "--find",
            term,
            "--text",
            "Review",
            "--author",
            "QA",
            "--date",
            "2026-01-01T00:00:00Z",
            "-o",
            out_name,
        ]);
        assert_eq!(code, 0, "comment {term}: {stderr}");
    }
    let (code, _, stderr) =
        work.run(&["diff", "cmt-old.docx", "cmt-new.docx", "-o", "cmt-out.docx"]);
    assert_eq!(code, 0, "comment move: {stderr}");
    let cmt_bytes = work.read("cmt-out.docx");
    let cmt_doc = String::from_utf8(read_part(&cmt_bytes, "word/document.xml")).unwrap();
    let cmt_part = String::from_utf8(read_part(&cmt_bytes, "word/comments.xml")).unwrap();
    let ref_ids = attr_values(&cmt_doc, "w:commentReference", "w:id");
    let def_ids = attr_values(&cmt_part, "w:comment", "w:id");
    assert!(!ref_ids.is_empty());
    for id in &ref_ids {
        assert!(
            def_ids.contains(id),
            "missing comment id {id} in {cmt_part}"
        );
    }
    assert!(
        !cmt_doc.contains("<w:delText"),
        "moving a comment must not delete unchanged text: {cmt_doc}"
    );
    assert!(
        cmt_doc.contains(
            r#"<w:commentRangeStart w:id="2"/></w:ins><w:r><w:t>Keep</w:t></w:r><w:ins "#
        ) && cmt_doc.contains(r#"<w:commentRangeEnd w:id="2"/>"#),
        "{cmt_doc}"
    );
    assert_eq!(read_md(&work, "cmt-out.docx", "accept"), "Keep the draft.");
    assert_eq!(read_md(&work, "cmt-out.docx", "reject"), "Keep the draft.");

    let base_bytes = work.read("base.docx");
    let field_bytes = replace_doc_xml(&base_bytes, |xml| {
        xml.replacen(
            "<w:r>",
            r#"<w:fldSimple w:instr="DOCPROPERTY Title"><w:r>"#,
            1,
        )
        .replacen("</w:r>", "</w:r></w:fldSimple>", 1)
    });
    work.write("field-new.docx", &field_bytes);
    let (code, _, stderr) = work.run(&[
        "diff",
        "base.docx",
        "field-new.docx",
        "-o",
        "field-out.docx",
    ]);
    assert_eq!(code, 0, "field add: {stderr}");
    let field_doc =
        String::from_utf8(read_part(&work.read("field-out.docx"), "word/document.xml")).unwrap();
    assert!(!field_doc.contains("<w:fldSimple"), "{field_doc}");
    assert!(
        field_doc.contains(r#"<w:instrText xml:space="preserve">DOCPROPERTY Title</w:instrText>"#),
        "{field_doc}"
    );
    assert_eq!(
        read_md(&work, "field-out.docx", "accept"),
        "Keep the draft."
    );
    assert_eq!(
        read_md(&work, "field-out.docx", "reject"),
        "Keep the draft."
    );
}

#[test]
fn docx_diff_tracks_field_add_remove_and_instruction_change() {
    let work = Work::new("field-revisions");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let make_seq = |name: &str| {
        replace_doc_xml(&literal, |xml| {
            xml.replacen(
                "<w:r>",
                &format!(r#"<w:fldSimple w:instr="SEQ {name}"><w:r>"#),
                1,
            )
            .replacen("</w:r>", "</w:r></w:fldSimple>", 1)
        })
    };
    work.write("seq-figure.docx", &make_seq("Figure"));
    work.write("seq-table.docx", &make_seq("Table"));

    let want_literal = read_md(&work, "literal.docx", "accept");
    let want_figure = read_md(&work, "seq-figure.docx", "accept");
    let want_table = read_md(&work, "seq-table.docx", "accept");
    assert_eq!(want_literal, "1");
    assert!(want_figure.contains("SEQ Figure"), "{want_figure}");
    assert!(want_table.contains("SEQ Table"), "{want_table}");

    for (label, old_f, new_f, want_accept, want_reject) in [
        (
            "add",
            "literal.docx",
            "seq-figure.docx",
            &want_figure,
            &want_literal,
        ),
        (
            "remove",
            "seq-figure.docx",
            "literal.docx",
            &want_literal,
            &want_figure,
        ),
        (
            "change",
            "seq-figure.docx",
            "seq-table.docx",
            &want_table,
            &want_figure,
        ),
    ] {
        let out = format!("{label}-out.docx");
        let (code, _, stderr) = work.run(&["diff", old_f, new_f, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_eq!(
            &read_md(&work, &out, "accept"),
            want_accept,
            "{label}: accept"
        );
        assert_eq!(
            &read_md(&work, &out, "reject"),
            want_reject,
            "{label}: reject"
        );
    }

    build_md_docx(&work, "Intro\n", "intro.docx");
    let intro = work.read("intro.docx");
    let with_field_para = replace_doc_xml(&intro, |xml| {
        xml.replacen(
            "<w:sectPr>",
            r#"<w:p><w:fldSimple w:instr="SEQ Figure"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p><w:sectPr>"#,
            1,
        )
    });
    work.write("intro-with-field.docx", &with_field_para);
    let want_intro = read_md(&work, "intro.docx", "accept");
    let want_intro_field = read_md(&work, "intro-with-field.docx", "accept");
    for (label, old_f, new_f, want_accept, want_reject) in [
        (
            "insert-para",
            "intro.docx",
            "intro-with-field.docx",
            &want_intro_field,
            &want_intro,
        ),
        (
            "delete-para",
            "intro-with-field.docx",
            "intro.docx",
            &want_intro,
            &want_intro_field,
        ),
    ] {
        let out = format!("{label}-out.docx");
        let (code, _, stderr) = work.run(&["diff", old_f, new_f, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_eq!(
            &read_md(&work, &out, "accept"),
            want_accept,
            "{label}: accept"
        );
        assert_eq!(
            &read_md(&work, &out, "reject"),
            want_reject,
            "{label}: reject"
        );
    }

    let external_ins = replace_doc_xml(&literal, |xml| {
        xml.replacen(
            "<w:r>",
            r#"<w:fldSimple w:instr="SEQ Figure"><w:ins w:id="1" w:author="QA" w:date="2026-01-01T00:00:00Z"><w:r>"#,
            1,
        )
        .replacen("</w:r>", "</w:r></w:ins></w:fldSimple>", 1)
    });
    work.write("ext-fld-ins.docx", &external_ins);
    assert_eq!(read_md(&work, "ext-fld-ins.docx", "accept"), want_figure);
    assert_eq!(read_md(&work, "ext-fld-ins.docx", "reject"), "");

    let external_del = replace_doc_xml(&literal, |xml| {
        xml.replacen(
            "<w:r>",
            r#"<w:fldSimple w:instr="SEQ Figure"><w:del w:id="1" w:author="QA" w:date="2026-01-01T00:00:00Z"><w:r>"#,
            1,
        )
        .replacen("<w:t", "<w:delText", 1)
        .replacen("</w:t>", "</w:delText>", 1)
        .replacen("</w:r>", "</w:r></w:del></w:fldSimple>", 1)
    });
    assert_ne!(external_del, literal);
    work.write("ext-fld-del.docx", &external_del);
    assert_eq!(read_md(&work, "ext-fld-del.docx", "accept"), "");
    assert_eq!(read_md(&work, "ext-fld-del.docx", "reject"), want_figure);
}

#[test]
fn docx_diff_carries_inherited_document_namespaces_on_inserted_paragraphs() {
    let work = Work::new("w14-ns");
    build_md_docx(&work, "Keep the draft.\n", "old.docx");
    let base = work.read("old.docx");
    let ns = r#"xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;
    let para = r#"<w:p w14:paraId="1A2B3C4D"><w:r><w:t>Extra</w:t></w:r></w:p>"#;

    for (label, on_root) in [("document", true), ("paragraph", false)] {
        let updated = replace_doc_xml(&base, |xml| {
            let xml = if on_root {
                xml.replacen("<w:document ", &format!("<w:document {ns} "), 1)
            } else {
                xml.to_owned()
            };
            let p = if on_root {
                para.to_owned()
            } else {
                para.replacen("<w:p ", &format!("<w:p {ns} "), 1)
            };
            xml.replacen("<w:sectPr>", &format!("{p}<w:sectPr>"), 1)
        });
        let new_name = format!("{label}.docx");
        let out_name = format!("{label}-out.docx");
        work.write(&new_name, &updated);
        let (code, _, stderr) = work.run(&["diff", "old.docx", &new_name, "-o", &out_name]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_eq!(
            read_md(&work, &out_name, "accept"),
            "Keep the draft.\n\nExtra",
            "{label}: accept"
        );
        assert_eq!(
            read_md(&work, &out_name, "reject"),
            "Keep the draft.",
            "{label}: reject"
        );
    }
}

#[test]
fn docx_diff_preserves_unchanged_part_num_id_when_changed_part_has_more_items() {
    let work = Work::new("cross-part-unequal-lists");
    let md =
        "1. One\n2. Two\n3. Three\n\nSee note.[^1]\n\n[^1]: Items\n\n    1. Red\n    2. Blue\n";
    build_md_docx(&work, md, "base.docx");
    let base = work.read("base.docx");
    let ft_1002 = String::from_utf8(read_part(&base, "word/footnotes.xml")).unwrap();
    let ft_1001 = ft_1002.replace(r#"w:val="1002""#, r#"w:val="1001""#);
    let notes_a = replace_parts(&base, &[("word/footnotes.xml", ft_1001.as_bytes())]);

    let doc_1001 = String::from_utf8(read_part(&notes_a, "word/document.xml")).unwrap();
    let doc_1002 = doc_1001.replace(r#"w:val="1001""#, r#"w:val="1002""#);
    let body_foot_b = replace_parts(&notes_a, &[("word/document.xml", doc_1002.as_bytes())]);
    let mut ft_1001_nl = ft_1001.as_bytes().to_vec();
    ft_1001_nl.push(b'\n');
    let body_foot_space = replace_parts(&body_foot_b, &[("word/footnotes.xml", &ft_1001_nl)]);

    work.write("body-foot-a.docx", &notes_a);
    work.write("body-foot-b.docx", &body_foot_b);
    work.write("body-foot-space.docx", &body_foot_space);

    for (label, target) in [
        ("bare", "body-foot-b.docx"),
        ("space", "body-foot-space.docx"),
    ] {
        let out = format!("body-foot-{label}-out.docx");
        let (code, _, stderr) = work.run(&[
            "diff",
            "body-foot-a.docx",
            target,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &out,
        ]);
        assert_eq!(code, 0, "body-foot {label}: {stderr}");
        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/footnotes.xml"),
            read_part(&notes_a, "word/footnotes.xml"),
            "body-foot {label}: unchanged footnotes must stay byte-identical"
        );
        assert_eq!(
            read_part(&out_bytes, "word/numbering.xml"),
            read_part(&notes_a, "word/numbering.xml"),
            "body-foot {label}: numbering part must stay byte-identical"
        );
        let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
        assert_eq!(
            out_doc.matches("<w:pPrChange ").count(),
            3,
            "body-foot {label}: expected three body pPrChange entries: {out_doc}"
        );
        let active_doc = strip_tag_blocks(&out_doc, "<w:pPrChange", "</w:pPrChange>");
        assert_eq!(
            attr_values(&active_doc, "w:numId", "w:val"),
            vec!["1002", "1002", "1002"],
            "body-foot {label}: active body list must use 1002: {out_doc}"
        );
        assert_eq!(
            attr_values(&out_doc, "w:numId", "w:val"),
            vec!["1002", "1001", "1002", "1001", "1002", "1001"],
            "body-foot {label}: body must record prior 1001 beside active 1002: {out_doc}"
        );
    }

    let first_item = ft_1001.find("<w:p><w:pPr><w:pStyle").expect("note item");
    let end_note = ft_1001
        .find("</w:footnote></w:footnotes>")
        .expect("end note");
    let extra_rows = ft_1001[first_item..end_note]
        .replace("Red", "Green")
        .replace("Blue", "Black");
    let long_ft_1001 = ft_1001.replacen(
        "</w:footnote></w:footnotes>",
        &format!("{extra_rows}</w:footnote></w:footnotes>"),
        1,
    );
    let long_ft_1002 = long_ft_1001.replace(r#"w:val="1001""#, r#"w:val="1002""#);
    let long_a = replace_parts(&notes_a, &[("word/footnotes.xml", long_ft_1001.as_bytes())]);
    let long_b = replace_parts(&long_a, &[("word/footnotes.xml", long_ft_1002.as_bytes())]);
    let mut doc_1001_nl = doc_1001.as_bytes().to_vec();
    doc_1001_nl.push(b'\n');
    let long_space = replace_parts(&long_b, &[("word/document.xml", &doc_1001_nl)]);

    work.write("long-note-a.docx", &long_a);
    work.write("long-note-b.docx", &long_b);
    work.write("long-note-space.docx", &long_space);

    for (label, target) in [
        ("bare", "long-note-b.docx"),
        ("space", "long-note-space.docx"),
    ] {
        let out = format!("long-note-{label}-out.docx");
        let (code, _, stderr) = work.run(&[
            "diff",
            "long-note-a.docx",
            target,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &out,
        ]);
        assert_eq!(code, 0, "long-note {label}: {stderr}");
        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/document.xml"),
            read_part(&long_a, "word/document.xml"),
            "long-note {label}: unchanged body must stay byte-identical"
        );
        assert_eq!(
            read_part(&out_bytes, "word/numbering.xml"),
            read_part(&long_a, "word/numbering.xml"),
            "long-note {label}: numbering part must stay byte-identical"
        );
        let out_ft = String::from_utf8(read_part(&out_bytes, "word/footnotes.xml")).unwrap();
        assert_eq!(
            out_ft.matches("<w:pPrChange ").count(),
            4,
            "long-note {label}: expected four footnote pPrChange entries: {out_ft}"
        );
        let active_ft = strip_tag_blocks(&out_ft, "<w:pPrChange", "</w:pPrChange>");
        assert_eq!(
            attr_values(&active_ft, "w:numId", "w:val"),
            vec!["1002", "1002", "1002", "1002"],
            "long-note {label}: active footnote list must use 1002: {out_ft}"
        );
    }

    let ct_base = String::from_utf8(read_part(&notes_a, "[Content_Types].xml")).unwrap();
    let rels_base = String::from_utf8(read_part(&notes_a, "word/_rels/document.xml.rels")).unwrap();
    let doc_plain = doc_1001.replace(r#"<w:footnoteReference w:id="1" />"#, "<w:t>Anchor</w:t>");
    let ft_empty = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="{W_NS}"/>"#
    );

    for (kind, part_path, root_tag, rel_kind, mime) in [
        (
            "header",
            "word/header1.xml",
            "w:hdr",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        ),
        (
            "footer",
            "word/footer1.xml",
            "w:ftr",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
        ),
        (
            "endnotes",
            "word/endnotes.xml",
            "w:endnotes",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
        ),
    ] {
        let story_xml = if kind == "endnotes" {
            ft_1001
                .replace("footnote", "endnote")
                .replace("Footnote", "Endnote")
        } else {
            format!(
                concat!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                    r#"<{root} xmlns:w="{W_NS}">"#,
                    r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1001"/></w:numPr></w:pPr><w:r><w:t>S1</w:t></w:r></w:p>"#,
                    r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1001"/></w:numPr></w:pPr><w:r><w:t>S2</w:t></w:r></w:p>"#,
                    r#"</{root}>"#
                ),
                root = root_tag,
                W_NS = W_NS,
            )
        };
        let story_doc = if kind == "endnotes" {
            doc_plain.replace("<w:t>Anchor</w:t>", r#"<w:endnoteReference w:id="1" />"#)
        } else {
            doc_plain.replacen(
                "<w:sectPr>",
                &format!(r#"<w:sectPr><w:{kind}Reference w:type="default" r:id="rId77"/>"#),
                1,
            )
        };
        let ct = ct_base.replacen(
            "</Types>",
            &format!(r#"<Override PartName="/{part_path}" ContentType="{mime}"/></Types>"#),
            1,
        );
        let rels = rels_base.replacen(
            "</Relationships>",
            &format!(
                r#"<Relationship Id="rId77" Type="{rel_kind}" Target="{}"/></Relationships>"#,
                &part_path["word/".len()..]
            ),
            1,
        );
        let story_a = replace_parts(
            &notes_a,
            &[
                ("word/document.xml", story_doc.as_bytes()),
                ("word/footnotes.xml", ft_empty.as_bytes()),
                (part_path, story_xml.as_bytes()),
                ("[Content_Types].xml", ct.as_bytes()),
                ("word/_rels/document.xml.rels", rels.as_bytes()),
            ],
        );
        let story_doc_b = story_doc.replace(r#"w:val="1001""#, r#"w:val="1002""#);
        let story_b = replace_parts(&story_a, &[("word/document.xml", story_doc_b.as_bytes())]);
        let mut story_xml_nl = story_xml.as_bytes().to_vec();
        story_xml_nl.push(b'\n');
        let story_space = replace_parts(&story_b, &[(part_path, &story_xml_nl)]);

        let a_name = format!("body-{kind}-a.docx");
        let b_name = format!("body-{kind}-b.docx");
        let s_name = format!("body-{kind}-space.docx");
        work.write(&a_name, &story_a);
        work.write(&b_name, &story_b);
        work.write(&s_name, &story_space);

        for (label, target) in [("bare", b_name.as_str()), ("space", s_name.as_str())] {
            let out = format!("body-{kind}-{label}-out.docx");
            let (code, _, stderr) = work.run(&[
                "diff",
                &a_name,
                target,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &out,
            ]);
            assert_eq!(code, 0, "body-{kind} {label}: {stderr}");
            let out_bytes = work.read(&out);
            assert_eq!(
                read_part(&out_bytes, part_path),
                read_part(&story_a, part_path),
                "body-{kind} {label}: untouched {part_path} must stay byte-identical"
            );
            let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
            assert_eq!(
                out_doc.matches("<w:pPrChange ").count(),
                3,
                "body-{kind} {label}: expected three body pPrChange entries: {out_doc}"
            );
        }
    }
}

#[test]
fn docx_diff_decodes_xml_references_in_field_data_and_numbering() {
    let work = Work::new("xml-ref-decoding");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_field = |raw_data: &str| {
        let field = format!(
            r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData>{raw_data}</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#
        );
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };

    for (label, old_data, new_data, expect_change) in [
        ("amp-change", "<![CDATA[amp]]>", "&amp;", true),
        ("reverse-amp", "&amp;", "<![CDATA[amp]]>", true),
        ("lt-name", "<![CDATA[lt]]>", "&lt;", true),
        ("ref-same", "<![CDATA[YQ==]]>", "Y&#81;==", false),
        ("both-ref", "<![CDATA[YQ==]]>", "Y&#x51;==", false),
        ("literal-ref", "YQ==", "Y&#81;==", false),
        ("real-plus", "<![CDATA[+w==]]>", "&#43;w==", false),
        ("amp-same", "<![CDATA[&]]>", "&amp;", false),
    ] {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        work.write(&a, &make_field(old_data));
        work.write(&b, &make_field(new_data));
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let doc_xml = String::from_utf8(read_part(&work.read(&out), "word/document.xml")).unwrap();
        if expect_change {
            assert!(
                !doc_xml.contains("<w:fldSimple"),
                "{label}: changed field data must expand to complex field runs: {doc_xml}"
            );
            assert!(
                doc_xml.contains("<w:del ") && doc_xml.contains("<w:ins "),
                "{label}: expected tracked del and ins revisions: {doc_xml}"
            );
            assert!(
                doc_xml.contains(&format!("<w:fldData>{old_data}</w:fldData>")),
                "{label}: deleted field data must preserve original XML {old_data}: {doc_xml}"
            );
            assert!(
                doc_xml.contains(&format!("<w:fldData>{new_data}</w:fldData>")),
                "{label}: inserted field data must preserve original XML {new_data}: {doc_xml}"
            );
        } else {
            assert!(
                doc_xml.contains("<w:fldSimple"),
                "{label}: equivalent field data must keep fldSimple unchanged: {doc_xml}"
            );
            assert!(
                !doc_xml.contains("<w:del ") && !doc_xml.contains("<w:ins "),
                "{label}: equivalent field data must emit zero revisions: {doc_xml}"
            );
        }
    }

    let md =
        "1. One\n2. Two\n3. Three\n\nSee note.[^1]\n\n[^1]: Items\n\n    1. Red\n    2. Blue\n";
    build_md_docx(&work, md, "num-base.docx");
    let num_base = work.read("num-base.docx");
    let ft_1001 = String::from_utf8(read_part(&num_base, "word/footnotes.xml"))
        .unwrap()
        .replace(r#"w:val="1002""#, r#"w:val="1001""#);
    let num_a = replace_parts(&num_base, &[("word/footnotes.xml", ft_1001.as_bytes())]);
    let num_xml = String::from_utf8(read_part(&num_a, "word/numbering.xml")).unwrap();
    work.write("num-a.docx", &num_a);

    for (label, ws_ref) in [("number-ref", "&#32;"), ("num-hex", "&#x20;")] {
        let updated_num = num_xml.replacen(
            r#"w:abstractNumId="99411">"#,
            &format!(r#"w:abstractNumId="99411">{ws_ref}"#),
            1,
        );
        assert_ne!(updated_num, num_xml, "{label}: fixture abstractNumId 99411");
        let b = format!("{label}.docx");
        let out = format!("{label}-out.docx");
        work.write(
            &b,
            &replace_parts(&num_a, &[("word/numbering.xml", updated_num.as_bytes())]),
        );
        let (code, _, stderr) = work.run(&["diff", "num-a.docx", &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");
        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/document.xml"),
            read_part(&num_a, "word/document.xml"),
            "{label}: whitespace char ref in abstractNum must not rewrite body list items"
        );
        assert_eq!(
            read_part(&out_bytes, "word/footnotes.xml"),
            read_part(&num_a, "word/footnotes.xml"),
            "{label}: whitespace char ref in abstractNum must not rewrite footnote list items"
        );
        assert_eq!(
            read_part(&out_bytes, "word/numbering.xml"),
            read_part(&num_a, "word/numbering.xml"),
            "{label}: whitespace char ref in abstractNum must not allocate split numbering"
        );
    }
}

#[test]
fn docx_diff_keeps_comment_anchors_unchanged_during_in_place_comment_edits() {
    let work = Work::new("comment-in-place");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let base_doc = String::from_utf8(read_part(&literal, "word/document.xml")).unwrap();
    let anchored_doc = base_doc
        .replacen("</w:pPr>", r#"</w:pPr><w:commentRangeStart w:id="5"/>"#, 1)
        .replacen(
            "</w:p>",
            r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r></w:p>"#,
            1,
        );
    let base_comments = String::from_utf8(read_part(&literal, "word/comments.xml")).unwrap();
    let comments_open = base_comments
        .split(" />")
        .next()
        .expect("empty comments root");

    let make_comment_docx = |raw_text: &str, trailing_newline: bool| {
        let cmt = format!(
            r#"{comments_open}><w:comment w:id="5" w:author="Test"><w:p><w:r><w:t>{raw_text}</w:t></w:r></w:p></w:comment></w:comments>"#
        );
        let mut doc_bytes = anchored_doc.as_bytes().to_vec();
        if trailing_newline {
            doc_bytes.push(b'\n');
        }
        replace_parts(
            &literal,
            &[
                ("word/document.xml", &doc_bytes),
                ("word/comments.xml", cmt.as_bytes()),
            ],
        )
    };

    for (label, old_raw, new_raw, expect_comment_edit) in [
        ("cdata-edit", "<![CDATA[red]]>", "<![CDATA[blue]]>", true),
        (
            "mixed-edit",
            "A<![CDATA[red]]>B",
            "A<![CDATA[blue]]>B",
            true,
        ),
        ("amp-edit", "<![CDATA[amp]]>", "&amp;", true),
        ("ref-same", "<![CDATA[red]]>", "r&#101;d", false),
    ] {
        let a_bytes = make_comment_docx(old_raw, false);
        let b_bare = make_comment_docx(new_raw, false);
        let b_space = make_comment_docx(new_raw, true);
        let a_name = format!("{label}-a.docx");
        let b_bare_name = format!("{label}-bare-b.docx");
        let b_space_name = format!("{label}-space-b.docx");
        work.write(&a_name, &a_bytes);
        work.write(&b_bare_name, &b_bare);
        work.write(&b_space_name, &b_space);

        for (variant, target) in [
            ("bare", b_bare_name.as_str()),
            ("space", b_space_name.as_str()),
        ] {
            let out = format!("{label}-{variant}-out.docx");
            let (code, _, stderr) = work.run(&[
                "diff",
                &a_name,
                target,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &out,
            ]);
            assert_eq!(code, 0, "{label} {variant}: {stderr}");
            let out_bytes = work.read(&out);
            assert_eq!(
                read_part(&out_bytes, "word/document.xml"),
                read_part(&a_bytes, "word/document.xml"),
                "{label} {variant}: body comment anchor must stay byte-identical without revisions"
            );
            let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();
            assert_eq!(
                out_cmt.matches("<w:comment ").count(),
                1,
                "{label} {variant}: must keep exactly one comment without duplicating: {out_cmt}"
            );
            if expect_comment_edit {
                assert!(
                    out_cmt.contains("<w:del ") && out_cmt.contains("<w:ins "),
                    "{label} {variant}: expected in-place tracked edit inside comment 5: {out_cmt}"
                );
            } else {
                assert!(
                    !out_cmt.contains("<w:del ") && !out_cmt.contains("<w:ins "),
                    "{label} {variant}: equivalent comment text must emit zero revisions: {out_cmt}"
                );
            }
        }
        assert_eq!(
            read_part(
                &work.read(&format!("{label}-bare-out.docx")),
                "word/comments.xml"
            ),
            read_part(
                &work.read(&format!("{label}-space-out.docx")),
                "word/comments.xml"
            ),
            "{label}: trailing newline on document.xml must not change comments output"
        );
    }
}

#[test]
fn redact_deep_scrub_refuses_unchecked_custom_xml_parts() {
    let mut zip = ArchiveWriter::new();
    zip.write_deflated(
        "word/document.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W_NS}"><w:body><w:p><w:r><w:t>Clean</w:t></w:r></w:p></w:body></w:document>"#).as_bytes(),
    )
    .unwrap();
    zip.write_deflated("customXml/item1.xml", b"<secret>LEAK</secret>")
        .unwrap();
    let raw = zip.finish().unwrap();
    let err = weavon_cli::subcommands::redact::deep_scrub_docx(&raw, true)
        .expect_err("deep_scrub_docx must refuse unchecked customXml parts");
    let msg = err.to_string();
    assert!(msg.contains("customXml/item1.xml"), "{msg}");
}

#[path = "diff/story_and_xml_invariants.rs"]
mod story_and_xml_invariants;
#[path = "diff/xml_and_comments.rs"]
mod xml_and_comments;
