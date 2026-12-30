pub mod common;
#[path = "common/contract.rs"]
pub mod contract;
use common::*;
use contract::*;
use std::io::{BufWriter, Write};
use weavon_smt::{Answer, Stop};

const PERMISSION: &str = "permitted";

#[test]
fn recorded_acts_and_mixed_windows() {
    let mut file = std::env::var_os("WEAVON_SMT_FUZZ_OUTPUT")
        .map(|path| BufWriter::new(std::fs::File::create_new(path).unwrap()));
    let mut seed = 0x47_1020_2612_u64;
    let mut draw = |n: u8| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n)) as u8
    };
    let mut counts = [0; 3];
    for i in 0..1024 {
        let mut contract = Contract::new().var("enabled", "Bool");
        for day in 1..=3 {
            contract = contract.var(&format!("d{day}"), "Bool");
        }
        let mut duties = Vec::new();
        let mut permissions = 0;
        let mut bans = 0;
        let enabled = draw(2) == 1;
        let first = 1 + draw(3);
        let total = 2 + draw(5);
        for j in 0..total {
            let op = [DUTY, BAN, PERMISSION][draw(3) as usize];
            let guarded = draw(3) == 0;
            let guard = if guarded {
                r#""lhs":"enabled","rhs_literal":"true","negated":false"#
            } else {
                ""
            };
            let clause = if j > 1 && draw(4) == 0 { 1 } else { j };
            contract = contract.norm(&format!("cl_{clause}"), op, guard);
            let days = if j == 1 || j > 1 && draw(3) == 0 {
                0b1111
            } else {
                let lo = if j == 0 { first } else { 1 + draw(3) };
                let hi = lo + draw(4 - lo);
                contract = contract.window(j.into(), lo, hi);
                (lo..=hi).fold(0, |mask, day| mask | (1 << (day - 1)))
            };
            if !guarded || enabled {
                match op {
                    DUTY => duties.push(days),
                    BAN => bans |= days,
                    _ => permissions |= days,
                }
            }
        }
        contract = contract
            .fact(
                "cl_record",
                &format!(r#""lhs":"d{first}","rhs_literal":"true","negated":false"#),
            )
            .fact(
                "cl_guard",
                &format!(r#""lhs":"enabled","rhs_literal":"{enabled}","negated":false"#),
            );
        let outside_windows = 1 << 3;
        let possible = (0..2 * outside_windows).any(|acts| {
            acts & (1 << (first - 1)) != 0
                && (acts | permissions) & bans == 0
                && duties.iter().all(|days| acts & days != 0)
        });
        let mut r = contract.room();
        let result = r.run(&mut fuel());
        match &result.answers[0] {
            Answer::Sat { .. } => {
                assert!(possible, "false Sat in room {i}");
                counts[0] += 1;
            }
            Answer::Clash { .. } => {
                assert!(!possible, "false Clash in room {i}");
                counts[1] += 1;
            }
            Answer::Unknown {
                cause: Stop::NoReplay | Stop::Singleton,
                ..
            } => {
                assert!(
                    !possible && result.graph.is_none(),
                    "unexpected nonclaim in room {i}"
                );
                counts[2] += 1;
                continue;
            }
            other => panic!("room {i}: {other:?}"),
        }
        let graph = result.graph.unwrap();
        if let Some(out) = &mut file {
            out.write_all(&graph).unwrap();
            out.write_all(b"\n").unwrap();
        }
    }
    if let Some(mut out) = file {
        out.flush().unwrap();
    }
    println!(
        "mixed windows sat={} replayed={} unknown={}",
        counts[0], counts[1], counts[2]
    );
    assert_eq!(counts[0], 336);
    assert!(counts[1] >= 517);
}

#[test]
fn deletion_failure_preserves_other_cores_and_contexts() {
    let bad = || {
        Contract::new()
            .var("d1", "Bool")
            .var("d5", "Bool")
            .norm("cl_x", DUTY, "")
            .norm("cl_y", BAN, "")
            .norm("cl_y", DUTY, "")
            .on(0, 1)
            .on(1, 1)
            .on(2, 5)
    };
    let mut r = bad().norm("cl_a", DUTY, "").norm("cl_b", BAN, "").room();
    assert!(matches!(
        r.run(&mut fuel()).answers[0],
        Answer::Clash { .. }
    ));
    let mut r = bad().room();
    let ctx = r
        .policy
        .strip_prefix(r#"{"contexts":["#)
        .unwrap()
        .strip_suffix("]}")
        .unwrap();
    let other = ctx
        .replace("default", "other")
        .replace(r#""active":["cl_x","cl_y"]"#, r#""active":["cl_x"]"#);
    r.policy = format!(r#"{{"contexts":[{ctx},{other}]}}"#);
    let a = r.run(&mut fuel());
    assert!(matches!(
        &*a.answers,
        [
            Answer::Unknown {
                cause: Stop::NoReplay,
                ..
            },
            Answer::Sat { .. }
        ]
    ));
    assert!(a.graph.is_none());
}
