pub mod common;
#[path = "common/contract.rs"]
pub mod contract;
use common::*;
use contract::*;
use weavon_smt::{Answer, proof_bridge::*, solve};
impl Contract {
    fn answer(&self) -> String {
        let f = &mut fuel();
        let case = match self.room().decode(f) {
            Ok(case) => case,
            Err(e) => return format!("rejected room: {e:?}"),
        };
        match solve(&case, ContextId(0), f) {
            Ok(Answer::Clash { bundle, .. }) => {
                let finding = std::str::from_utf8(&bundle.finding).unwrap();
                let core = finding.split(r#""core_clause_ids":["#).nth(1).unwrap();
                format!("clash {}", core.split(']').next().unwrap().replace('"', ""))
            }
            Ok(Answer::Sat { .. }) => "sat".into(),
            Ok(Answer::Unknown { .. }) => "unknown".into(),
            other => format!("{other:?}"),
        }
    }
}
#[test]
fn m1_a_strip_does_not_hide_a_clash() {
    let room = pair()
        .var("u", "Int")
        .var("v", "Int")
        .limit("cl_c", &[("u", -1), ("v", -1)], -1, true)
        .limit("cl_d", &[("u", 2), ("v", 2)], 3, true);
    assert_eq!(room.answer(), "clash cl_a,cl_b");
}
#[test]
fn m1_two_door_facts_do_not_hide_a_clash() {
    let room = Contract::new()
        .var("x", "Enum")
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .fact("cl_c", r#""lhs":"x","rhs_literal":"Open","negated":false"#)
        .fact("cl_d", r#""lhs":"x","rhs_literal":"Shut","negated":false"#);
    assert_eq!(room.answer(), "clash cl_a,cl_b");
}
#[test]
fn m1_one_broken_clause_does_not_hide_a_clash() {
    let room = pair()
        .var("z", "Int")
        .limit("cl_c", &[("z", 1)], 0, false)
        .limit("cl_c", &[("z", -1)], -1, false);
    assert_eq!(room.answer(), "clash cl_a,cl_b");
}
#[test]
fn m2_unrelated_guards_fit_the_budget() {
    let mut room = pair();
    for i in 0..8 {
        let guard = format!(r#""lhs":"n{i}","rhs_literal":"5","negated":false"#);
        room = room
            .var(&format!("n{i}"), "Int")
            .norm(&format!("cl_g{i}"), "permitted", &guard);
    }
    assert_eq!(room.answer(), "clash cl_a,cl_b");
    let mut f = weavon_base::Fuel::new(BYTES, 1_000_000, 96);
    let case = room.room().decode(&mut f).unwrap();
    assert!(matches!(
        solve(&case, ContextId(0), &mut f),
        Ok(Answer::Clash { .. })
    ));
    println!(
        "eight guards decode and solve steps={}",
        1_000_000 - f.steps_left()
    );
}
#[test]
fn m3_no_finding_breaks_the_wire_rule() {
    let room = Contract::new()
        .var("d1", "Bool")
        .var("d5", "Bool")
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .norm("cl_b", DUTY, "")
        .on(0, 1)
        .on(1, 1)
        .on(2, 5);
    assert_eq!(room.answer(), "unknown");
}
#[test]
fn m4_a_ban_on_every_day_defeats_a_dated_duty() {
    let room = Contract::new()
        .var("d1", "Bool")
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .on(0, 1);
    assert_eq!(room.answer(), "clash cl_a,cl_b");
}
#[test]
fn m4_a_ban_on_one_day_leaves_an_undated_duty() {
    let room = Contract::new()
        .var("d1", "Bool")
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .on(1, 1);
    assert_eq!(room.answer(), "sat");
}
#[test]
fn m4_a_ban_on_every_day_forbids_a_recorded_act() {
    let room = Contract::new()
        .var("x", "Enum")
        .var("d1", "Bool")
        .norm(
            "cl_a",
            DUTY,
            r#""lhs":"x","rhs_literal":"Open","negated":false"#,
        )
        .norm("cl_b", BAN, "")
        .fact("cl_c", r#""lhs":"x","rhs_literal":"Shut","negated":false"#)
        .fact("cl_d", r#""lhs":"d1","rhs_literal":"true","negated":false"#)
        .on(0, 1);
    assert_eq!(room.answer(), "unknown");
}
#[test]
fn m5_equal_section_numbers_are_no_override() {
    let room = Contract::new()
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .amended();
    assert_eq!(room.answer(), "clash cl_a,cl_b");
}
#[test]
fn m5_equal_section_numbers_make_no_cycle() {
    let mut room = Contract::new()
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "")
        .amended();
    room.overrides = r#"{"override_id":"ovr_1","override_kind":"subject_to","source_clause_id":"cl_b","target_clause_ids":["cl_a"]}"#.into();
    assert_eq!(room.answer(), "sat");
}
#[test]
fn m6_a_plural_reference_is_valid() {
    let mut room = Contract::new()
        .var("x", "Int")
        .limit("cl_a", &[("x", 1)], 0, false);
    room.terms = r#"{"term_id":"term_1","canonical_term":"Notice","scope_kind":"document_wide","scope_node_id":"doc:base","definition_clause_id":"cl_a"}"#.into();
    room.references = r#"{"ref_id":"tref_1","clause_id":"cl_a","surface_text":"Notices","resolved_term_id":"term_1"}"#.into();
    assert_eq!(room.answer(), "sat");
}
#[test]
fn swap_each_target_state_is_checked() {
    let mut room = Contract::new()
        .var("vip", "Bool")
        .norm(
            "cl_a",
            DUTY,
            r#""lhs":"vip","rhs_literal":"true","negated":false"#,
        )
        .norm("cl_b", BAN, "");
    room.ends = [false, true]
        .map(|x| format!(r#"{{"var":"vip","bool_val":{x}}}"#))
        .to_vec();
    assert_eq!(room.answer(), "unknown");
    room.ends.reverse();
    assert_eq!(room.answer(), "unknown");
}
