//! The limits of `weavon_docx::edit` on large or repeating input.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod edit_support;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use edit_support::{Story, docx, paragraph};
use weavon_archive::zip::{ArchiveError, ArchiveLimits};
use weavon_docx::edit::{
    DataProblem, DocxEditError, EditScope, EditTarget, FillOptions, TemplateValue, TextEdit,
    edit_docx_text, fill_docx_template,
};

const FAST: Duration = Duration::from_secs(10);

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
    let start = Instant::now();
    let error = fill(&template, &data, limits).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::Archive(ArchiveError::EntryTooLarge { name, limit: 1_048_576 })
                if name.as_str() == "word/document.xml"
        ),
        "{error:?}"
    );
    assert!(start.elapsed() < FAST, "{:?}", start.elapsed());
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
    let start = Instant::now();
    let error = fill(&template, &data, ArchiveLimits::default()).unwrap_err();
    assert!(
        matches!(
            &error,
            DocxEditError::TemplateData { key, problem: DataProblem::RepeatLimit, .. } if key == "a"
        ),
        "{error:?}"
    );
    assert!(start.elapsed() < FAST, "{:?}", start.elapsed());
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
