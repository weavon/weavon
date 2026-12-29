//! The score of a predicted formula against the correct formula.

mod common;

use common::{content, latex, words};
use weavon_accessible_math::equiv::{CONTROLS, Expectation, ScoreTree, score};

#[test]
fn every_control_gets_its_verdict() {
    for control in CONTROLS {
        let score = score(control.predicted, control.gold).unwrap();
        let is_equal = control.expectation == Expectation::Equal;
        assert_eq!(score.exact, is_equal, "{}", control.name);
        if is_equal {
            assert_eq!(score.token_f1, 1.0, "{}", control.name);
        }
    }
}

#[test]
fn the_score_is_the_score_of_the_reference_scorer() {
    let golden = include_str!("data/score_golden.tsv");
    assert_eq!(golden.lines().count(), 400);
    for line in golden.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [
            predicted,
            gold,
            verdict,
            token_f1,
            predicted_tree,
            gold_tree,
        ] = fields[..]
        else {
            panic!("a record has {} fields", fields.len());
        };
        let score = score(predicted, gold).unwrap();
        let show = |source: &str| ScoreTree::parse(source).unwrap().to_string();
        assert_eq!(show(predicted), predicted_tree, "{predicted}");
        assert_eq!(show(gold), gold_tree, "{gold}");
        assert_eq!(score.exact, verdict == "equal", "{line}");
        assert_eq!(format!("{:.6}", score.token_f1), token_f1, "{line}");
    }
}

#[test]
fn an_error_changes_the_tree_the_score_and_the_words() {
    let errors = [
        ("dropped exponent", "x^2+1", "x+1"),
        (
            "swapped numerator and denominator",
            r"\frac{a}{b+1}",
            r"\frac{b+1}{a}",
        ),
        ("wrong sign", "a+b", "a-b"),
        ("missing subscript", "x_i=0", "x=0"),
        ("dropped root", r"\sqrt{x+1}", "x+1"),
        (
            "altered matrix cell",
            r"\begin{pmatrix}1&0\\0&1\end{pmatrix}",
            r"\begin{pmatrix}1&0\\0&7\end{pmatrix}",
        ),
        ("dropped limit", r"\sum_{i=1}^n a_i", r"\sum_{i=1} a_i"),
    ];
    for (name, gold, predicted) in errors {
        let (gold, predicted) = (latex(gold), latex(predicted));
        assert_ne!(predicted, gold, "{name}");
        let score = score(&predicted.to_mathml(), &gold.to_mathml()).unwrap();
        assert!(!score.exact, "{name}");
        assert_ne!(words(&predicted), words(&gold), "{name}");
    }
}

#[test]
fn the_token_score_counts_shared_tokens() {
    let predicted = "<math><mi>x</mi><mo>+</mo><mi>z</mi></math>";
    let gold = "<math><mi>x</mi><mo>+</mo><mi>y</mi><mn>1</mn></math>";
    let score = score(predicted, gold).unwrap();
    assert!((score.token_f1 - 4.0 / 7.0).abs() < 1e-12);
}

#[test]
fn the_canonical_form_is_stricter_than_the_score() {
    let pairs = [
        (r"\frac{n}{k}", r"{n \atop k}"),
        (r"\boxed{x}", r"\cancel{x}"),
        (r"\epsilon", r"\varepsilon"),
    ];
    for (left, right) in pairs {
        let (left, right) = (latex(left), latex(right));
        assert!(score(&left.to_mathml(), &right.to_mathml()).unwrap().exact);
        assert_ne!(left, right, "{}", content(&left));
    }
}

#[test]
fn a_source_that_is_not_xml_is_an_error() {
    let gold = "<math><mi>x</mi></math>";
    for source in ["", "<math><mi>x</math>", "<math", "<!DOCTYPE math><math/>"] {
        assert!(score(source, gold).is_err(), "{source}");
        assert!(score(gold, source).is_err(), "{source}");
    }
}
