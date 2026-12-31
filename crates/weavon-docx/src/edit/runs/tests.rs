use super::super::scan::scan_part;
use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

struct Output<'a> {
    part: &'a [u8],
    bytes: Vec<u8>,
}

impl Sink for Output<'_> {
    fn copy(&mut self, range: Range<usize>) -> EditResult<()> {
        self.bytes
            .extend_from_slice(self.part.get(range).unwrap_or_default());
        Ok(())
    }

    fn push(&mut self, bytes: &[u8]) -> EditResult<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn check_fits(&self, _: usize) -> EditResult<()> {
        Ok(())
    }
}

fn paragraphs(part: &str) -> Vec<Range<usize>> {
    scan_part(part.as_bytes())
        .unwrap()
        .paragraphs()
        .map(|node| node.range.clone())
        .collect()
}

fn read(part: &str) -> Runs {
    let ranges = paragraphs(part);
    let group = groups(&ranges).into_iter().next().unwrap();
    Runs::read(
        part.as_bytes(),
        "part.xml",
        &scan_part(part.as_bytes()).unwrap(),
        &group,
    )
    .unwrap()
}

fn group_ranges(ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    groups(ranges)
        .into_iter()
        .map(|group| group.paragraphs)
        .collect()
}

fn replace(part: &str, at: usize, old: &str, new: &str) -> String {
    let runs = read(part);
    let cuts: Vec<_> = runs
        .text(at)
        .match_indices(old)
        .map(|(start, _)| runs.cut(at, start..start + old.len(), new).unwrap())
        .collect();
    let cuts = Cuts::from(cuts);
    let mut output = Output {
        part: part.as_bytes(),
        bytes: Vec::new(),
    };
    runs.write(part.as_bytes(), &cuts, &mut output).unwrap();
    let written = String::from_utf8(output.bytes).unwrap();
    let after = read(&written);
    let texts: Vec<_> = (0..paragraphs(&written).len())
        .map(|at| after.text(at).to_owned())
        .collect();
    assert_eq!(texts, runs.edited_texts(&cuts), "{written}");
    written
}

#[test]
fn a_paragraph_owns_the_text_around_a_text_box_and_not_the_text_in_it() {
    let part = format!(
        concat!(
            r#"<w:p xmlns:w="{}"><w:r><w:t>Before</w:t></w:r>"#,
            "<w:r><w:pict><w:txbxContent><w:p><w:r><w:t>Inner</w:t></w:r></w:p>",
            "<w:p/></w:txbxContent></w:pict></w:r><w:r><w:t>After</w:t></w:r></w:p>",
        ),
        W
    );
    let runs = read(&part);
    assert_eq!(
        [runs.text(0), runs.text(1), runs.text(2)],
        ["Before\nAfter", "Inner", ""]
    );
    let segments: Vec<_> = runs.segments(0).collect();
    assert_eq!(segments, [0..6, 7..12]);
    assert!(runs.position(0, 7) > runs.position(1, 0));
    assert!(runs.cut(0, 4..9, "").is_none());
    assert_eq!(group_ranges(&paragraphs(&part)), vec![0..3]);
    let written = replace(&part, 0, "After", "Later");
    assert!(written.contains("<w:t>Inner</w:t>"), "{written}");
    assert!(written.contains("<w:t>Later</w:t>"), "{written}");
}

#[test]
fn groups_split_at_each_outermost_paragraph() {
    assert_eq!(
        group_ranges(&[0..10, 2..5, 5..8, 10..12, 12..20, 13..14]),
        [0..3, 3..4, 4..6]
    );
}

