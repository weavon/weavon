//! The JSON that each result gives.

mod common;

use std::fs;

use common::commercial::{consolidated, first, second, third};
use common::regulatory::RULES;
use common::{document, planted, quote, revise, run};
use weavon_current_engine::{Consolidation, Digest};

const TEXT: &str = "1. Fee. The \"fee\" is\t10 francs.\n(a) Pay it.\nEXHIBIT A\n1. Fee. None.\n";

fn emit(result: &Consolidation, name: &str) -> String {
    let json = result.resolutions()[0].to_json();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("wire-{name}.json"));
    fs::write(path, &json).unwrap();
    json
}

fn digest(text: &str) -> Digest {
    Digest::of(text.as_bytes())
}

#[test]
fn a_unique_edit_has_its_evidence_and_both_revisions() {
    let clause = "In Section 1(a), \"Pay\" is replaced with \"Send\".";
    let result = run(TEXT, vec![quote(clause, "Section 1(a)", "Pay", "Send")]);
    let base = digest(TEXT);
    let rule = digest(&format!("{clause}\n"));
    let revision = |name: &str, digest: Digest| {
        format!(
            "{{\"source_id\":\"{name}\",\"digest\":\"{digest}\",\"analysis\":{{\"segmentation_version\":\"legal-tree-1\"}}}}"
        )
    };
    let target = format!(
        "{{\"locator\":\"base.txt#b3\",\"revision\":{},\"expected_digest\":\"{}\"}}",
        revision("base.txt", base),
        digest("(a) Pay it.")
    );
    let source = format!(
        "{{\"locator\":\"amendment.txt#b1\",\"revision\":{},\"expected_digest\":\"{}\"}}",
        revision("amendment.txt", rule),
        digest(clause)
    );
    let quoted_clause = clause.replace('"', "\\\"");
    let expected = [
        "{\"schema\":\"weavon.resolution\",\"schema_version\":\"1.0\",\"outcome\":\"unique\",",
        "\"command\":\"current\",\"request_id\":\"quote\",",
        &format!("\"op\":{{\"op\":\"replace-text\",\"at\":{target},\"find\":\"Pay\",\"replace\":\"Send\"}},"),
        &format!("\"evidence\":[{{\"at\":{target},\"rule\":\"current.quoted_text\",\"quote_excerpt\":\"Pay\","),
        &format!("\"source_digest\":\"{base}\",\"note\":\"Replace the quoted text in 1(a).\"}},"),
        &format!("{{\"at\":{source},\"rule\":\"current.amendment_clause\",\"quote_excerpt\":\"{quoted_clause}\","),
        &format!("\"source_digest\":\"{rule}\",\"note\":\"The clause of amendment.txt.\"}}],"),
        &format!(
            "\"preconditions\":[{},{}]}}",
            revision("base.txt", base),
            revision("amendment.txt", rule)
        ),
    ]
    .concat();
    assert_eq!(emit(&result, "unique"), expected);
}

#[test]
fn a_question_has_one_edit_for_each_candidate() {
    let result = run(
        TEXT,
        vec![revise("Revise Section 1:", "Section 1", "1. Fee. Free.")],
    );
    let json = emit(&result, "ask");
    for part in [
        "\"outcome\":\"ask\"",
        "\"prompt\":\"Which place does the clause mean with section 1?\"",
        "\"ambiguity_code\":\"multiple_matches\"",
        "\"candidate_id\":\"1\",\"summary\":\"Revise 1\",\"op\":{\"op\":\"replace-block\"",
        "\"conflicts_with\":[\"exhibit-a/1\"]",
        "\"candidate_id\":\"exhibit-a/1\",\"summary\":\"Revise exhibit-a/1\"",
        "\"conflicts_with\":[\"1\"]",
    ] {
        assert!(json.contains(part), "{part} is not in {json}");
    }
    assert!(!json.contains("preconditions"));
}

#[test]
fn a_refusal_has_a_code_and_no_edit() {
    let clause = "In Section 1, \"e\" is replaced with \"f\".";
    let result = run(
        "1. Fee. A x e and an x e.\n",
        vec![quote(clause, "Section 1", "x e", "f")],
    );
    let json = emit(&result, "refused");
    assert!(json.contains("\"outcome\":\"refused\""), "{json}");
    assert!(
        json.contains("\"error_code\":\"E_SOURCE_MISSING\""),
        "{json}"
    );
    assert!(!json.contains("\"op\"") && !json.contains("null"), "{json}");
}

#[test]
fn control_characters_and_quotes_are_escaped() {
    let clause =
        "In Section 1 of the Agreement, \"The \"fee\" is\t10\" is replaced with \"A\\B\u{1}\".";
    let find = "The \"fee\" is\t10";
    let result = run(
        TEXT,
        vec![quote(
            clause,
            "Section 1 of the Agreement",
            find,
            "A\\B\u{1}",
        )],
    );
    let json = emit(&result, "escaped");
    assert!(
        json.contains("\"find\":\"The \\\"fee\\\" is\\t10\",\"replace\":\"A\\\\B\\u0001\""),
        "{json}"
    );
}

#[test]
fn an_edit_does_not_apply_to_a_different_revision() {
    let clause = "In Section 1(a), \"Pay\" is replaced with \"Send\".";
    let result = run(TEXT, vec![quote(clause, "Section 1(a)", "Pay", "Send")]);
    let weavon_current_engine::Outcome::Unique(edit) = &result.resolutions()[0].outcome else {
        panic!("{:?}", common::outline(&result));
    };
    let newer = document("base.txt", &TEXT.replace("10", "11"));
    let refusal = edit.op.apply(&newer).unwrap_err();
    assert_eq!(refusal.reason.error_code(), "E_ADDRESS_STALE");
}

#[test]
fn each_scenario_gives_one_line_of_json() {
    let mut results: Vec<Consolidation> = planted::all().into_iter().map(|c| c.result).collect();
    results.extend(
        RULES
            .iter()
            .flat_map(|rule| [rule.run(true), rule.run(false)]),
    );
    results.push(consolidated(&[first(), second(), third(Some("2.1"))]));
    results.push(consolidated(&[first(), second(), third(None)]));
    results.push(consolidated(&[first(), third(None)]));
    results.push(consolidated(&[second(), first()]));
    let lines: Vec<String> = results
        .iter()
        .flat_map(Consolidation::resolutions)
        .map(|resolution| resolution.to_json())
        .collect();
    for outcome in ["unique", "ask", "refused"] {
        let outcome = format!("\"outcome\":\"{outcome}\"");
        assert!(lines.iter().any(|line| line.contains(&outcome)));
    }
    assert!(lines.iter().all(|line| !line.contains('\n')));
    let path = concat!(env!("CARGO_TARGET_TMPDIR"), "/resolutions.jsonl");
    fs::write(path, lines.join("\n") + "\n").unwrap();
}
