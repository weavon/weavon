pub mod common;
#[path = "common/contract.rs"]
pub mod contract;
use common::*;
use contract::*;
use weavon_base::{BudgetError, Fuel};
use weavon_smt::{
    Answer, Stop, analyze,
    proof_bridge::{ContextId, norm::replay},
    solve,
};

fn trigger_pairs(n: usize) -> Contract {
    let mut room = Contract::new().var("vip", "Bool").var("x", "Int");
    for i in 0..n {
        for (op, kind, guard) in [
            (
                DUTY,
                "obligation",
                r#","guards":[{"lhs":"vip","negated":false,"rhs_literal":"true"}]"#,
            ),
            (BAN, "prohibition", ""),
        ] {
            let body = format!(
                r#""expr_kind":"modality_atom","actor":"Buyer","action":"act{i}","deontic_op":"{op}"{guard}"#
            );
            room = room.row(
                &format!("cl_{kind}{i:02}"),
                kind,
                "deontic_modality",
                op,
                &body,
            );
        }
    }
    room.ends = vec![r#"{"var":"vip","bool_val":true}"#.into()];
    room
}

#[test]
fn unprovable_pairs_do_not_hide_a_clash() {
    for n in [12, 16] {
        let mut room = trigger_pairs(n)
            .limit("cl_x", &[("x", 1)], 0, false)
            .limit("cl_y", &[("x", -1)], -1, false)
            .room();
        let f = &mut fuel();
        let case = room.decode(f).unwrap();
        let start = f.steps_left();
        let answer = solve(&case, ContextId(0), f);
        let Ok(Answer::Clash { bundle, .. }) = answer else {
            panic!("{answer:?}");
        };
        println!("pairs={n} clash steps={}", start - f.steps_left());
        replay(&case, &bundle, &mut room, f).unwrap();
    }
}

#[test]
fn unprovable_pairs_keep_the_other_contexts() {
    let mut r = trigger_pairs(12).room();
    let all = format!(r#""active":{}"#, r.inventory);
    let ctx = r.policy.strip_prefix(r#"{"contexts":["#).unwrap();
    let ctx = ctx.strip_suffix("]}").unwrap();
    let other = ctx
        .replace("default", "other")
        .replace(&all, r#""active":["cl_obligation00"]"#);
    r.policy = format!(r#"{{"contexts":[{ctx},{other}]}}"#);
    let f = &mut fuel();
    let case = r.decode(f).unwrap();
    let start = f.steps_left();
    let analysis = analyze(&case, f).unwrap();
    println!("two contexts steps={}", start - f.steps_left());
    assert!(analysis.graph.is_none());
    assert!(
        matches!(
            &analysis.answers[..],
            [
                Answer::Unknown {
                    cause: Stop::NoReplay,
                    ..
                },
                Answer::Sat { .. }
            ]
        ),
        "{analysis:?}"
    );
    let mut short = Fuel::new(BYTES, 100_000, 96);
    assert!(matches!(
        analyze(&case, &mut short),
        Err(Stop::Budget(BudgetError::StepsExhausted))
    ));
}

#[test]
fn an_undecided_strip_ends_in_unknown() {
    let real = r#""expr_kind":"linear_ineq","terms":[{"var":"w","coeff":{"num":"1","den":"1"}}],"rhs":{"num":"1","den":"1"},"strict":false"#;
    let mut room = Contract::new()
        .var("u", "Int")
        .var("v", "Int")
        .var("y", "Int")
        .var("w", "Real")
        .limit("cl_c", &[("u", -1), ("v", -1)], -1, true)
        .limit("cl_d", &[("u", 2), ("v", 2)], 3, true)
        .row("cl_r", "numeric_limit", "QF_LRA", "factual", real);
    for i in 0..6 {
        room = room.limit(&format!("cl_z{i}"), &[("y", 1)], i + 1, false);
    }
    check_split_depth("strip", room);
}

#[test]
fn a_deep_split_search_ends_in_unknown() {
    let mut room = Contract::new()
        .var("x", "Int")
        .var("y", "Int")
        .var("z", "Int");
    for (i, (terms, rhs)) in [
        (vec![("x", 3), ("y", -3), ("z", 3)], 4),
        (vec![("x", 2), ("y", -2), ("z", -3)], -2),
        (vec![("x", -2), ("z", 2)], 3),
        (vec![("x", 1), ("y", 2)], -2),
    ]
    .into_iter()
    .enumerate()
    {
        room = room.limit(&format!("cl_{i}"), &terms, rhs, false);
    }
    check_split_depth("split", room);
}

fn check_split_depth(name: &str, room: Contract) {
    let f = &mut fuel();
    let case = room.room().decode(f).unwrap();
    let start = f.steps_left();
    let answer = solve(&case, ContextId(0), f);
    println!("{name} steps={}", start - f.steps_left());
    assert_eq!(
        answer,
        Ok(Answer::Unknown {
            context: ContextId(0),
            cause: Stop::SplitDepth,
        })
    );
    for (bytes, steps, cause) in [
        (BYTES, 100_000, BudgetError::StepsExhausted),
        (100_000, STEPS, BudgetError::BytesExhausted),
    ] {
        let mut short = Fuel::new(bytes, steps, 96);
        assert_eq!(
            solve(&case, ContextId(0), &mut short),
            Err(Stop::Budget(cause))
        );
    }
}
