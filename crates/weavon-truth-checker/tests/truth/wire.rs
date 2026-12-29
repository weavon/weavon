//! The JSON that the checker writes.

use weavon_truth_checker::{Document, InputError, Place, Revision, check};

use crate::support::{CENSUS, document, graph, read};

fn count(json: &str, part: &str) -> usize {
    json.matches(part).count()
}

/// The JSON object that starts at the id `id`.
fn object<'j>(json: &'j str, id: &str) -> &'j str {
    let start = json.find(&format!("\"id\": \"{id}\"")).unwrap();
    let start = json[..start].rfind('{').unwrap();
    let mut depth = 0;
    for (offset, byte) in json[start..].bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &json[start..=start + offset];
        }
    }
    panic!("{id} does not end");
}

const WRONG_TOTAL: &str = "
table | 3 | 2
title | Sales (Millions of dollars)
head | Region | 2024 | 2025 | 2026 | Percent change
row | North | 1,204 | 1,310 | 1,422 | 8.5
row | South | 2,417 | 2,290 | 2,312 | 1.0
row | Total | 3,621 | 3,600 | 3,744 | 4.0
";

#[test]
fn a_discrepancy_has_its_exact_residual_and_its_sources() {
    let json = graph(WRONG_TOTAL).to_json();
    assert_eq!(count(&json, r#""schema": "weavon.number_graph""#), 1);
    assert_eq!(count(&json, r#""schema_version": "1.0""#), 1);
    assert_eq!(count(&json, r#""finding_kind": "discrepancy""#), 1);
    assert_eq!(count(&json, r#""status": "candidate""#), 2);
    let total = object(&json, "t0.r2.c3");
    for part in [
        r#""raw_text": "3,744""#,
        r#""amount_i128": "3744""#,
        r#""scale_pow10": 6"#,
    ] {
        assert!(total.contains(part), "{total}");
    }
    let finding = &json[json.find(r#""findings": "#).unwrap()..];
    assert!(finding.contains("report.pdf#p3/b2"), "{finding}");
    assert!(finding.contains(r#""severity": "error""#), "{finding}");
}

#[test]
fn a_percent_column_is_a_refused_relation_with_no_finding() {
    let json = graph(WRONG_TOTAL).to_json();
    assert_eq!(
        count(&json, r#""refusal_reason": "non_additive_column""#),
        1
    );
    assert_eq!(count(&json, r#""finding_kind""#), 1);
}

#[test]
fn text_is_escaped() {
    let json = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2025 | 2026
row | \"North\" \\ \u{1}é | 1,204 | 1,310
row | South | 2,417 | 2,290
row | Total | 3,621 | 3,600
",
    )
    .to_json();
    assert!(json.contains(r#"\"North\" \\ \u0001é"#), "{json}");
}

#[test]
fn the_same_document_gives_the_same_json() {
    let once = check(&read(CENSUS)).unwrap().to_json();
    assert_eq!(once, check(&read(CENSUS)).unwrap().to_json());
    assert_eq!(count(&once, r#""finding_kind": "discrepancy""#), 0);
}

#[test]
fn a_document_with_no_numbers_is_valid() {
    let empty = Document {
        revision: Revision::new("empty.pdf", &"a".repeat(64), "1").unwrap(),
        tables: Vec::new(),
        passages: Vec::new(),
    };
    let json = check(&empty).unwrap().to_json();
    assert!(json.contains(r#""quantities": [],"#));
}

#[test]
fn a_header_with_no_rows_is_valid() {
    let graph = check(&document("table | 1 | 1\nhead | Region | 2026")).unwrap();
    assert_eq!(graph.quantities().len(), 0);
}

#[test]
fn a_bad_digest_or_place_is_refused() {
    let digest = Revision::new("a.pdf", "abc", "1");
    assert!(matches!(digest, Err(InputError::Digest(_))), "{digest:?}");
    assert!(Place::block(0, 1).is_err());
    assert!(Place::sheet("Sheet1", 0, 1).is_err());
}
