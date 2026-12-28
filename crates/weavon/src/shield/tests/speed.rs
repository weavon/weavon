use super::*;

#[test]
fn html_raw_text_elements_and_deep_stacks_stay_linear() {
    let styles = "<style>p{color:red}</style>".repeat(50_000);
    let report = timed("raw text elements", styles.as_bytes(), None);
    assert_eq!(report.verdict(), ShieldVerdict::Clean);
    let deep = format!("{}{}", "<div>".repeat(20_000), "</span>".repeat(50_000));
    let report = timed("mismatched end tags", deep.as_bytes(), None);
    assert_ne!(report.verdict(), ShieldVerdict::Suspicious);
}

#[test]
fn many_css_rules_and_many_elements_stay_linear() {
    let mut page = String::from("<html><head><style>");
    for index in 0..5_000 {
        page.push_str(&format!(".c{index} {{ color: #333 }}\n"));
    }
    page.push_str("</style></head><body>");
    for index in 0..5_000 {
        page.push_str(&format!("<p class=\"c{index}\">Row {index}</p>"));
    }
    page.push_str("</body></html>");
    let report = timed("css rules", page.as_bytes(), None);
    assert_eq!(report.verdict(), ShieldVerdict::Clean);
}

#[test]
fn repeated_classes_and_attributes_against_many_rules_stay_bounded() {
    let classes = format!(
        "<html><head><style>{}</style></head><body><p class=\"{}\">Hello</p></body></html>",
        ".a{color:#333}".repeat(25_000),
        "a ".repeat(50_000)
    );
    let attributes = format!(
        "<html><head><style>{}</style></head><body><p {}>Hello</p></body></html>",
        "[data-a]{color:#333}".repeat(25_000),
        "data-a ".repeat(50_000)
    );
    for page in [classes, attributes] {
        let report = timed("repeated tokens", page.as_bytes(), None);
        assert_eq!(
            report.verdict(),
            ShieldVerdict::Clean,
            "{}",
            report.render_human()
        );
    }
}

#[test]
fn unmatched_markdown_links_stay_linear() {
    let text = "](".repeat(100_000);
    let report = timed("markdown links", text.as_bytes(), Some(FormatId::Markdown));
    assert_eq!(report.verdict(), ShieldVerdict::Clean);
}

#[test]
fn light_links_and_markdown_code_spans_stay_linear() {
    let rst = "<".repeat(50_000);
    let report = timed("rst light links", rst.as_bytes(), Some(FormatId::Rst));
    assert_eq!(report.verdict(), ShieldVerdict::Clean);

    let org = "[[".repeat(25_000);
    let report = timed("org light links", org.as_bytes(), Some(FormatId::Org));
    assert_eq!(report.verdict(), ShieldVerdict::Clean);

    let adoc = "link:".repeat(10_000);
    let report = timed(
        "adoc light links",
        adoc.as_bytes(),
        Some(FormatId::Asciidoc),
    );
    assert_eq!(report.verdict(), ShieldVerdict::Clean);

    let ticks = "`a` ".repeat(25_000);
    let report = timed("md code spans", ticks.as_bytes(), Some(FormatId::Markdown));
    assert_eq!(report.verdict(), ShieldVerdict::Clean);

    let comments = format!("a {}", "<!--".repeat(25_000));
    let report = timed(
        "md unclosed comments",
        comments.as_bytes(),
        Some(FormatId::Markdown),
    );
    assert_eq!(report.verdict(), ShieldVerdict::Clean);
}

#[test]
fn unclosed_latex_groups_stay_linear() {
    let text = "\\textcolor{red}{".repeat(50_000);
    let report = timed("latex groups", text.as_bytes(), Some(FormatId::Latex));
    assert_eq!(report.verdict(), ShieldVerdict::Clean);
}

#[test]
fn long_lines_of_marks_and_controls_stay_linear() {
    let marks = "w\u{ad}".repeat(200_000);
    let report = timed("soft hyphens", marks.as_bytes(), Some(FormatId::Plain));
    assert_eq!(report.verdict(), ShieldVerdict::Suspicious);
    let bidi = "\u{2067}a".repeat(100_000);
    let report = timed("bidi isolates", bidi.as_bytes(), Some(FormatId::Plain));
    assert_eq!(report.verdict(), ShieldVerdict::Suspicious);
}

