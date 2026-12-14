//! The template fill of `weavon_docx::edit`.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::collections::BTreeMap;

use edit_support::{Story, docx, fixture, paragraph};
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits};
use weavon_core::revision::EditChange;
use weavon_core::{Context, Reader, ReaderOptions};
use weavon_docx::edit::{
    DataProblem, DocxEditError, DocxEditOutput, FillOptions, MissingKeyPolicy, TemplateIssueKind,
    TemplateValue, fill_docx_template, index_docx, lint_docx_template,
};

/// The second, third, and fourth run of the tag are the runs that Word
/// spell check makes.
const SPLIT_TAG: &str = concat!(
    r#"<w:p w14:paraId="00000001" w14:textId="77777777">"#,
    r#"<w:r><w:t xml:space="preserve">Dear </w:t></w:r>"#,
    r#"<w:r><w:rPr><w:b/><w:color w:val="1F4E79"/></w:rPr><w:t>{{cli</w:t></w:r>"#,
    r#"<w:proofErr w:type="spellStart"/>"#,
    r#"<w:r><w:rPr><w:lang w:val="en-GB"/></w:rPr><w:t>ent.na</w:t></w:r>"#,
    r#"<w:proofErr w:type="spellEnd"/>"#,
    r#"<w:r><w:t>me}}</w:t></w:r>"#,
    r#"<w:r><w:t>,</w:t></w:r></w:p>"#,
);

const HEADER_ROW: &str = concat!(
    r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>"#,
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Item</w:t></w:r></w:p></w:tc>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>"#,
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Price</w:t></w:r></w:p></w:tc></w:tr>"#,
);

const LOOP_ROW: &str = concat!(
    r#"<w:tr><w:trPr><w:trHeight w:val="400"/></w:trPr>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:tcBorders>"#,
    r#"<w:top w:val="single" w:sz="8" w:space="0" w:color="FF0000"/>"#,
    r#"<w:bottom w:val="double" w:sz="4" w:space="0" w:color="00B050"/></w:tcBorders>"#,
    r#"<w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/></w:tcPr>"#,
    r#"<w:p><w:r><w:rPr><w:i/><w:sz w:val="20"/></w:rPr><w:t>{{#items}}{{name}}</w:t></w:r></w:p></w:tc>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="FFF2CC"/></w:tcPr>"#,
    r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>{{price}}{{/items}}</w:t></w:r></w:p></w:tc></w:tr>"#,
);

/// The cell of the notes loop. The loop with no item leaves the cell with
/// no paragraph.
const NOTES_CELL: &str = concat!(
    r#"<w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>"#,
    r#"<w:p><w:r><w:t>{{#notes}}</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t xml:space="preserve">Note {{text}}</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>{{/notes}}</w:t></w:r></w:p></w:tc>"#,
);

/// A paragraph with a text box. The text box paragraph belongs to the
/// outer paragraph.
const TEXT_BOX: &str = concat!(
    r#"<w:p w14:paraId="00000001" w14:textId="77777777">"#,
    r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">Outer {{y}} </w:t></w:r>"#,
    r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:100pt;height:50pt">"#,
    r#"<v:textbox><w:txbxContent><w:p><w:r><w:t>Box {{x}}</w:t></w:r></w:p></w:txbxContent>"#,
    r#"</v:textbox></v:shape></w:pict></w:r></w:p>"#,
);

/// A text box paragraph with the end tag of a section that starts in the
/// outer paragraph.
const CROSSING_TEXT_BOX: &str = concat!(
    r#"<w:p><w:r><w:t>{{#s}}</w:t></w:r>"#,
    r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml">"#,
    r#"<v:textbox><w:txbxContent><w:p><w:r><w:t>{{/s}}</w:t></w:r></w:p></w:txbxContent>"#,
    r#"</v:textbox></v:shape></w:pict></w:r></w:p>"#,
);

fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="5000" w:type="pct"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="2000"/></w:tblGrid>{HEADER_ROW}{LOOP_ROW}</w:tbl>"#
    );
    let lines = |lines: &[&str]| {
        lines
            .iter()
            .enumerate()
            .map(|(at, text)| paragraph(&format!("{:08X}", at + 1), text))
            .collect::<String>()
    };
    vec![
        ("fill-split-runs.docx", docx(SPLIT_TAG, &[])),
        (
            "fill-table-loop.docx",
            docx(
                &format!(
                    "{}{table}{}",
                    paragraph("00000001", "Order {{order}}"),
                    paragraph("00000002", "Total {{total}}")
                ),
                &[],
            ),
        ),
        (
            "fill-paragraphs.docx",
            docx(
                &lines(&[
                    "Status report",
                    "{{#approved}}",
                    "Approved by {{approver}}.",
                    "{{/approved}}",
                    " {{^approved}} ",
                    "Pending review.",
                    "{{/approved}}",
                    "Signed: {{#urgent}}URGENT {{/urgent}}yes.",
                    "{{#people}}",
                    "Name: {{name}}",
                    "{{/people}}",
                    "End",
                ]),
                &[],
            ),
        ),
        (
            "fill-unclosed.docx",
            docx(
                &lines(&[
                    "{{title}} for {{client.name}}",
                    "{{#items}}",
                    "Item {{name}}",
                ]),
                &[],
            ),
        ),
        (
            "fill-missing.docx",
            docx(
                &lines(&["Hello {{name}}, {{#vip}}VIP {{/vip}}ref {{ref}}."]),
                &[],
            ),
        ),
        (
            "fill-mixed.docx",
            docx(
                &format!(
                    "{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"5000\"/></w:tblGrid><w:tr>{NOTES_CELL}</w:tr></w:tbl>{}",
                    lines(&[
                        "{{a}} and {{other}}",
                        "{{name}} for {{#client}}{{name}}{{/client}}"
                    ]),
                    paragraph("00000009", "End")
                ),
                &[Story::Header(&paragraph("0000000A", "{{title}} draft"))],
            ),
        ),
        (
            "fill-issues.docx",
            docx(
                &format!(
                    "{}{CROSSING_TEXT_BOX}",
                    lines(&[
                        "{{bad name}} {{/stray}}",
                        "{{#a}}{{/b}}",
                        "{{#loose}} with text",
                        "{{/loose}}",
                        "{{#ok}}fine{{/ok}} {{open",
                    ])
                ),
                &[],
            ),
        ),
        ("fill-text-box.docx", docx(TEXT_BOX, &[])),
        (
            "fill-only-row.docx",
            docx(
                &format!(
                    "{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>{LOOP_ROW}</w:tbl>{}",
                    paragraph("00000001", "Before"),
                    paragraph("00000002", "After")
                ),
                &[],
            ),
        ),
    ]
}

#[test]
fn each_tracked_fixture_is_the_output_of_its_builder() {
    edit_support::check_fixtures(&fixtures());
}

#[test]
#[ignore = "writes the tracked fixtures"]
fn write_fixtures() {
    edit_support::write_fixtures(&fixtures());
}

fn text(value: &str) -> TemplateValue {
    TemplateValue::Text(value.to_owned())
}

fn data<const N: usize>(pairs: [(&str, TemplateValue); N]) -> BTreeMap<String, TemplateValue> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn fill(
    template: &[u8],
    data: &BTreeMap<String, TemplateValue>,
    missing: MissingKeyPolicy,
) -> Result<DocxEditOutput, DocxEditError> {
    let options = FillOptions::default().with_missing(missing);
    fill_docx_template(
        template,
        "order.docx",
        data,
        &options,
        ArchiveLimits::default(),
    )
}

fn part(bytes: &[u8], path: &str) -> String {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(path).unwrap().unwrap()).unwrap()
}

