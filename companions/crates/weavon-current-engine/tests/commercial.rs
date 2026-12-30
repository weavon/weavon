//! Three amendments of one agreement, where each one builds on the last.

mod common;

use common::commercial::{CONSOLIDATED, agreement, consolidated, first, second, third};
use common::{outline, refusal, text_of};
use weavon_current_engine::{Consolidation, Outcome};

#[test]
fn a_chain_of_three_gives_the_consolidated_agreement() {
    let result = consolidated(&[first(), second(), third(Some("2.1"))]);
    assert_eq!(text_of(&result), CONSOLIDATED);
    assert_eq!(outline(&result), ["unique"; 13]);
}

#[test]
fn a_section_number_that_the_body_and_an_exhibit_have_is_a_question() {
    let result = consolidated(&[first(), second(), third(None)]);
    let lines = outline(&result);
    assert_eq!(lines[..7], ["unique"; 7]);
    assert_eq!(lines[7], "ask 2.1, exhibit-b/2.1");
    assert!(
        lines[8..]
            .iter()
            .all(|line| line.starts_with("E_AMENDMENT_ORDER"))
    );
}

#[test]
fn an_amendment_that_is_not_there_stops_the_chain() {
    let result = consolidated(&[first(), third(Some("2.1"))]);
    let line = refusal(&result);
    assert!(line.starts_with("E_AMENDMENT_ORDER"), "{line}");
    assert!(line.contains("Amendment No. 2"), "{line}");
}

#[test]
fn a_blocked_chain_has_no_text() {
    let result = consolidated(&[second(), first(), third(Some("2.1"))]);
    let Consolidation::Blocked(resolutions) = &result else {
        panic!("the order is wrong");
    };
    let Outcome::Refused(refusal) = &resolutions[0].outcome else {
        panic!("{:?}", resolutions[0]);
    };
    assert_eq!(refusal.reason.error_code(), "E_AMENDMENT_ORDER");
    assert_eq!(agreement().document.text(), common::commercial::AGREEMENT);
}
