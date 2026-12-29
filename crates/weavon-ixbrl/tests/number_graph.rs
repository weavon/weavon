//! Checks the `weavon.number_graph` JSON.

mod common;

use common::{counts, fact, link, page, with_graph};
use weavon_ixbrl::{Calculations, Document, Filing, NumberGraph};

/// The values of a key, one for each line that has it.
fn values<'a>(json: &'a str, key: &str) -> Vec<&'a str> {
    let key = format!("\"{key}\": ");
    json.lines()
        .filter_map(|line| line.trim().strip_prefix(&key))
        .map(|value| value.trim_end_matches(','))
        .collect()
}

#[test]
fn writes_the_whole_graph_of_a_small_filing() {
    let page = include_str!("data/small.htm");
    let linkbase = include_str!("data/small_cal.xml");
    let filing =
        Filing::read(&[Document::new("small.htm", page.as_bytes()).expect("valid filing fixture")])
            .expect("valid filing fixture");
    let documents =
        [Document::new("small_cal.xml", linkbase.as_bytes()).expect("valid filing fixture")];
    let calculations = Calculations::read(&documents).expect("valid filing fixture");
    let graph = NumberGraph::check(&filing, &calculations).expect("valid filing fixture");
    common::export(&graph);
    assert_eq!(graph.to_json(), include_str!("data/small.json"));
}

#[test]
fn escapes_text_from_the_document() {
    // The unit words of this format can hold each character.
    let attributes = r#"contextRef="y25" unitRef="usd" decimals="0" format="ixt:numunitdecimal""#;
    let body = fact("A", attributes, "3 \"\\&#x85;\u{1F600}\" 05");
    with_graph(&page(&body), &[], |graph| {
        assert!(graph.filing().facts()[0].reading.is_ok());
        let json = graph.to_json();
        let expected = "\"3 \\\"\\\\\\u0085\u{1F600}\\\" 05\"";
        assert_eq!(values(&json, "raw_text"), [expected]);
    });
}

#[test]
fn the_displayed_rounding_is_never_finer_than_the_declared_accuracy() {
    for (scale, decimals, shown, header) in [
        ("6", "-6", "0", "6"),
        ("6", "-5", "1", "6"),
        ("0", "2", "2", "0"),
        ("-2", "4", "2", "-2"),
        ("6", "-9", "0", "9"),
        ("40", "-6", "24", "30"),
        ("40", "-30", "0", "30"),
        ("-29", "29", "0", "-29"),
        ("20", "29", "30", "1"),
    ] {
        let attributes =
            format!(r#"contextRef="y25" unitRef="usd" scale="{scale}" decimals="{decimals}""#);
        let body = ["Total", "A", "B"]
            .map(|concept| fact(concept, &attributes, "0"))
            .concat();
        let links = [link("R", &[("Total", "A", "1"), ("Total", "B", "1")])];
        with_graph(&page(&body), &links, |graph| {
            assert_eq!(counts(graph), [1, 0, 0], "{scale} {decimals}");
            let json = graph.to_json();
            let written = (
                values(&json, "shown_decimals")[0],
                values(&json, "header_scale_pow10")[0],
            );
            assert_eq!(written, (shown, header), "{scale} {decimals}");
        });
    }
}

#[test]
fn an_accuracy_outside_the_range_of_the_format_makes_no_claim() {
    for decimals in ["-31", "30", "2147483647", "-2147483648"] {
        let attributes = format!(r#"contextRef="y25" unitRef="usd" decimals="{decimals}""#);
        let body = fact("Total", &attributes, "0") + &fact("A", &attributes, "0");
        with_graph(
            &page(&body),
            &[link("R", &[("Total", "A", "1")])],
            |graph| {
                assert_eq!(counts(graph), [0, 0, 1], "{decimals}");
            },
        );
    }
}

#[test]
fn a_blank_fact_with_a_long_concept_fits_the_evidence_limit() {
    let concept = "α".repeat(600);
    let blank = r#"contextRef="y25" unitRef="usd" decimals="INF" format="ixt4:fixed-zero""#;
    let body = fact(&concept, blank, "")
        + &fact("A", r#"contextRef="y25" unitRef="usd" decimals="INF""#, "1");
    with_graph(
        &page(&body),
        &[link("R", &[(&concept, "A", "1")])],
        |graph| {
            assert_eq!(counts(graph), [0, 1, 0]);
            let json = graph.to_json();
            assert_eq!(
                values(&json, "quote_excerpt")[0]
                    .trim_matches('"')
                    .chars()
                    .count(),
                512
            );
        },
    );
}

#[test]
fn distinct_locators_for_the_same_fact_cannot_prove_a_sum() {
    let body = common::millions("Total", "20") + &common::millions("A", "10");
    let links = link("R", &[("Total", "A", "1"), ("Total", "B", "1")])
        .replace("ex-2025.xsd#ex_B", "other.xsd#ex_A");
    with_graph(&page(&body), &[links], |graph| {
        assert_eq!(counts(graph), [0, 0, 1]);
    });
}
