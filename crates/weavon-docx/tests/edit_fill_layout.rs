//! Template sections in nested tables, sections that share a row, and the
//! `w14:paraId` of repeated paragraphs.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::collections::{BTreeMap, BTreeSet};

use edit_support::{docx, paragraph, text_box_paragraph};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_core::revision::{EditChange, Sha256Digest};
use weavon_core::{Context, Reader, ReaderOptions};
use weavon_docx::edit::{
    DocxEditOutput, EditTarget, FillOptions, TemplateIssueKind, TemplateValue, TextEdit,
    edit_docx_text, fill_docx_template, index_docx, lint_docx_template,
};

type Data = BTreeMap<String, TemplateValue>;

fn data<const N: usize>(pairs: [(&str, TemplateValue); N]) -> Data {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn text(value: &str) -> TemplateValue {
    TemplateValue::Text(value.to_owned())
}

fn fill(template: &[u8], values: &Data) -> DocxEditOutput {
    fill_docx_template(
        template,
        "order.docx",
        values,
        &FillOptions::default(),
        ArchiveLimits::default(),
    )
    .unwrap()
}

fn plain(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn cell(content: &str) -> String {
    format!("<w:tc><w:tcPr/>{content}</w:tc>")
}

fn table(columns: usize, rows: &str) -> String {
    let grid = r#"<w:gridCol w:w="2000"/>"#.repeat(columns);
    format!("<w:tbl><w:tblPr/><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>")
}

fn document(bytes: &[u8]) -> String {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap()
}

fn read(bytes: &[u8]) {
    let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
        panic!("the DOCX reader reads bytes");
    };
    reader
        .read(bytes, &ReaderOptions::default(), &mut Context::pure())
        .unwrap();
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

#[test]
fn cells_of_nested_tables_that_lose_each_paragraph_get_one_in_document_order() {
    let inner = table(
        2,
        &format!(
            "<w:tr>{}{}</w:tr>",
            cell(&[plain("{{#a}}"), plain("Inner"), plain("{{/a}}")].concat()),
            cell(&plain("Keep"))
        ),
    );
    let outer = table(
        1,
        &format!(
            "<w:tr>{}</w:tr>",
            cell(&[inner, plain("{{#b}}"), plain("Tail"), plain("{{/b}}")].concat())
        ),
    );
    let template = docx(&format!("{outer}{}", plain("End")), &[]);
    let values = data([
        ("a", TemplateValue::Bool(false)),
        ("b", TemplateValue::Null),
    ]);
    let output = fill(&template, &values);
    read(&output.bytes);
    let texts: Vec<_> = index_docx(&output.bytes, "order.docx", ArchiveLimits::default())
        .unwrap()
        .paragraphs
        .into_iter()
        .map(|p| p.text)
        .collect();
    assert_eq!(texts, ["", "Keep", "", "End"]);
    let xml = document(&output.bytes);
    assert!(xml.contains("<w:tc><w:tcPr/><w:p/></w:tc>"), "{xml}");
    assert!(xml.contains("</w:tbl><w:p/></w:tc>"), "{xml}");
    assert_eq!(
        changes(&output),
        [
            "inserted order.docx#b1",
            "inserted order.docx#b3",
            "removed order.docx#b1",
            "removed order.docx#b2",
            "removed order.docx#b3",
            "removed order.docx#b5",
            "removed order.docx#b6",
            "removed order.docx#b7",
        ]
    );
    let moves: Vec<_> = output
        .receipt
        .moves
        .iter()
        .map(|moved| format!("{} {}", moved.old, moved.new))
        .collect();
    assert_eq!(
        moves,
        ["order.docx#b4 order.docx#b2", "order.docx#b8 order.docx#b4"]
    );
}

fn placement_issues(body: &str) -> Vec<(String, TemplateIssueKind)> {
    lint_docx_template(&docx(body, &[]), ArchiveLimits::default())
        .unwrap()
        .issues
        .into_iter()
        .map(|issue| (issue.locator.to_string(), issue.kind))
        .collect()
}

#[test]
fn two_sections_in_one_row_are_a_placement_issue() {
    let row = format!(
        "<w:tr>{}{}{}{}</w:tr>",
        cell(&plain("{{#a}}A")),
        cell(&plain("B{{/a}}")),
        cell(&plain("{{#b}}C")),
        cell(&plain("D{{/b}}"))
    );
    assert_eq!(
        placement_issues(&table(4, &row)),
        [(
            "template.docx#b3".to_owned(),
            TemplateIssueKind::Placement {
                name: "b".to_owned()
            }
        )]
    );
}

#[test]
fn a_section_in_one_cell_with_text_beside_its_tags_is_a_placement_issue() {
    let row = format!(
        "<w:tr>{}{}</w:tr>",
        cell(&plain("Col1")),
        cell(&[plain("{{#note}}Title"), plain("{{body}}{{/note}}")].concat())
    );
    assert_eq!(
        placement_issues(&table(2, &row)),
        [(
            "template.docx#b2".to_owned(),
            TemplateIssueKind::Placement {
                name: "note".to_owned()
            }
        )]
    );
}

#[test]
fn each_repeated_paragraph_gets_its_own_para_id() {
    let template = docx(
        &[
            paragraph("00000001", "Team"),
            paragraph("00000002", "{{#people}}"),
            paragraph("00000003", "Name {{name}}"),
            text_box_paragraph(
                "00000004",
                "Card {{name}}",
                &paragraph("00000005", "Box {{name}}"),
            ),
            paragraph("00000006", "{{/people}}"),
            paragraph("00000007", "End"),
        ]
        .concat(),
        &[],
    );
    let people = ["Ada", "Grace", "Linus"]
        .into_iter()
        .map(|name| data([("name", text(name))]))
        .collect();
    let output = fill(&template, &data([("people", TemplateValue::List(people))]));
    read(&output.bytes);
    let xml = document(&output.bytes);
    let ids: Vec<&str> = xml
        .split(r#"w14:paraId=""#)
        .skip(1)
        .filter_map(|rest| rest.get(..8))
        .collect();
    assert_eq!(ids.len(), 11, "{xml}");
    let unique: BTreeSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
    for id in &ids {
        let value = u32::from_str_radix(id, 16).unwrap();
        assert!((1..=0x7FFF_FFFF).contains(&value), "{id}");
        assert!(id.bytes().all(|byte| !byte.is_ascii_lowercase()), "{id}");
    }
    let index = index_docx(&output.bytes, "order.docx", ArchiveLimits::default()).unwrap();
    assert!(index.duplicate_para_ids().is_empty());
    let texts: Vec<_> = index.paragraphs.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Team",
            "Name Ada",
            "Card Ada",
            "Box Ada",
            "Name Grace",
            "Card Grace",
            "Box Grace",
            "Name Linus",
            "Card Linus",
            "Box Linus",
            "End"
        ]
    );
    for paragraph in &index.paragraphs {
        let para_id = paragraph.para_id.unwrap();
        let word = paragraph.text.split(' ').next().unwrap();
        let target = EditTarget::ParaId {
            para_id,
            expect_text_sha256: Sha256Digest::of(paragraph.text.as_bytes()),
        };
        let edited = edit_docx_text(
            &output.bytes,
            "order.docx",
            &TextEdit::new(target, word, "Edited"),
            ArchiveLimits::default(),
        )
        .unwrap_or_else(|error| panic!("{para_id:08X}: {error}"));
        assert_eq!(edited.receipt.changes.len(), 1, "{para_id:08X}");
    }
}
