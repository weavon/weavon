//! Real rules on real CFR sections give the text that the eCFR has.

mod common;

use common::regulatory::{AFTER_THE_PARAGRAPH, RULES};
use common::{outline, text_of};

/// The Federal Register and the eCFR put different spaces around dashes.
fn without_spaces(text: &str) -> String {
    text.split_whitespace().collect()
}

#[test]
fn each_rule_gives_the_text_of_the_ecfr() {
    for rule in &RULES {
        let result = rule.run(true);
        let text = text_of(&result);
        assert_eq!(
            without_spaces(text),
            without_spaces(rule.after),
            "{}",
            rule.section
        );
        assert_eq!(
            text.lines().count(),
            rule.after.lines().count(),
            "{}",
            rule.section
        );
    }
}

#[test]
fn a_citation_after_the_last_paragraph_is_a_question() {
    let rule = RULES
        .iter()
        .find(|rule| rule.section == "38-cfr-3.402")
        .unwrap();
    let asked = outline(&rule.run(false));
    let after_the_citation = "3.402(d) after 3.402(c), with the uncertain text at its end";
    assert_eq!(
        asked,
        [format!("ask {after_the_citation}, {AFTER_THE_PARAGRAPH}")]
    );
}