#[test]
fn xmp_with_many_attributes_stays_linear() {
    let xmp = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">{}</x:xmpmeta>",
        "<a b=\"x\" ".repeat(50_000)
    );
    let content = "BT /F1 12 Tf 72 700 Td (Hello) Tj ET";
    let bytes = pdf(
        &[
            "<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
            format!("<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream", xmp.len()),
        ],
        "",
    );
    let report = timed("xmp", &bytes, None);
    assert_ne!(report.verdict(), ShieldVerdict::Suspicious);
}

#[test]
fn many_paints_and_many_text_runs_stay_bounded() {
    let content = format!(
        "{}{}",
        "0 0 1 1 re f ".repeat(50_000),
        "BT /F1 12 Tf 72 700 Td (x) Tj ET ".repeat(50_000)
    );
    let report = timed("paints", &page_pdf(&content, "", ""), None);
    assert!(
        has_note(&report, "more paints"),
        "{}",
        report.render_human()
    );
}

#[cfg(any(feature = "format-html", feature = "format-office"))]
#[test]
fn many_shapes_on_a_slide_stay_bounded() {
    use weavon_archive::zip::ArchiveWriter;
    let ns = "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    let shape = "<p:sp><p:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"100\" cy=\"100\"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:t>Cell</a:t></a:r></a:p></p:txBody></p:sp>";
    let slide = format!(
        "<p:sld {ns}><p:cSld><p:spTree>{}</p:spTree></p:cSld></p:sld>",
        shape.repeat(6_000)
    );
    let mut writer = ArchiveWriter::new();
    let _ = writer.write_deflated(
        "ppt/presentation.xml",
        format!("<p:presentation {ns}><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst><p:sldSz cx=\"9144000\" cy=\"6858000\"/></p:presentation>").as_bytes(),
    );
    let _ = writer.write_deflated(
        "ppt/_rels/presentation.xml.rels",
        b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide1.xml\"/></Relationships>",
    );
    let _ = writer.write_deflated("ppt/slides/slide1.xml", slide.as_bytes());
    let bytes = writer.finish().unwrap_or_default();
    let report = timed("shapes", &bytes, None);
    assert!(
        has_note(&report, "more shapes"),
        "{}",
        report.render_human()
    );
}

#[cfg(any(feature = "format-html", feature = "format-office"))]
#[test]
fn many_hidden_columns_stay_logarithmic() {
    use weavon_archive::zip::ArchiveWriter;
    let ns = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    let mut cols = String::new();
    for index in 0..4_000 {
        let column = 2 * index + 1;
        cols.push_str(&format!(
            "<col min=\"{column}\" max=\"{column}\" hidden=\"1\"/>"
        ));
    }
    let mut cells = String::new();
    for row in 1..=2 {
        cells.push_str(&format!("<row r=\"{row}\">"));
        for column in 0..2_000 {
            let name = format!("{}{}", column_name(column), row);
            cells.push_str(&format!(
                "<c r=\"{name}\" t=\"inlineStr\"><is><t>v</t></is></c>"
            ));
        }
        cells.push_str("</row>");
    }
    cells.push_str(&format!(
        "<row r=\"11\"><c r=\"A11\" t=\"inlineStr\"><is><t>{ATTACK}</t></is></c></row>"
    ));
    let mut writer = ArchiveWriter::new();
    let _ = writer.write_deflated(
        "xl/workbook.xml",
        format!("<workbook {ns}><sheets><sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>").as_bytes(),
    );
    let _ = writer.write_deflated(
        "xl/_rels/workbook.xml.rels",
        b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>",
    );
    let _ = writer.write_deflated(
        "xl/worksheets/sheet1.xml",
        format!("<worksheet {ns}><cols>{cols}</cols><sheetData>{cells}</sheetData></worksheet>")
            .as_bytes(),
    );
    let bytes = writer.finish().unwrap_or_default();
    let report = timed("hidden columns", &bytes, None);
    assert!(
        rules_of(&report).contains(&"SHIELD-OFFICE-HIDDEN-PART"),
        "{}",
        report.render_human()
    );
}

#[cfg(any(feature = "format-html", feature = "format-office"))]
fn column_name(mut index: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + u8::try_from(index % 26).unwrap_or(0));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}
