//! Numbers in sentences, compared with the table that they quote.

use weavon_truth_checker::{
    FindingKind, Fixed, NumberGraph, RelationKind, RelationStatus, Severity, Silence, check,
};

use crate::support::{CENSUS, document, messages, read};

const TABLE: &str = "
table | 1 | 1
title | Segment results (Millions of dollars)
head | Segment | FY2025 | FY2026 | Percent change
row | Cloud services | 1,204 | 1,310 | 8.8
row | Hardware | 2,417 | 2,290 | -5.3
row | Total revenue | 3,621 | 3,600 | -0.6
";

fn with_text(sentence: &str) -> NumberGraph {
    let document = document(&format!("{TABLE}prose | 2 | 1 | {sentence}"));
    check(&document).unwrap()
}

fn matches(graph: &NumberGraph) -> usize {
    graph
        .relations()
        .iter()
        .filter(|relation| {
            relation.kind == RelationKind::Identity && relation.status == RelationStatus::Proven
        })
        .count()
}

fn silences(graph: &NumberGraph) -> Vec<Silence> {
    graph
        .findings()
        .iter()
        .filter_map(|finding| match finding.kind {
            FindingKind::Abstained(silence) => Some(silence),
            FindingKind::Discrepancy { .. } => None,
        })
        .collect()
}

#[test]
fn a_number_in_the_precision_of_the_sentence_matches() {
    for sentence in [
        "Total revenue was $3.6 billion in FY2026.",
        "Total revenue was $3,600 million in FY2026.",
        "Total revenue was $3.62 billion in FY2025.",
        "Cloud services revenue was $1.3 billion in FY2026.",
    ] {
        let graph = with_text(sentence);
        assert_eq!(messages(&graph), Vec::<&str>::new(), "{sentence}");
        assert_eq!(matches(&graph), 1, "{sentence}");
    }
}

#[test]
fn a_number_that_the_cell_contradicts_is_an_error() {
    for (sentence, residual) in [
        ("Total revenue was $3.9 billion in FY2026.", "300,000,000"),
        ("Total revenue was $3,610 million in FY2026.", "10,000,000"),
        ("Hardware was $2.9 billion in FY2026.", "610,000,000"),
    ] {
        let graph = with_text(sentence);
        let found: Vec<_> = graph.discrepancies().collect();
        assert_eq!(found.len(), 1, "{sentence}");
        let FindingKind::Discrepancy {
            severity, delta, ..
        } = &found[0].kind
        else {
            panic!("{:?}", found[0]);
        };
        assert_eq!(*severity, Severity::Error);
        let digits: i128 = residual.replace(',', "").parse().unwrap();
        assert_eq!(*delta, Fixed::new(digits, 0));
        assert_eq!(found[0].quote, sentence);
    }
}

#[test]
fn a_sentence_that_explains_the_difference_is_not_an_error() {
    for (sentence, reason) in [
        (
            "Total revenue was approximately $3.9 billion in FY2026.",
            Silence::AmbiguousQualifier,
        ),
        (
            "Total revenue excluding fees was $3.4 billion in FY2026.",
            Silence::AmbiguousQualifier,
        ),
        (
            "Total revenue, as restated, was $3.9 billion in FY2026.",
            Silence::RestatedPeriod,
        ),
    ] {
        let graph = with_text(sentence);
        assert_eq!(messages(&graph), Vec::<&str>::new(), "{sentence}");
        assert_eq!(silences(&graph), [reason], "{sentence}");
    }
}

#[test]
fn a_footnote_on_the_row_can_explain_the_difference() {
    let table = TABLE.replace("Total revenue", "Total revenue1");
    let lines = format!(
        "{table}note | 1 | Includes discontinued operations.\n\
         prose | 2 | 1 | Total revenue was $3.4 billion in FY2026."
    );
    let graph = check(&document(&lines)).unwrap();
    assert_eq!(messages(&graph), Vec::<&str>::new());
    assert_eq!(silences(&graph), [Silence::AmbiguousQualifier]);
}

#[test]
fn percentage_points_do_not_contradict_a_percent_change() {
    let graph = with_text("Hardware fell 1.2 percentage points in FY2026.");
    assert_eq!(messages(&graph), Vec::<&str>::new());
}

#[test]
fn a_sentence_that_does_not_name_one_cell_is_not_judged() {
    for sentence in [
        "Total revenue was $9.9 billion.",
        "Total revenue was $9.9 billion in FY2019.",
        "Cloud services and Hardware were $9.9 billion in FY2026.",
        "The market was $9.9 billion in FY2026.",
        "Total revenue was $3.6 billion in FY2026, and the market was $9.9 billion.",
    ] {
        let graph = with_text(sentence);
        assert_eq!(messages(&graph), Vec::<&str>::new(), "{sentence}");
    }
}

#[test]
fn a_label_on_two_different_rows_names_no_cell() {
    let lines = format!(
        "{TABLE}row | Total revenue | 5,000 | 5,100 | 2.0\n\
         prose | 2 | 1 | Total revenue was $9.9 billion in FY2026."
    );
    let graph = check(&document(&lines)).unwrap();
    assert_eq!(messages(&graph), Vec::<&str>::new());
}

#[test]
fn the_text_of_the_census_release_agrees_with_its_tables() {
    let graph = check(&read(CENSUS)).unwrap();
    assert_eq!(messages(&graph), Vec::<&str>::new());
    assert!(matches(&graph) >= 5, "{}", matches(&graph));
}

#[test]
fn a_month_does_not_link_housing_starts_or_completions_to_permits() {
    let table = "
table | 1 | 1
title | New Privately-Owned Housing Units Authorized in Permit-Issuing Places (Seasonally Adjusted)
head | Period | Units in thousands
row | November | 1,414
";
    for sentence in [
        "Privately-owned housing starts in November were at a seasonally adjusted annual rate of 1,191,000.",
        "Privately-owned housing completions in November were at a seasonally adjusted annual rate of 1,109,000.",
        "Housing starts in November were 1,191,000.",
    ] {
        let graph = check(&document(&format!("{table}prose | 2 | 1 | {sentence}"))).unwrap();
        assert!(graph.relations().is_empty(), "{sentence}");
    }
    let named = table.replace("November |", "Housing starts in November |");
    let graph = check(&document(&format!(
        "{named}prose | 2 | 1 | Housing starts in November were 1,191,000."
    )))
    .unwrap();
    assert_eq!(graph.discrepancies().count(), 1);
}
