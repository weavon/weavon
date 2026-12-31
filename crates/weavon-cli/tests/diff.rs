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
        cmt_doc.contains("<w:t>Keep</w:t></w:r><w:commentRangeEnd"),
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
