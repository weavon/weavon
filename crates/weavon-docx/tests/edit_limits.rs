//! The limits of `weavon_docx::edit` on large or repeating input.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::collections::BTreeMap;

use edit_support::{Story, docx, paragraph};
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits};
use weavon_docx::edit::{
    DataProblem, DocxEditError, EditScope, EditTarget, FillOptions, TemplateValue, TextEdit,
    edit_docx_text, fill_docx_template,
};

type Data = BTreeMap<String, TemplateValue>;

fn fill(template: &[u8], data: &Data, limits: ArchiveLimits) -> Result<(), DocxEditError> {
    fill_docx_template(
        template,
        "order.docx",
        data,
        &FillOptions::default(),
        limits,
    )
    .map(|_| ())
}

fn large_text(bytes: usize) -> TemplateValue {
    TemplateValue::Text("v".repeat(bytes))
}

#[test]
fn many_tags_with_a_large_value_stop_at_the_entry_limit() {
    let tags = "{{x}}".repeat(2_000);
    let template = docx(&paragraph("00000001", &tags), &[]);
    let data = Data::from([("x".to_owned(), large_text(100_000))]);
    let limits = ArchiveLimits {
        max_entry: 1 << 20,
        ..ArchiveLimits::default()
    };
    let error = fill(&template, &data, limits).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::Archive(ArchiveError::EntryTooLarge { name, limit: 1_048_576 })
                if name.as_str() == "word/document.xml"
        ),
        "{error:?}"
    );
}

#[test]
fn nested_sections_that_repeat_without_end_stop_at_the_repeat_limit() {
    let body: String = (0..30)
        .map(|at| paragraph(&format!("{:08X}", at + 1), "{{#a}}"))
        .chain((0..30).map(|at| paragraph(&format!("{:08X}", at + 31), "{{/a}}")))
        .collect();
    let template = docx(&body, &[]);
    let two = TemplateValue::List(vec![Data::new(), Data::new()]);
    let data = Data::from([("a".to_owned(), two)]);
    let error = fill(&template, &data, ArchiveLimits::default()).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::TemplateData { key, problem: DataProblem::RepeatLimit, .. } if key == "a"
        ),
        "{error:?}"
    );
}

#[test]
fn the_filled_parts_share_the_total_limit() {
    let template = docx(
        &paragraph("00000001", "Body {{x}}"),
        &[Story::Header(&paragraph("00000002", "Head {{x}}"))],
    );
    let data = Data::from([("x".to_owned(), large_text(100_000))]);
    let limits = ArchiveLimits {
        max_total: 150_000,
        ..ArchiveLimits::default()
    };
    let error = fill(&template, &data, limits).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::Archive(ArchiveError::TotalTooLarge { limit: 150_000 })
        ),
        "{error:?}"
    );
    let limits = ArchiveLimits {
        max_total: 250_000,
        ..ArchiveLimits::default()
    };
    fill(&template, &data, limits).unwrap();
}

#[test]
fn the_check_before_publish_parses_within_the_limits_of_the_caller() {
    let body: String = (1..=400)
        .map(|at| paragraph(&format!("{at:08X}"), "Clause"))
        .collect();
    let source = docx(&body, &[]);
    let request = TextEdit::new(EditTarget::WholeDocument(EditScope::Body), "Clause", "Term")
        .with_replace_all(true);
    let edit = |max_total| {
        let limits = ArchiveLimits {
            max_total,
            ..ArchiveLimits::default()
        };
        edit_docx_text(&source, "deal.docx", &request, limits)
    };
    edit(ArchiveLimits::default().max_total).unwrap();
    let error = edit(200_000).unwrap_err();
    assert!(
        matches!(&error, DocxEditError::Verify { part: Some(part), .. } if part == "word/document.xml"),
        "{error:?}"
    );
}

fn body_edit(old: &str, new: &str) -> TextEdit {
    TextEdit::new(EditTarget::WholeDocument(EditScope::Body), old, new)
}

#[test]
fn emptying_many_runs_removes_each_run() {
    let runs = "<w:r><w:t>a</w:t></w:r>".repeat(5_000);
    let source = docx(
        &format!(r#"<w:p w14:paraId="00000001" w14:textId="77777777">{runs}</w:p>"#),
        &[],
    );
    let limits = ArchiveLimits::default();
    let request = body_edit("a", "").with_replace_all(true);
    let output = edit_docx_text(&source, "deal.docx", &request, limits).unwrap();
    let document = Archive::open(&output.bytes, limits)
        .unwrap()
        .read("word/document.xml")
        .unwrap()
        .unwrap();
    let document = String::from_utf8(document).unwrap();
    assert!(
        document.contains(r#"<w:p w14:paraId="00000001" w14:textId="77777777"></w:p>"#),
        "{document}"
    );
    assert!(!document.contains("<w:r>"), "{document}");
}

#[test]
fn a_large_new_text_stops_at_the_entry_limit() {
    let source = docx(&paragraph("00000001", "Clause"), &[]);
    let limits = ArchiveLimits {
        max_entry: 1_024,
        ..ArchiveLimits::default()
    };
    edit_docx_text(&source, "deal.docx", &body_edit("Clause", "Term"), limits).unwrap();
    let large = body_edit("Clause", &"&".repeat(1_000_000));
    let error = edit_docx_text(&source, "deal.docx", &large, limits).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::Archive(ArchiveError::EntryTooLarge { name, limit: 1_024 })
                if name.as_str() == "word/document.xml"
        ),
        "{error:?}"
    );
}

#[test]
fn a_paragraph_of_many_matches_is_refused_with_the_count() {
    let source = docx(&paragraph("00000001", &"a".repeat(1_000_000)), &[]);
    let error = edit_docx_text(
        &source,
        "deal.docx",
        &body_edit("a", "b"),
        ArchiveLimits::default(),
    )
    .unwrap_err();
    let DocxEditError::ManyMatches { count, candidates } = error else {
        panic!("expected many matches, got {error:?}");
    };
    assert_eq!(count, 1_000_000);
    let candidates: Vec<String> = candidates.iter().map(ToString::to_string).collect();
    assert_eq!(candidates, ["deal.docx#b1"]);
}
