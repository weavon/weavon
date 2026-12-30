pub mod common;
#[path = "common/contract.rs"]
pub mod contract;
use common::{STEPS, fuel};
use contract::*;
use weavon_smt::{Answer, proof_bridge::ContextId, solve};

fn measure(room: Contract) -> usize {
    let mut f = fuel();
    let case = room.room().decode(&mut f).unwrap();
    let start = f.steps_left();
    assert!(matches!(
        solve(&case, ContextId(0), &mut f).unwrap(),
        Answer::Clash { .. }
    ));
    println!(
        "decode={} solve={} total={}",
        STEPS - start,
        start - f.steps_left(),
        STEPS - f.steps_left()
    );
    start - f.steps_left()
}

#[test]
fn unrelated_limits() {
    for n in [50, 100, 200] {
        let mut room = pair().var("y", "Int");
        for i in 0..n {
            room = room.limit(&format!("cl_z{i}"), &[("y", 1)], i + 1, false);
        }
        print!("limits {n} ");
        assert!(measure(room) < 500_000);
    }
}

#[test]
fn equality_chain() {
    for n in [30, 60] {
        let mut room = Contract::new();
        for i in 0..n {
            room = room.var(&format!("x{i}"), "Enum");
            let rhs = if i + 1 == n {
                r#""rhs_literal":"Open""#.into()
            } else {
                format!(r#""rhs_var":"x{}""#, i + 1)
            };
            room = room.fact(
                &format!("cl_e{i}"),
                &format!(r#""lhs":"x{i}",{rhs},"negated":false"#),
            );
        }
        room = room
            .norm(
                "cl_a",
                DUTY,
                r#""lhs":"x0","rhs_literal":"Open","negated":false"#,
            )
            .norm("cl_b", BAN, "");
        print!("chain {n} ");
        assert!(measure(room) < 15_000_000);
    }
}

#[test]
fn modal_clash_ignores_unrelated_limits() {
    let mut room = Contract::new()
        .var("y", "Int")
        .norm("cl_a", DUTY, "")
        .norm("cl_b", BAN, "");
    for i in 0..200 {
        room = room.limit(&format!("cl_z{i}"), &[("y", 1)], i + 1, false);
    }
    assert!(measure(room) < 500_000);
}

#[test]
fn learned_clause_ignores_unrelated_guards() {
    let mut room = Contract::new()
        .var("x", "Int")
        .limit("cl_lo", &[("x", -1)], 0, false)
        .limit("cl_hi", &[("x", 1)], 0, false)
        .norm(
            "cl_first",
            "permitted",
            r#""lhs":"x","rhs_literal":"0","negated":false"#,
        );
    for i in 0..8 {
        let guard = format!(r#""lhs":"n{i}","rhs_literal":"5","negated":false"#);
        room = room
            .var(&format!("n{i}"), "Int")
            .norm(&format!("cl_g{i}"), "permitted", &guard);
    }
    let mut f = weavon_base::Fuel::new(common::BYTES, 1_000_000, 96);
    let mut r = room.room();
    let a = r.run(&mut f);
    assert!(matches!(a.answers[0], Answer::Sat { .. }));
    println!("guarded model steps={}", 1_000_000 - f.steps_left());
}