/// Returns the text of each paragraph of the main document.
fn texts(bytes: &[u8]) -> Vec<String> {
    index_docx(bytes, "out.docx", ArchiveLimits::default())
        .unwrap()
        .paragraphs
        .into_iter()
        .filter(|paragraph| paragraph.part_path == "word/document.xml")
        .map(|paragraph| paragraph.text)
        .collect()
}

/// Checks that the DOCX reader reads `output`, and that each entry outside
/// the modified parts has the raw bytes of the source entry.
fn check_output(template: &[u8], output: &DocxEditOutput) {
    let Reader::Binary(reader) = weavon_docx::reader("docx").unwrap() else {
        panic!("the DOCX reader reads bytes");
    };
    reader
        .read(
            &output.bytes,
            &ReaderOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let source = Archive::open(template, ArchiveLimits::default()).unwrap();
    let written = Archive::open(&output.bytes, ArchiveLimits::default()).unwrap();
    assert_eq!(source.len(), written.len());
    let mut copies = 0;
    for at in 0..source.len() {
        let (old, new) = (
            source.raw_entry(at).unwrap(),
            written.raw_entry(at).unwrap(),
        );
        assert_eq!(old.name(), new.name());
        let name = String::from_utf8(old.name().to_vec()).unwrap();
        if output.modified_parts.contains(&name) {
            continue;
        }
        assert_eq!(old.local_header(), new.local_header(), "{name}");
        assert_eq!(old.data(), new.data(), "{name}");
        assert_eq!(old.data_descriptor(), new.data_descriptor(), "{name}");
        copies += 1;
    }
    assert_eq!(copies, output.untouched_entries);
}

fn changes(output: &DocxEditOutput) -> Vec<String> {
    output
        .receipt
        .changes
        .iter()
        .map(|change| match change {
            EditChange::Replaced { locator, .. } => format!("replaced {locator}"),
            EditChange::Inserted { locator, .. } => format!("inserted {locator}"),
            EditChange::Removed { locator, .. } => format!("removed {locator}"),
            _ => "other".to_owned(),
        })
        .collect()
}

fn moves(output: &DocxEditOutput) -> Vec<String> {
    output
        .receipt
        .moves
        .iter()
        .map(|moved| format!("{} {}", moved.old, moved.new))
        .collect()
}

#[test]
fn a_tag_split_across_runs_takes_the_formatting_of_its_first_run() {
    let template = fixture("fill-split-runs.docx");
    let filled_paragraph = |value: &str| {
        let client = data([("client", TemplateValue::Map(data([("name", text(value))])))]);
        let output = fill(&template, &client, MissingKeyPolicy::Error).unwrap();
        check_output(&template, &output);
        assert_eq!(output.modified_parts, vec!["word/document.xml".to_owned()]);
        let document = part(&output.bytes, "word/document.xml");
        let start = document.find("<w:p ").unwrap();
        let end = document.find("</w:p>").unwrap() + "</w:p>".len();
        (texts(&output.bytes), document[start..end].to_owned())
    };
    let expected = |space: &str, value: &str| {
        format!(
            concat!(
                r#"<w:p w14:paraId="00000001" w14:textId="77777777">"#,
                r#"<w:r><w:t xml:space="preserve">Dear </w:t></w:r>"#,
                r#"<w:r><w:rPr><w:b/><w:color w:val="1F4E79"/></w:rPr><w:t{}>{}</w:t></w:r>"#,
                r#"<w:proofErr w:type="spellStart"/><w:proofErr w:type="spellEnd"/>"#,
                r#"<w:r><w:t>,</w:t></w:r></w:p>"#,
            ),
            space, value
        )
    };
    assert_eq!(
        filled_paragraph("Ada Lovelace"),
        (
            vec!["Dear Ada Lovelace,".to_owned()],
            expected("", "Ada Lovelace")
        )
    );
    assert_eq!(
        filled_paragraph(" Ada & Co "),
        (
            vec!["Dear  Ada & Co ,".to_owned()],
            expected(r#" xml:space="preserve""#, " Ada &amp; Co ")
        )
    );
}

fn item(name: &str, price: &str) -> BTreeMap<String, TemplateValue> {
    data([("name", text(name)), ("price", text(price))])
}

#[test]
fn a_row_loop_clones_the_template_row_for_each_item() {
    let template = fixture("fill-table-loop.docx");
    let items = vec![
        item("Bolt", "4.00"),
        item("Nut", "0.50"),
        item("Washer", "0.10"),
    ];
    let values = data([
        ("order", text("42")),
        ("total", text("4.60")),
        ("items", TemplateValue::List(items)),
    ]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    let row = |name: &str, price: &str| {
        LOOP_ROW
            .replace("{{#items}}{{name}}", name)
            .replace("{{price}}{{/items}}", price)
    };
    let rows = format!(
        "{HEADER_ROW}{}{}{}</w:tbl>",
        row("Bolt", "4.00"),
        row("Nut", "0.50"),
        row("Washer", "0.10")
    );
    assert!(part(&output.bytes, "word/document.xml").contains(&rows));
    assert_eq!(
        texts(&output.bytes),
        [
            "Order 42",
            "Item",
            "Price",
            "Bolt",
            "4.00",
            "Nut",
            "0.50",
            "Washer",
            "0.10",
            "Total 4.60"
        ]
    );
    assert_eq!(
        changes(&output),
        [
            "replaced order.docx#b1",
            "replaced order.docx#b4",
            "replaced order.docx#b5",
            "inserted order.docx#b6",
            "inserted order.docx#b7",
            "inserted order.docx#b8",
            "inserted order.docx#b9",
            "replaced order.docx#b6",
        ]
    );
    assert_eq!(moves(&output), ["order.docx#b6 order.docx#b10"]);
}

#[test]
fn a_row_loop_with_no_item_removes_the_row_and_keeps_the_header() {
    let template = fixture("fill-table-loop.docx");
    let values = data([
        ("order", text("43")),
        ("total", text("0")),
        ("items", TemplateValue::List(Vec::new())),
    ]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert!(part(&output.bytes, "word/document.xml").contains(&format!("{HEADER_ROW}</w:tbl>")));
    assert_eq!(
        texts(&output.bytes),
        ["Order 43", "Item", "Price", "Total 0"]
    );
    assert_eq!(
        changes(&output),
        [
            "replaced order.docx#b1",
            "replaced order.docx#b6",
            "removed order.docx#b4",
            "removed order.docx#b5",
        ]
    );
    assert_eq!(moves(&output), ["order.docx#b6 order.docx#b4"]);
}

#[test]
fn paragraph_sections_repeat_or_drop_their_paragraphs_and_their_tag_paragraphs() {
    let template = fixture("fill-paragraphs.docx");
    let people = TemplateValue::List(vec![
        data([("name", text("Ada"))]),
        data([("name", text("Grace"))]),
    ]);
    let approved = data([
        ("approved", TemplateValue::Bool(true)),
        ("approver", text("Grace")),
        ("urgent", TemplateValue::Bool(false)),
        ("people", people),
    ]);
    let output = fill(&template, &approved, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert_eq!(
        texts(&output.bytes),
        [
            "Status report",
            "Approved by Grace.",
            "Signed: yes.",
            "Name: Ada",
            "Name: Grace",
            "End"
        ]
    );
    let pending = data([
        ("approved", TemplateValue::Bool(false)),
        ("urgent", text("soon")),
        ("people", TemplateValue::Null),
    ]);
    let output = fill(&template, &pending, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert_eq!(
        texts(&output.bytes),
        [
            "Status report",
            "Pending review.",
            "Signed: URGENT yes.",
            "End"
        ]
    );
}

#[test]
fn an_unclosed_section_is_an_issue_and_the_fill_refuses_it() {
    let template = fixture("fill-unclosed.docx");
    let lint = lint_docx_template(&template, ArchiveLimits::default()).unwrap();
    assert_eq!(
        lint.keys.iter().map(String::as_str).collect::<Vec<_>>(),
        ["client.name", "items", "name", "title"]
    );
    assert_eq!(lint.issues.len(), 1);
    assert_eq!(lint.issues[0].locator.to_string(), "template.docx#b2");
    assert_eq!(
        lint.issues[0].kind,
        TemplateIssueKind::Unclosed {
            name: "items".to_owned()
        }
    );
    let error = fill(&template, &data([]), MissingKeyPolicy::Empty).unwrap_err();
    let DocxEditError::Template(issues) = error else {
        panic!("the fill refuses the template, not {error:?}");
    };
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].locator.to_string(), "order.docx#b2");
    assert_eq!(issues[0].kind, lint.issues[0].kind);
}

#[test]
fn the_lint_reports_each_issue_in_document_order() {
    let template = fixture("fill-issues.docx");
    let lint = lint_docx_template(&template, ArchiveLimits::default()).unwrap();
    let issues: Vec<_> = lint
        .issues
        .iter()
        .map(|issue| (issue.locator.to_string(), issue.kind.clone()))
        .collect();
    let name = |name: &str| name.to_owned();
    assert_eq!(
        issues,
        [
            (
                name("template.docx#b1"),
                TemplateIssueKind::InvalidTag {
                    tag: name("{{bad name}}")
                }
            ),
            (
                name("template.docx#b1"),
                TemplateIssueKind::UnexpectedClose {
                    name: name("stray")
                }
            ),
            (
                name("template.docx#b2"),
                TemplateIssueKind::Mismatched {
                    open: name("a"),
                    close: name("b")
                }
            ),
            (
                name("template.docx#b3"),
                TemplateIssueKind::Placement {
                    name: name("loose")
                }
            ),
            (
                name("template.docx#b5"),
                TemplateIssueKind::InvalidTag {
                    tag: name("{{open")
                }
            ),
            (
                name("template.docx#b6"),
                TemplateIssueKind::Placement { name: name("s") }
            ),
        ]
    );
    assert!(!lint.is_valid());
}

#[test]
fn a_text_box_paragraph_fills_with_the_paragraph_that_holds_it() {
    let template = fixture("fill-text-box.docx");
    let values = data([("x", text("X1")), ("y", text("Y1"))]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert_eq!(texts(&output.bytes), ["Outer Y1 \nBox X1", "Box X1"]);
    assert_eq!(
        changes(&output),
        ["replaced order.docx#b1", "replaced order.docx#b2"]
    );
}

#[test]
fn a_table_that_loses_each_row_goes_away() {
    let template = fixture("fill-only-row.docx");
    let values = data([("items", TemplateValue::List(Vec::new()))]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert!(!part(&output.bytes, "word/document.xml").contains("<w:tbl>"));
    assert_eq!(texts(&output.bytes), ["Before", "After"]);
    assert_eq!(
        changes(&output),
        ["removed order.docx#b2", "removed order.docx#b3"]
    );
    assert_eq!(moves(&output), ["order.docx#b4 order.docx#b2"]);
}

#[test]
fn a_fill_larger_than_the_entry_limit_is_refused() {
    let template = fixture("fill-only-row.docx");
    let size = part(&template, "word/document.xml").len() as u64;
    let items = (0..100).map(|at| item(&at.to_string(), "1")).collect();
    let values = data([("items", TemplateValue::List(items))]);
    let limits = ArchiveLimits {
        max_entry: size * 4,
        ..ArchiveLimits::default()
    };
    let options = FillOptions::default();
    let error = fill_docx_template(&template, "order.docx", &values, &options, limits).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::Archive(ArchiveError::EntryTooLarge { name, .. }) if name.as_str() == "word/document.xml"
        ),
        "{error:?}"
    );
}

#[test]
fn each_missing_key_policy_does_what_it_documents() {
    let template = fixture("fill-missing.docx");
    let values = data([("name", text("Ada")), ("vip", TemplateValue::Bool(true))]);
    let error = fill(&template, &values, MissingKeyPolicy::Error).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::TemplateData { key, locator, problem: DataProblem::Missing }
                if key == "ref" && locator.to_string() == "order.docx#b1"
        ),
        "{error:?}"
    );
    let filled = |values, policy| texts(&fill(&template, values, policy).unwrap().bytes);
    assert_eq!(
        filled(&values, MissingKeyPolicy::Keep),
        ["Hello Ada, VIP ref {{ref}}."]
    );
    assert_eq!(
        filled(&values, MissingKeyPolicy::Empty),
        ["Hello Ada, VIP ref ."]
    );
    let no_vip = data([("name", text("Ada"))]);
    assert_eq!(
        filled(&no_vip, MissingKeyPolicy::Keep),
        ["Hello Ada, ref {{ref}}."]
    );
    let error = fill(&template, &no_vip, MissingKeyPolicy::Error).unwrap_err();
    assert!(
        matches!(&error, DocxEditError::TemplateData { key, problem: DataProblem::Missing, .. } if key == "vip"),
        "{error:?}"
    );
}

#[test]
fn values_stay_literal_headers_fill_and_an_emptied_cell_stays_valid() {
    let template = fixture("fill-mixed.docx");
    let values = data([
        ("a", text("{{other}}")),
        ("other", text("X")),
        ("name", text("Root")),
        (
            "client",
            TemplateValue::Map(data([("name", text("Inner"))])),
        ),
        ("notes", TemplateValue::List(Vec::new())),
        ("title", text("Lease")),
    ]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert_eq!(
        texts(&output.bytes),
        ["{{other}} and X", "Root for Inner", "", "End"]
    );
    let document = part(&output.bytes, "word/document.xml");
    assert!(document.contains(r#"<w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#));
    assert!(
        part(&output.bytes, "word/header1.xml")
            .contains(r#"<w:t xml:space="preserve">Lease draft</w:t>"#)
    );
    assert_eq!(
        output.modified_parts,
        [
            "word/document.xml".to_owned(),
            "word/header1.xml".to_owned()
        ]
    );
    let notes = TemplateValue::List(vec![data([("text", text("Pay on time"))])]);
    let values = data([
        ("a", text("1")),
        ("other", text("2")),
        ("name", text("3")),
        ("client", TemplateValue::Bool(true)),
        ("notes", notes),
        ("title", TemplateValue::Null),
    ]);
    let output = fill(&template, &values, MissingKeyPolicy::Error).unwrap();
    check_output(&template, &output);
    assert_eq!(
        texts(&output.bytes),
        ["1 and 2", "3 for 3", "Note Pay on time", "End"]
    );
}

#[test]
fn values_that_cannot_fill_a_tag_are_data_errors() {
    let template = fixture("fill-missing.docx");
    let list = TemplateValue::List(vec![data([])]);
    let values = data([
        ("name", text("Ada")),
        ("vip", list.clone()),
        ("ref", text("7")),
    ]);
    let error = fill(&template, &values, MissingKeyPolicy::Error).unwrap_err();
    assert!(
        matches!(&error, DocxEditError::TemplateData { key, problem: DataProblem::InlineList, .. } if key == "vip"),
        "{error:?}"
    );
    for bad in ["\u{1}", "\u{F0003}"] {
        let values = data([
            ("name", text(bad)),
            ("vip", TemplateValue::Null),
            ("ref", text("7")),
        ]);
        let error = fill(&template, &values, MissingKeyPolicy::Error).unwrap_err();
        assert!(
            matches!(&error, DocxEditError::TemplateData { key, problem: DataProblem::InvalidText, .. } if key == "name"),
            "{error:?}"
        );
    }
    let values = data([
        ("name", list),
        ("vip", TemplateValue::Null),
        ("ref", text("7")),
    ]);
    let error = fill(&template, &values, MissingKeyPolicy::Error).unwrap_err();
    assert!(
        matches!(&error, DocxEditError::TemplateData { key, problem: DataProblem::NotText, .. } if key == "name"),
        "{error:?}"
    );
}