#[test]
fn a_run_with_a_field_character_or_a_page_break_stays() {
    let field = format!(
        r#"<w:p xmlns:w="{W}"><w:r><w:fldChar w:fldCharType="begin"/><w:t>x</w:t></w:r></w:p>"#
    );
    assert_eq!(
        replace(&field, 0, "x", ""),
        format!(r#"<w:p xmlns:w="{W}"><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#)
    );
    let page = format!(r#"<w:p xmlns:w="{W}"><w:r><w:t>x</w:t><w:br w:type="page"/></w:r></w:p>"#);
    assert_eq!(
        replace(&page, 0, "x", ""),
        format!(r#"<w:p xmlns:w="{W}"><w:r><w:br w:type="page"/></w:r></w:p>"#)
    );
    let plain =
        format!(r#"<w:p xmlns:w="{W}"><w:r><w:rPr><w:b/></w:rPr><w:t>x</w:t><w:br/></w:r></w:p>"#);
    assert_eq!(
        replace(&plain, 0, "x\n", ""),
        format!(r#"<w:p xmlns:w="{W}"></w:p>"#)
    );
}

#[test]
fn new_text_keeps_spaces_and_references_and_splits_at_tabs_and_breaks() {
    let part =
        format!(r#"<w:p xmlns:w="{W}"><w:r><w:t xml:space="default">a&#13;b</w:t></w:r></w:p>"#);
    assert_eq!(
        replace(&part, 0, "b", " c\td\ne "),
        format!(
            concat!(
                r#"<w:p xmlns:w="{}"><w:r><w:t xml:space="default">a&#13; c</w:t><w:tab/>"#,
                r#"<w:t xml:space="default">d</w:t><w:br/><w:t xml:space="preserve">e </w:t></w:r></w:p>"#
            ),
            W
        )
    );
    let tab = format!(r#"<w:p xmlns:w="{W}" xmlns:x="{W}"><x:r><x:tab/></x:r></w:p>"#);
    assert_eq!(
        replace(&tab, 0, "\t", " <&> "),
        format!(
            r#"<w:p xmlns:w="{W}" xmlns:x="{W}"><x:r><x:t xml:space="preserve"> &lt;&amp;&gt; </x:t></x:r></w:p>"#
        )
    );
}

struct Limited {
    left: usize,
    pushes: Vec<usize>,
    bytes: Vec<u8>,
}

impl Limited {
    fn new(left: usize) -> Self {
        Limited {
            left,
            pushes: Vec::new(),
            bytes: Vec::new(),
        }
    }
}

impl Sink for Limited {
    fn copy(&mut self, _: Range<usize>) -> EditResult<()> {
        Ok(())
    }

    fn push(&mut self, bytes: &[u8]) -> EditResult<()> {
        self.pushes.push(bytes.len());
        self.left = self
            .left
            .checked_sub(bytes.len())
            .ok_or_else(|| DocxEditError::verify_box(None, "the sink is full"))?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn check_fits(&self, len: usize) -> EditResult<()> {
        if len <= self.left {
            Ok(())
        } else {
            Err(DocxEditError::verify_box(None, "the sink is full"))
        }
    }
}

#[test]
fn escaped_text_reaches_the_sink_in_bounded_pieces() {
    const MAX_PUSH: usize = 32 << 10;
    let mut sink = Limited::new(usize::MAX);
    let text = format!("{}\r{}", "&".repeat(10_000), "é".repeat(10_000));
    push_escaped(&mut sink, &text).unwrap();
    assert_eq!(
        String::from_utf8(sink.bytes).unwrap(),
        format!("{}&#13;{}", "&amp;".repeat(10_000), "é".repeat(10_000))
    );
    assert!(
        sink.pushes.iter().all(|&len| len <= MAX_PUSH),
        "{:?}",
        sink.pushes
    );
    let mut full = Limited::new(1_024);
    assert!(push_escaped(&mut full, &"&".repeat(1_000_000)).is_err());
    assert!(
        matches!(full.pushes.as_slice(), [len] if *len <= MAX_PUSH),
        "{:?}",
        full.pushes
    );
}

#[test]
fn write_marked_marks_runs_around_and_inside_text_box_in_xml_order() {
    use super::super::{
        Attribution, CommentAnchor, DocxComment, EditScope, EditTarget, TextEdit, comment_docx,
        edit_docx_text,
    };
    use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

    let doc = format!(
        concat!(
            r#"<?xml version="1.0"?><w:document xmlns:w="{W}"><w:body>"#,
            r#"<w:p><w:r><w:t>Before</w:t></w:r><w:r><w:t>One</w:t></w:r>"#,
            r#"<w:r><w:pict><w:txbxContent><w:p><w:r><w:t>One</w:t></w:r></w:p></w:txbxContent></w:pict></w:r>"#,
            r#"<w:r><w:t>One</w:t></w:r><w:r><w:t>After</w:t></w:r></w:p>"#,
            r#"</w:body></w:document>"#,
        ),
        W = W
    );
    let types = concat!(
        r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
        r#"</Types>"#,
    );
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("[Content_Types].xml", types.as_bytes())
        .unwrap();
    zip.write_deflated("_rels/.rels", rels.as_bytes()).unwrap();
    zip.write_deflated("word/document.xml", doc.as_bytes())
        .unwrap();
    let bytes = zip.finish().unwrap();

    let by = Attribution::new("Alice", "2026-12-18T00:00:00Z").unwrap();
    let edit = TextEdit::new(EditTarget::WholeDocument(EditScope::Body), "One", "Two")
        .with_replace_all(true)
        .with_tracked_changes(by.clone());
    let tracked = edit_docx_text(&bytes, "test", &edit, ArchiveLimits::default()).unwrap();
    let mut archive = Archive::open(&tracked.bytes, ArchiveLimits::default()).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert_eq!(
        xml.matches("<w:delText>One</w:delText>").count(),
        3,
        "{xml}"
    );
    assert_eq!(xml.matches("<w:t>Two</w:t>").count(), 3, "{xml}");
    let before = xml.find("Before").unwrap();
    let txbx = xml.find("txbxContent").unwrap();
    let after = xml.find("After").unwrap();
    assert!(before < txbx && txbx < after, "{xml}");

    let comment = DocxComment::new(
        CommentAnchor::Text {
            target: EditTarget::WholeDocument(EditScope::Body),
            find: "BeforeOne".to_owned(),
        },
        "Note",
        by,
    );
    let commented = comment_docx(&bytes, "test", &comment, ArchiveLimits::default()).unwrap();
    let mut archive = Archive::open(&commented.bytes, ArchiveLimits::default()).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert_eq!(xml.matches("w:commentRangeStart").count(), 1, "{xml}");
    assert_eq!(xml.matches("w:commentRangeEnd").count(), 1, "{xml}");
}

#[test]
fn write_marked_handles_pure_insertions_at_start_middle_and_end_of_run() {
    use super::super::Attribution;
    use super::super::index::{FreshIds, Package};
    use weavon_archive::zip::{ArchiveLimits, ArchiveWriter};

    let doc = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="{W}"><w:body><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Pay 30 days</w:t></w:r></w:p></w:body></w:document>"#
    );
    let types = concat!(
        r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
        r#"</Types>"#,
    );
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("[Content_Types].xml", types.as_bytes())
        .unwrap();
    zip.write_deflated("_rels/.rels", rels.as_bytes()).unwrap();
    zip.write_deflated("word/document.xml", doc.as_bytes())
        .unwrap();
    let bytes = zip.finish().unwrap();

    let pkg = Package::open(&bytes, "test", ArchiveLimits::default()).unwrap();
    let part = &pkg.parts[0];
    let ranges: Vec<_> = pkg
        .paragraphs(part)
        .iter()
        .map(|p| p.xml_range.clone())
        .collect();
    let group = groups(&ranges).into_iter().next().unwrap();
    let runs = Runs::read(&part.bytes, &part.path, &part.tree, &group).unwrap();
    let by = Attribution::new("QA", "2026-12-31T00:00:00Z").unwrap();

    for (pos, inserted, expected_text) in [
        (0usize, "Please ", "Please Pay 30 days"),
        (7usize, "business ", "Pay 30 business days"),
        (11usize, " net.", "Pay 30 days net."),
    ] {
        let cut = runs.cut(0, pos..pos, inserted).unwrap();
        let cuts = Cuts::from(vec![cut]);
        let mut ids: FreshIds = pkg.fresh_ids();
        let mut output = Output {
            part: &part.bytes,
            bytes: Vec::new(),
        };
        runs.write_marked(part, &cuts, Markup::Track(&by), &mut ids, &mut output)
            .unwrap();
        let written = String::from_utf8(output.bytes).unwrap();
        assert!(
            !written.contains("<w:del"),
            "pure insertion must not emit w:del: {written}"
        );
        assert!(written.contains("<w:ins "), "{written}");
        assert!(
            written.contains("<w:b/>"),
            "must keep run formatting: {written}"
        );
        let wrapped = format!(r#"<w:body xmlns:w="{W}">{written}</w:body>"#);
        let reread = read(&wrapped);
        assert_eq!(reread.text(0), expected_text, "{written}");
    }
}
