//! Running headers and footers repeat in a margin band. A heading or a body
//! paragraph at the top of each page is not running text, even when only
//! its number changes from page to page.

use weavon_pages::{MarkedContentSpan, Page};
use weavon_understand::{BlockKind, PageUnderstanding, UnderstandOptions, understand_page};

use crate::common::{SERIF, SERIF_BOLD, block_text, context, lines, page, summary_of, text};

fn understand_all(pages: &[Page]) -> Vec<PageUnderstanding> {
    let summary = summary_of(pages.iter().cloned());
    let mut options = UnderstandOptions::default();
    options.keep_headers_footers = true;
    pages
        .iter()
        .map(|page| understand_page(page, Some(&summary), &options, &context()).unwrap())
        .collect()
}

fn kinds_of(pages: &[PageUnderstanding], text: impl Fn(u32) -> String) -> Vec<BlockKind> {
    pages
        .iter()
        .map(|understood| {
            let wanted = text(understood.page.get());
            let block = understood
                .blocks
                .iter()
                .find(|block| block_text(&block.block) == wanted);
            block
                .unwrap_or_else(|| panic!("no block {wanted:?}"))
                .source
                .kind
        })
        .collect()
}

fn body(page: &mut Page, number: u32) {
    lines(
        page,
        72.0,
        150.0,
        &[
            &format!("The body text of page {number} goes on in ten point type"),
            "and has the same shape on each page of the document.",
        ],
    );
}

#[test]
fn large_chapter_headings_at_the_top_of_each_page_stay_headings() {
    let pages: Vec<Page> = (1..=4)
        .map(|number| {
            let mut page = page(number);
            text(
                &mut page,
                SERIF_BOLD,
                24.0,
                72.0,
                90.0,
                &format!("Chapter {number}"),
            );
            body(&mut page, number);
            page
        })
        .collect();

    let understood = understand_all(&pages);

    let kinds = kinds_of(&understood, |number| format!("Chapter {number}"));
    assert!(
        kinds
            .iter()
            .all(|kind| matches!(kind, BlockKind::Heading { .. })),
        "{kinds:?}"
    );
}

#[test]
fn three_thousand_numbered_sections_stay_headings_and_the_running_text_stays_furniture() {
    let pages: Vec<Page> = (1..=3000)
        .map(|number| {
            let mut page = page(number);
            text(&mut page, SERIF, 9.0, 72.0, 30.0, "Quarterly Report");
            text(
                &mut page,
                SERIF,
                14.0,
                72.0,
                80.0,
                &format!("Section {number}"),
            );
            body(&mut page, number);
            text(
                &mut page,
                SERIF,
                9.0,
                290.0,
                770.0,
                &format!("Page {number}"),
            );
            page
        })
        .collect();

    let understood = understand_all(&pages);

    let sections = kinds_of(&understood, |number| format!("Section {number}"));
    let headings = sections
        .iter()
        .filter(|kind| matches!(kind, BlockKind::Heading { .. }))
        .count();
    assert_eq!(headings, 3000);
    let titles = kinds_of(&understood, |_| "Quarterly Report".to_owned());
    assert!(titles.iter().all(|kind| *kind == BlockKind::RunningHeader));
    let numbers = kinds_of(&understood, |number| format!("Page {number}"));
    assert!(numbers.iter().all(|kind| *kind == BlockKind::RunningFooter));
}

#[test]
fn body_text_with_a_changing_number_in_the_header_band_is_not_running_text() {
    let pages: Vec<Page> = (1..=4)
        .map(|number| {
            let mut page = page(number);
            text(
                &mut page,
                SERIF,
                10.0,
                72.0,
                60.0,
                &format!("Section {number}"),
            );
            let paragraph = format!("The results of region {number} rose in the year.");
            text(&mut page, SERIF, 10.0, 72.0, 80.0, &paragraph);
            body(&mut page, number);
            page
        })
        .collect();

    let understood = understand_all(&pages);

    for wanted in [
        |number| format!("Section {number}"),
        |number| format!("The results of region {number} rose in the year."),
    ] {
        let kinds = kinds_of(&understood, wanted);
        assert!(
            !kinds
                .iter()
                .any(|kind| matches!(kind, BlockKind::RunningHeader | BlockKind::RunningFooter)),
            "{kinds:?}"
        );
    }
}

#[test]
fn a_stamp_in_an_artifact_sequence_is_furniture_and_not_a_heading() {
    let mut stamped = page(1);
    text(
        &mut stamped,
        SERIF_BOLD,
        14.0,
        200.0,
        110.0,
        "CONFIDENTIAL COPY",
    );
    stamped
        .marked_content
        .push(MarkedContentSpan::new("Artifact", 0..1));
    text(&mut stamped, SERIF_BOLD, 14.0, 72.0, 140.0, "Results");
    body(&mut stamped, 1);
    text(&mut stamped, SERIF, 9.0, 200.0, 700.0, "Printed copy");
    stamped
        .marked_content
        .push(MarkedContentSpan::new("Artifact", 4..9));

    let understood = &understand_all(std::slice::from_ref(&stamped))[0];

    let found: Vec<(BlockKind, String)> = understood
        .blocks
        .iter()
        .map(|block| (block.source.kind, block_text(&block.block)))
        .collect();
    assert_eq!(
        found[0],
        (BlockKind::RunningHeader, "CONFIDENTIAL COPY".to_owned())
    );
    assert!(matches!(found[1].0, BlockKind::Heading { .. }), "{found:?}");
    assert_eq!(found[1].1, "Results");
    assert_eq!(
        found.last().unwrap(),
        &(BlockKind::RunningFooter, "Printed copy".to_owned())
    );
    assert_eq!(found.len(), 4, "{found:?}");
}
