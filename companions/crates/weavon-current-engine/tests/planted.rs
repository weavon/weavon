//! The kill test plants 20 faults in real CFR sections. Each one must be
//! refused with its own code, and the text must not change.

mod common;

use weavon_current_engine::{Consolidation, Outcome};

#[test]
fn each_planted_fault_is_refused_with_its_own_code() {
    let cases = common::planted::all();
    assert_eq!(cases.len(), 20);
    for case in &cases {
        let Consolidation::Blocked(resolutions) = &case.result else {
            panic!("{} changed the text", case.id);
        };
        let [resolution] = &resolutions[..] else {
            panic!("{} has {} resolutions", case.id, resolutions.len());
        };
        let Outcome::Refused(refusal) = &resolution.outcome else {
            panic!("{} is {:?}", case.id, resolution.outcome);
        };
        assert_eq!(refusal.reason, case.expected, "{}: {refusal}", case.id);
        assert_eq!(resolution.request_id, case.id);
    }
}

#[test]
fn a_duplicate_quote_names_the_block_that_has_both() {
    for case in common::planted::all().iter().take(5) {
        let Outcome::Refused(refusal) = &case.result.resolutions()[0].outcome else {
            panic!("{}", case.id);
        };
        let at = refusal.related[0].find_in(&case.baseline.document).unwrap();
        assert!(
            at.address().to_string().ends_with("(a)"),
            "{}",
            at.address()
        );
        assert!(refusal.message.contains("occurs 2 times"), "{refusal}");
    }
}
