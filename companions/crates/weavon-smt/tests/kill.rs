mod common;
use common::*;
use std::{collections::BTreeSet, time::Instant};
use weavon_base::{BoundedVec, Fuel, hash::Sha256};
use weavon_smt::{
    Answer, Feasible, difference,
    euf::{Application, close},
    linear,
    proof_bridge::*,
    sat::Sat,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Atom {
    Lit(i32),
    Impl(i32, i32),
    Le([i32; 3], i32, bool),
    Eq(usize, usize, bool),
    Act(u8, u8, usize, bool),
}
use Atom::*;
#[derive(Debug)]
struct Formula {
    atoms: Vec<Atom>,
    split: usize,
}
fn dictionary(block: usize) -> Vec<Atom> {
    let mut atoms = vec![];
    match block {
        0 => {
            for i in 1..=6 {
                atoms.extend([Lit(i), Lit(-i)]);
                for j in 1..=6 {
                    if i != j {
                        atoms.push(Impl(i, j));
                    }
                }
            }
        }
        1 | 2 => {
            let r = block as i32;
            for x in -r..=r {
                for y in -r..=r {
                    for z in if block == 1 { 0..=0 } else { -2..=2 } {
                        if [x, y, z] == [0; 3] {
                            continue;
                        }
                        for b in -3..=3 {
                            for s in [false, true] {
                                atoms.push(Le([x, y, z], b, s));
                            }
                        }
                    }
                }
            }
        }
        3 => {
            for i in 0..4 {
                for j in 0..4 {
                    if i != j {
                        let mut a = [0; 3];
                        if i < 3 {
                            a[i] = 1;
                        }
                        if j < 3 {
                            a[j] = -1;
                        }
                        for b in -4..=4 {
                            for s in [false, true] {
                                atoms.push(Le(a, b, s));
                            }
                        }
                    }
                }
            }
        }
        _ => {
            for i in 0..8 {
                for j in i + 1..8 {
                    for neg in [false, true] {
                        atoms.push(Eq(i, j, neg));
                    }
                }
            }
            for op in 0..3 {
                for mask in 1..=3 {
                    for v in 0..3 {
                        for b in [false, true] {
                            atoms.push(Act(op, mask, v, b));
                        }
                    }
                }
            }
        }
    }
    atoms.sort_by_cached_key(|a| format!("{a:?}"));
    (0..atoms.len())
        .map(|i| {
            atoms[if i % 2 == 0 {
                i / 2
            } else {
                atoms.len() - 1 - i / 2
            }]
        })
        .collect()
}
fn fixtures(block: usize) -> Vec<Formula> {
    let dict = dictionary(block);
    let first = match block {
        0 => [Lit(1), Lit(-1)],
        4 => [Eq(0, 3, false), Eq(0, 3, true)],
        _ => [Le([1, 0, 0], 0, false), Le([-1, 0, 0], 0, true)],
    };
    let mut cursors: Vec<Vec<usize>> = (0..8).map(|i| (0..2 + i / 2).collect()).collect();
    let mut seen = BTreeSet::new();
    (0..2000)
        .map(|i| {
            let n = 2 + (i / 2) % 4;
            let split = if i % 2 == 0 { 0 } else { n / 2 };
            loop {
                let atoms = if i < 2 {
                    first.to_vec()
                } else {
                    let cur = &mut cursors[i % 8];
                    let a = cur.iter().map(|&k| dict[k]).collect();
                    let p = (0..n).rev().find(|&k| cur[k] < dict.len() - n + k).unwrap();
                    cur[p] += 1;
                    for k in p + 1..n {
                        cur[k] = cur[k - 1] + 1;
                    }
                    a
                };
                let mut key = atoms.clone();
                key[..split].sort();
                key[split..].sort();
                if seen.insert((key, split)) {
                    break Formula { atoms, split };
                }
            }
        })
        .collect()
}
fn arms(problem: &Formula) -> impl Iterator<Item = &[Atom]> {
    let (l, r) = problem.atoms.split_at(problem.split);
    [l, r].into_iter().filter(|a| !a.is_empty())
}
fn boolean(xs: &[Atom], bits: u32) -> bool {
    let bit = |i: i32| bits & (1 << (i.unsigned_abs() - 1)) != 0;
    xs.iter().all(|&a| match a {
        Lit(x) => bit(x) == (x > 0),
        Impl(x, y) => !bit(x) || bit(y),
        _ => panic!(),
    })
}
fn finite(xs: &[Atom], bits: u32) -> bool {
    let bit = |i: usize| bits & (1u32 << i) != 0;
    let mut vals = [bit(0), bit(1), bit(2), false, true, false, false, false];
    for i in 0..3 {
        vals[i + 5] = bit(3 + usize::from(vals[i]));
    }
    let occurrence = (bits >> 5) as u8;
    let (mut banned, mut protected) = (0, 0);
    for &a in xs {
        match a {
            Eq(i, j, ne) => {
                if (vals[i] == vals[j]) == ne {
                    return false;
                }
            }
            Act(op, mask, v, b) if vals[v] == b => match op {
                0 => {
                    if occurrence & mask == 0 {
                        return false;
                    }
                }
                1 => protected |= mask,
                _ => banned |= mask,
            },
            Act(..) => {}
            _ => panic!(),
        }
    }
    banned & (occurrence | protected) == 0
}
fn oracle_holds(p: &Formula, test: impl Fn(&[Atom]) -> bool) -> bool {
    (p.split > 0 && test(&p.atoms[..p.split])) || test(&p.atoms[p.split..])
}
fn oracle(block: usize, p: &Formula) -> bool {
    if block == 0 {
        return (0..64).any(|bits| oracle_holds(p, |a| boolean(a, bits)));
    }
    if block == 4 {
        return (0..128).any(|bits| oracle_holds(p, |a| finite(a, bits)));
    }
    let (lo, hi, scale) = match block {
        1 => (-24, 24, 12),
        2 => (-2, 2, 1),
        _ => (0, 4, 1),
    };
    for x in lo..=hi {
        for y in lo..=hi {
            for z in if block == 1 { 0..=0 } else { lo..=hi } {
                if oracle_holds(p, |a| {
                    a.iter().all(|&atom| {
                        let Le([i, j, k], b, s) = atom else { panic!() };
                        let value = i * x + j * y + k * z;
                        if s {
                            value < b * scale
                        } else {
                            value <= b * scale
                        }
                    })
                }) {
                    return true;
                }
            }
        }
    }
    false
}
fn enqueue(s: &mut Sat, lits: &[i32], f: &mut Fuel) {
    s.clause(lits, f).unwrap();
}
fn cnf(block: usize, xs: &[Atom], f: &mut Fuel) -> bool {
    let mut s = Sat::default();
    for _ in 0..10 {
        s.variable(f).unwrap();
    }
    if block == 0 {
        for &a in xs {
            match a {
                Lit(x) => enqueue(&mut s, &[x], f),
                Impl(x, y) => enqueue(&mut s, &[-x, y], f),
                _ => panic!(),
            }
        }
    } else {
        let vars = [1, 2, 3, 8, 9, 10, 11, 12];
        s.variable(f).unwrap();
        s.variable(f).unwrap();
        enqueue(&mut s, &[-8], f);
        enqueue(&mut s, &[9], f);
        let mut facts = vec![(Var(3), Var(4), true)];
        let mut permissions = vec![];
        let mut bans = vec![];
        for &a in xs {
            match a {
                Eq(i, j, ne) => {
                    facts.push((Var(i as u32), Var(j as u32), ne));
                    let (a, b) = (vars[i], if ne { -vars[j] } else { vars[j] });
                    enqueue(&mut s, &[-a, b], f);
                    enqueue(&mut s, &[a, -b], f);
                }
                Act(op, mask, v, b) => {
                    let guard = if b { vars[v] } else { -vars[v] };
                    let mut some = vec![-guard];
                    for day in 0..2 {
                        if mask & (1 << day) == 0 {
                            continue;
                        }
                        let lit = 6 + day;
                        match op {
                            0 => some.push(lit),
                            1 => permissions.push((lit, guard)),
                            _ => {
                                bans.push((lit, guard));
                                enqueue(&mut s, &[-guard, -lit], f);
                            }
                        }
                    }
                    if op == 0 {
                        enqueue(&mut s, &some, f);
                    }
                }
                _ => panic!(),
            }
        }
        for &(d, p) in &permissions {
            for &(e, b) in &bans {
                if d == e {
                    enqueue(&mut s, &[-p, -b], f);
                }
            }
        }
        let args = [[Var(0)], [Var(1)], [Var(2)]];
        let apps = [0, 1, 2].map(|i| Application {
            function: Symbol(0),
            args: &args[i],
            result: Var(i as u32 + 5),
        });
        let closure = close(8, &apps, &facts, f).unwrap();
        let mut labels = [0, 1, 2, 3, 4, 5, 6, 7];
        for merge in closure.derivation.iter() {
            use weavon_smt::euf::Reason;
            let (x, y) = (merge.left, merge.right);
            match merge.reason {
                Reason::Given(i) => assert_eq!(facts[i as usize], (x, y, false)),
                Reason::Congruent(i, j) => {
                    let (a, b) = (&apps[i as usize], &apps[j as usize]);
                    assert_eq!((x, y, a.function), (a.result, b.result, b.function));
                    assert_eq!(a.args.len(), b.args.len());
                    for (v, w) in a.args.iter().zip(b.args) {
                        assert_eq!(labels[v.0 as usize], labels[w.0 as usize]);
                    }
                }
            }
            let (before, after) = (labels[x.0 as usize], labels[y.0 as usize]);
            for v in &mut labels {
                if *v == before {
                    *v = after;
                }
            }
        }
        if let Some(i) = closure.conflict {
            let (x, y, ne) = facts[i as usize];
            assert!(ne && labels[x.0 as usize] == labels[y.0 as usize]);
            return false;
        }
        for i in 0..3 {
            for (cond, t) in [(vars[i], 5), (-vars[i], 4)] {
                let result = vars[i + 5];
                enqueue(&mut s, &[-cond, -t, result], f);
                enqueue(&mut s, &[-cond, t, -result], f);
            }
        }
    }
    if !s.solve(f).unwrap() {
        return false;
    }
    let bits = (0..7).fold(0, |v, i| v | (u32::from(s.value(i + 1).unwrap()) << i));
    assert!(if block == 0 {
        boolean(xs, bits)
    } else {
        finite(xs, bits)
    });
    true
}
#[derive(Default)]
struct Totals {
    cases: usize,
    sat: usize,
    leaves: usize,
    splits: usize,
    certificates: usize,
    nonclaims: usize,
    recovered: usize,
    bytes: usize,
    steps: usize,
    peak: usize,
}
impl Totals {
    fn record(&mut self, f: &Fuel) {
        self.cases += 1;
        self.steps += STEPS - f.steps_left();
        self.bytes += BYTES - f.bytes_left();
        self.peak = self.peak.max(BYTES - f.bytes_left());
        assert_eq!(f.depth(), 0);
    }
}
fn previous_nonclaim(xs: &[Atom]) -> bool {
    if !xs.contains(&Le([2; 3], 3, true)) {
        return false;
    }
    if xs.contains(&Le([-1; 3], -1, true)) {
        return xs.iter().all(|&atom| {
            let Le([a, b, c], rhs, strict) = atom else {
                panic!()
            };
            a != b || b != c || 5 * a < 4 * rhs || (!strict && 5 * a == 4 * rhs)
        });
    }
    xs.iter().any(
        |&atom| matches!(atom, Le(v, -3, true) if v.iter().map(|x| (x+1).abs()).sum::<i32>() == 1),
    )
}
fn arithmetic(block: usize, xs: &[Atom], f: &mut Fuel, t: &mut Totals) -> bool {
    let previous_nonclaim = block == 2 && previous_nonclaim(xs);
    let (sorts, low, high) = match block {
        1 => (vec![Sort::Real, Sort::Real], -1, 1),
        2 => (vec![Sort::Int, Sort::Int, Sort::Int], -2, 2),
        _ => (vec![Sort::TimeDay, Sort::TimeDay, Sort::TimeDay], 0, 4),
    };
    let mut rows = vec![];
    let mut cols = vec![];
    for i in 0..sorts.len() {
        let v = Var(i as u32);
        cols.push(v);
        for (a, b) in [(1, high), (-1, -low)] {
            let mut terms = BoundedVec::new();
            terms.push((v, Fraction::integer(a)), f).unwrap();
            rows.push(Linear {
                terms,
                rhs: Fraction::integer(b),
                strict: false,
            });
        }
    }
    for &x in xs {
        let Le(coeff, b, strict) = x else { panic!() };
        let mut terms = BoundedVec::new();
        for (i, c) in coeff.into_iter().enumerate() {
            if c != 0 {
                terms
                    .push((Var(i as u32), Fraction::integer(c as i128)), f)
                    .unwrap();
            }
        }
        let rhs = if block == 1 && b % 2 != 0 {
            Fraction {
                num: b as i128,
                den: 2,
            }
        } else {
            Fraction::integer(if block == 1 { b / 2 } else { b } as i128)
        };
        rows.push(Linear { terms, rhs, strict });
    }
    let refs = rows.iter().collect::<Vec<_>>();
    let solve = if block == 3 { difference } else { linear };
    match solve(&sorts, &refs, f).unwrap() {
        Feasible::Refuted(proof) => {
            check_linear(&sorts, &refs, &cols, &proof, false, f).unwrap();
            let issued = export(&sorts, &rows, block, f);
            assert!(issued || previous_nonclaim, "{xs:?}");
            t.recovered += usize::from(issued && previous_nonclaim);
            if issued {
                t.certificates += 1;
            } else {
                t.nonclaims += 1;
            }
            match proof {
                Proof::Split { postorder } => {
                    t.splits += 1;
                    t.leaves += postorder.len().div_ceil(2);
                }
                Proof::Farkas(_) => t.leaves += 1,
                _ => panic!(),
            }
            false
        }
        Feasible::Model(m) => {
            assert_eq!(m.len(), sorts.len());
            for q in m.iter() {
                assert!(
                    q.den > 0
                        && low * q.den <= q.num
                        && q.num <= high * q.den
                        && (block == 1 || q.den == 1)
                );
            }
            let den: i128 = m.iter().map(|q| q.den).product();
            for &x in xs {
                let Le(coeff, b, s) = x else { panic!() };
                let lhs: i128 = coeff
                    .iter()
                    .zip(m.iter())
                    .map(|(&a, q)| a as i128 * q.num * (den / q.den))
                    .sum();
                let lhs = lhs * if block == 1 { 2 } else { 1 };
                assert!(lhs < (b as i128) * den || !s && lhs == (b as i128) * den);
            }
            true
        }
    }
}
#[test]
fn differential() {
    let mut total = Totals::default();
    let start = Instant::now();
    for block in 0..5 {
        let fixtures = fixtures(block);
        let pin = Sha256::digest(format!("{fixtures:?}").as_bytes()).to_string();
        let pins = [
            "b22d2deeaf3e5fbb2cd43d75ad19837e21773c2b8ee5f6570d7d167a13524e81",
            "dd3f59750abda3fd2fc5ec321a5cfb7de106ccb23ec585a6a5145af7180bfbaf",
            "858535ccd1c3a022b71b517bae8bef438dc1749385cd9c8e65d61ee33f749148",
            "f979b0e01ad5aa903fc3e5d0fe6b56a2f4003aeee33db4dc70e41a9c543ce834",
            "ccd9e147c71e73e21eebb8775a56f34de828ecd9af1d92129a643bad0a63becf",
        ];
        assert_eq!(pin, pins[block]);
        let mut sat = 0;
        let now = Instant::now();
        for (i, p) in fixtures.iter().enumerate() {
            let expected = oracle(block, p);
            let mut f = fuel();
            let got = arms(p).any(|xs| {
                if block == 0 || block == 4 {
                    cnf(block, xs, &mut f)
                } else {
                    arithmetic(block, xs, &mut f, &mut total)
                }
            });
            assert_eq!(got, expected, "id={} {p:?}", block * 2000 + i);
            total.record(&f);
            sat += usize::from(got);
        }
        assert!((1..2000).contains(&sat));
        total.sat += sat;
        println!(
            "block={block} sat={sat} unsat={} elapsed={:?}",
            2000 - sat,
            now.elapsed()
        );
    }
    assert_eq!(total.cases, 10000);
    assert_eq!((total.certificates, total.nonclaims), (711, 412));
    assert_eq!(total.recovered, 60);
    println!(
        "replayed arithmetic certificates={} nonclaims={}",
        total.certificates, total.nonclaims
    );
    println!(
        "differential cases={} sat={} unsat={} disagreements=0 leaves={} splits={} steps={} bytes={} peak={} elapsed={:?}",
        total.cases,
        total.sat,
        total.cases - total.sat,
        total.leaves,
        total.splits,
        total.steps,
        total.bytes,
        total.peak,
        start.elapsed()
    );
}

#[test]
fn contract_rooms() {
    let start = Instant::now();
    let mut t = Totals::default();
    let mut clashes = 0;
    let mut certs = 0;
    let mut expected = include_str!("fixtures.jsonl").lines();
    for &name in VALID {
        let mut r = room(name);
        let mut f = fuel();
        let result = r.run(&mut f);
        t.record(&f);
        assert_eq!(snapshot(name, &result), expected.next().unwrap(), "{name}");
        let graph = std::str::from_utf8(result.graph.as_ref().unwrap()).unwrap();

        match (&result.answers[0], name) {
            (
                Answer::Clash { bundle, .. },
                "escrow" | "integer" | "nested" | "strict" | "day" | "duty" | "permission"
                | "guard" | "december",
            ) => {
                clashes += 1;
                if matches!(name, "escrow" | "integer" | "nested" | "strict" | "day") {
                    certs += 1;
                    assert!(bundle.certificate.is_some());
                } else {
                    assert!(bundle.certificate.is_none());
                }
                match name {
                    "escrow" => {
                        assert!(graph.contains(r#""derived_rhs":{"den":"1","num":"-10"}"#));
                        assert_eq!(graph.matches("dropped_clause_id").count(), 3);
                    }
                    "duty" | "permission" => {
                        assert_eq!(graph.matches(r#""witness_assignment":[]"#).count(), 2)
                    }
                    "guard" => {
                        assert!(graph.contains("transitivity_eq"));
                        assert!(graph.contains("symmetry_eq"));
                        assert!(graph.contains("modus_ponens"));
                    }
                    "nested" => assert!(graph.contains("nested_split")),
                    _ => {}
                }
            }
            (
                Answer::Sat { model, .. },
                "real" | "override" | "subject" | "amendment" | "january" | "empty",
            ) => {
                t.sat += 1;
                if name == "january" {
                    let case = r.decode(&mut fuel()).unwrap();
                    for &(v, value) in model.values.iter() {
                        assert_eq!(value, Value::Bool(case.var_name(v) == Ok("day32")));
                    }
                }
                if name == "amendment" {
                    assert!(graph.contains(r#""formalized_share":0.6666667"#));
                }
            }
            (Answer::Unreachable { .. }, "unreachable") => {
                assert!(graph.contains(r#""findings":[]"#))
            }
            (bad, _) => panic!("{name} {bad:?}"),
        }
    }
    assert!(expected.next().is_none());
    assert_eq!((t.cases, t.sat, clashes, certs), (16, 6, 9, 5));
    println!(
        "rooms cases={} sat={} clashes={clashes} certificates={certs} unreachable=1 steps={} bytes={} peak={} elapsed={:?}",
        t.cases,
        t.sat,
        t.steps,
        t.bytes,
        t.peak,
        start.elapsed()
    );
}

#[test]
fn room_controls() {
    let mut count = 0;
    for (name, old, new) in [
        (
            "amendment",
            r#""resolved_term_id":"term_b""#,
            r#""resolved_term_id":"term_a""#,
        ),
        (
            "amendment",
            r#""resolved_term_id":"term_a""#,
            r#""resolved_term_id":"term_peer""#,
        ),
        (
            "amendment",
            r#""supersedes_artifact_ids":["base"]"#,
            r#""supersedes_artifact_ids":["amend"]"#,
        ),
        ("amendment", r#""sequence":1"#, r#""sequence":2"#),
        ("amendment", "2026-11-01", "2026-12-15"),
        ("amendment", "2026-11-01", "2027-03-01"),
        ("amendment", "2026-11-01", "2026-02-29"),
        (
            "override",
            r#""overrides":["#,
            r#""overrides":[{"override_id":"ovr_2","override_kind":"subject_to","source_clause_id":"cl_b","target_clause_ids":["cl_a"]},"#,
        ),
        (
            "guard",
            r#""enum_domain_id":"door""#,
            r#""enum_domain_id":"other""#,
        ),
        (
            "guard",
            r#""rhs_literal":"Open""#,
            r#""rhs_literal":"unknown""#,
        ),
        ("escrow", r#""num":"-60""#, r#""num":"-0""#),
        (
            "escrow",
            r#""formalized_share":0.6"#,
            r#""formalized_share":0.6000001"#,
        ),
        (
            "escrow",
            r#""producer":"weavon-smt""#,
            r#""producer":"duplicate","producer":"weavon-smt""#,
        ),
        ("integer", r#""var_type":"Int""#, r#""var_type":"Real""#),
        ("integer", r#""num":"2""#, r#""num":"0""#),
        ("integer", r#""var":"x""#, r#""var":"missing""#),
    ] {
        let mut r = room(name);
        let bad = r.graph.replacen(old, new, 1);
        assert_ne!(bad, r.graph);
        r.graph = bad;
        assert!(r.decode(&mut fuel()).is_err(), "{name} {new}");
        count += 1;
    }
    let mut r = room("integer");
    r.inventory.push(' ');
    assert_eq!(r.decode(&mut fuel()).unwrap_err(), Error::Inventory);
    println!("room controls rejected={}", count + 1);
}
#[test]
fn pins_and_mutations() {
    let mut r = room("nested");
    let case = r.decode(&mut fuel()).unwrap();
    let mut a = r.run(&mut fuel());
    let Answer::Clash { bundle, .. } = &mut a.answers[0] else {
        panic!()
    };
    for (old, new) in [
        (r#""split_bound":"0""#, r#""split_bound":"1""#),
        (r#""split_variable":"y""#, r#""split_variable":"x""#),
        (r#""variables":["x","y"]"#, r#""variables":["x"]"#),
        (
            r#""branch_kind":"nested_split""#,
            r#""branch_kind":"farkas_leaf""#,
        ),
        (r#""guard_satisfied":true"#, r#""guard_satisfied":false"#),
        (r#""step_index":0"#, r#""step_index":1"#),
    ] {
        let original = std::str::from_utf8(&bundle.finding).unwrap();
        let bad = original.replacen(old, new, 1);
        assert_ne!(original, bad);
        let mut replacement = BoundedVec::new();
        replacement
            .extend_from_slice(bad.as_bytes(), &mut fuel())
            .unwrap();
        std::mem::swap(&mut bundle.finding, &mut replacement);
        assert!(replay(&case, bundle, &mut r, &mut fuel()).is_err(), "{old}");
        bundle.finding = replacement;
    }
    bundle.certificate.as_mut().unwrap()[3] ^= 1;
    assert!(replay(&case, bundle, &mut r, &mut fuel()).is_err());
    bundle.certificate.as_mut().unwrap()[3] ^= 1;
    bundle.deletion_inputs[2] ^= 1;
    assert!(replay(&case, bundle, &mut r, &mut fuel()).is_err());
    bundle.deletion_inputs[2] ^= 1;
    r.policy.push(' ');
    assert_eq!(
        replay(&case, bundle, &mut r, &mut fuel()),
        Err(Error::Mismatch)
    );
    r.policy.pop();
    replay(&case, bundle, &mut r, &mut fuel()).unwrap();
}
#[test]
fn limits() {
    let r = room("nested");
    let mut f = fuel();
    let case = r.decode(&mut f).unwrap();
    weavon_smt::analyze(&case, &mut f).unwrap();
    let (bytes, steps) = (BYTES - f.bytes_left(), STEPS - f.steps_left());
    for (b, s) in [(bytes / 2, steps), (bytes, steps / 2), (bytes, steps)] {
        let mut f = Fuel::new(b, s, 96);
        let result = r
            .decode(&mut f)
            .map_err(weavon_smt::Stop::from)
            .and_then(|case| weavon_smt::analyze(&case, &mut f));
        if (b, s) == (bytes, steps) {
            assert!(result.is_ok());
        } else {
            assert!(
                matches!(result, Err(weavon_smt::Stop::Budget(_))),
                "{b} {s}"
            );
        }
        assert_eq!(f.depth(), 0);
    }
}

fn export(sorts: &[Sort], rows: &[Linear], block: usize, f: &mut Fuel) -> bool {
    let (kind, theory) = match block {
        1 => ("Real", "QF_LRA"),
        2 => ("Int", "QF_LIA"),
        _ => ("TimeDay", "QF_IDL"),
    };
    let mut r = room("empty");
    let mut clauses = Vec::new();
    let mut constraints = Vec::new();
    let mut ids = Vec::new();
    let rational = |q: Fraction| format!(r#"{{"den":"{}","num":"{}"}}"#, q.den, q.num);
    for (i, row) in rows.iter().enumerate() {
        ids.push(format!(r#""cl_{i:02}""#));
        clauses.push(format!(r#"{{"artifact_id":"base","clause_id":"cl_{i:02}","clause_kind":"numeric_limit","formalization_status":"formalized","section_ref":"{i}"}}"#));
        let terms = row
            .terms
            .iter()
            .map(|&(v, q)| format!(r#"{{"coeff":{},"var":"x{}"}}"#, rational(q), v.0))
            .collect::<Vec<_>>()
            .join(",");
        constraints.push(format!(r#"{{"clause_id":"cl_{i:02}","constraint_id":"c{i:02}","expression":{{"expr_kind":"linear_ineq","rhs":{},"strict":{},"terms":[{terms}]}},"modality":"factual","theory":"{theory}"}}"#,rational(row.rhs),row.strict));
    }
    let vars = (0..sorts.len())
        .map(|i| format!(r#"{{"name":"x{i}","var_type":"{kind}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    r.inventory = format!("[{}]", ids.join(","));
    r.policy = r
        .policy
        .replace(r#""active":[]"#, &format!(r#""active":{}"#, r.inventory));
    let cs = format!("[{}]", clauses.join(","));
    let cov = coverage(
        cs.as_bytes(),
        r.inventory.as_bytes(),
        "independent_norm_inventory_v1",
        f,
    )
    .unwrap();
    r.graph = canonical(&format!(
        r#"{{"schema":"weavon.norm_graph","schema_version":"1.0","graph_id":"ng_ffeeddccbbaa9988","producer":"weavon-smt","solver_version":"0.4.0","documents":{},"defined_terms":[],"term_references":[],"cross_references":[],"overrides":[],"clauses":{cs},"variables":[{vars}],"constraints":[{}],"findings":[],"coverage":{}}}"#,
        r.manifest,
        constraints.join(","),
        std::str::from_utf8(&cov).unwrap()
    ));
    let case = r.decode(f).unwrap();
    let answer = weavon_smt::solve(&case, ContextId(0), f).unwrap();
    if let Answer::Unknown {
        cause: weavon_smt::Stop::SplitDepth,
        ..
    } = answer
    {
        assert_eq!(block, 2);
        return false;
    }
    let Answer::Clash { bundle, .. } = answer else {
        panic!("export {rows:?} {answer:?}")
    };
    replay(&case, &bundle, &mut r, f).unwrap();
    assert!(bundle.certificate.is_some());
    let finding = weavon_base::json::JsonValue::parse_bytes(&bundle.finding, f).unwrap();
    let drops = finding.root().get("dropped_witness_checks").unwrap();
    let mut core = vec![];
    let mut models = vec![];
    for i in 0..rows.len() {
        let Some(d) = drops.element(i) else { break };
        let name = |v: weavon_base::json::JsonRef<'_>| {
            let weavon_base::json::JsonKind::String(s) = v.kind() else {
                panic!()
            };
            s[3..].parse::<usize>().unwrap()
        };
        core.push(name(d.get("dropped_clause_id").unwrap()));
        let vals = d.get("witness_assignment").unwrap();
        let mut values = vec![];
        for j in 0..sorts.len() {
            let q = vals.element(j).unwrap().get("rational").unwrap();
            let val = |k| {
                let weavon_base::json::JsonKind::String(s) = q.get(k).unwrap().kind() else {
                    panic!()
                };
                s.parse::<i128>().unwrap()
            };
            values.push((val("num"), val("den")));
        }
        models.push(values);
    }
    assert!(core.len() >= 2);
    for (dropped, values) in core.iter().zip(models) {
        let den: i128 = values.iter().map(|v| v.1).product();
        for &j in &core {
            let row = &rows[j];
            let lhs: i128 = row
                .terms
                .iter()
                .map(|&(v, a)| {
                    let (n, d) = values[v.0 as usize];
                    a.num * n * (den / d)
                })
                .sum();
            let (a, b) = (lhs * row.rhs.den, den * row.rhs.num);
            assert_eq!(a < b || !row.strict && a == b, j != *dropped);
        }
    }
    true
}

#[test]
fn trigger_facts_stay_fixed_and_unused_columns_are_omitted() {
    let mut r = room("escrow");
    let a = r.run(&mut fuel());
    let g = std::str::from_utf8(a.graph.as_ref().unwrap()).unwrap();
    assert!(!g.contains(r#""bool_val":false"#));
    let mut r = room("duty");
    r.graph = r.graph.replace(
        r#""variables":[]"#,
        r#""variables":[{"name":"unused","var_type":"Int"}]"#,
    );
    let a = r.run(&mut fuel());
    let g = std::str::from_utf8(a.graph.as_ref().unwrap()).unwrap();
    assert_eq!(g.matches(r#""witness_assignment":[]"#).count(), 2);
}

#[test]
fn whole_clause_deletion_and_amendment() {
    let mut r = room("escrow");
    r.graph=r.graph.replace(r#""constraints":["#,r#""constraints":[{"clause_id":"cl_a","constraint_id":"c_extra","expression":{"expr_kind":"linear_ineq","rhs":{"den":"1","num":"40"},"terms":[{"coeff":{"den":"1","num":"1"},"var":"tax"}]},"modality":"factual","theory":"QF_LRA"},"#);
    let a = r.run(&mut fuel());
    let g = std::str::from_utf8(a.graph.as_ref().unwrap()).unwrap();
    assert!(g.contains(r#""core_clause_ids":["cl_a","cl_b"]"#));
    assert!(g.contains(r#""core_constraint_ids":["c_b","c_extra"]"#));
    let mut r = room("amendment");
    r.graph=r.graph.replace(r#""overrides":[{"override_id":"ovr_1","override_kind":"notwithstanding","source_clause_id":"cl_b","target_clause_ids":["cl_a"]}]"#,r#""overrides":[]"#);
    let a = r.run(&mut fuel());
    assert!(matches!(a.answers[0], Answer::Clash { .. }));
    r.graph = r
        .graph
        .replace(r#""section_ref":"b""#, r#""section_ref":"a""#);
    assert!(matches!(
        r.run(&mut fuel()).answers[0],
        Answer::Clash { .. }
    ));
    let mut explicit = room("amendment");
    explicit.graph = explicit
        .graph
        .replace(r#""section_ref":"b""#, r#""section_ref":"a""#);
    assert!(matches!(
        explicit.run(&mut fuel()).answers[0],
        Answer::Sat { .. }
    ));
}

#[test]
fn changing_scope_and_time_restores_compliance() {
    let mut r = room("duty");
    r.graph = r
        .graph
        .replacen(r#""actor":"Buyer""#, r#""actor":"Tax""#, 1);
    assert!(matches!(r.run(&mut fuel()).answers[0], Answer::Sat { .. }));
    let mut r = room("duty");
    r.graph = r
        .graph
        .replace("prohibition", "permission")
        .replace("prohibited", "permitted");
    assert!(matches!(r.run(&mut fuel()).answers[0], Answer::Sat { .. }));
    let mut r = room("january");
    let choices = (1..=32)
        .map(|i| format!(r#""day{i}""#))
        .collect::<Vec<_>>()
        .join(",");
    r.policy = r.policy.replace(
        &format!(r#""choices":[{choices}],"first_day":"2026-12-01""#),
        r#""choices":["day32"],"first_day":"2027-01-01""#,
    );
    assert!(r.policy.contains(r#""first_day":"2027-01-01""#));
    assert!(matches!(r.run(&mut fuel()).answers[0], Answer::Sat { .. }));
}
#[test]
fn deterministic_and_reordered() {
    for &name in VALID {
        let mut r = room(name);
        let a = r.run(&mut fuel());
        assert_eq!(a.graph, r.run(&mut fuel()).graph);
        if name == "escrow" {
            let mut p = r.policy.replace(
                r#""active":["cl_a","cl_b","cl_c"]"#,
                r#""active":["cl_c","cl_b","cl_a"]"#,
            );
            assert_ne!(p, r.policy);
            std::mem::swap(&mut p, &mut r.policy);
            let b = r.run(&mut fuel());
            let evidence = |x: &Answer| {
                let Answer::Clash { bundle, .. } = x else {
                    panic!()
                };
                let raw = std::str::from_utf8(&bundle.finding).unwrap();
                raw.split_once(r#""context_id":"#).unwrap().1.to_owned()
            };
            assert_eq!(evidence(&a.answers[0]), evidence(&b.answers[0]));
        }
    }
}

#[test]
fn missing_wire_rule_preserves_other_answers() {
    let mut r = room("guard");
    r.graph=r.graph.replace(r#""constraints":["#,r#""constraints":[{"clause_id":"cl_c","constraint_id":"c_extra","expression":{"expr_kind":"equality_atom","lhs":"y","negated":true,"rhs_literal":"Open"},"modality":"factual","theory":"QF_EUF"},"#);
    let ctx = r
        .policy
        .strip_prefix(r#"{"contexts":["#)
        .unwrap()
        .strip_suffix("]}")
        .unwrap();
    let other = ctx
        .replace(r#""id":"default""#, r#""id":"earlier""#)
        .replace(r#""cl_c","#, "");
    r.policy = format!(r#"{{"contexts":[{other},{ctx}]}}"#);
    let a = r.run(&mut fuel());
    assert!(matches!(
        a.answers[0],
        Answer::Unknown {
            cause: weavon_smt::Stop::NoReplay,
            ..
        }
    ));
    assert!(matches!(a.answers[1], Answer::Sat { .. }));
    assert!(a.graph.is_none());
}

#[test]
fn locked_graph_and_coverage_rules() {
    let mut r = room("duty");
    r.graph = r.graph.replace(r#""cross_references":[]"#,r#""cross_references":[{"from_clause_id":"cl_a","to_clause_id":"cl_b","xref_id":"xref_a"}]"#);
    r.decode(&mut fuel()).unwrap();
    r.graph = r
        .graph
        .replace(r#""to_clause_id":"cl_b""#, r#""to_clause_id":"cl_a""#);
    assert!(r.decode(&mut fuel()).is_err());
    let mut r = room("empty");
    r.graph = r.graph.replace(r#""defined_terms":[]"#,r#""defined_terms":[{"canonical_term":"Notice","definition_clause_id":"cl_title","scope_kind":"document_wide","scope_node_id":"doc:base","term_id":"term_1"}]"#);
    assert!(r.decode(&mut fuel()).is_err());

    let mut r = room("escrow");
    r.graph = r.graph.replace(r#""cross_references":[]"#,r#""cross_references":[{"dangling_target":"Section 12","from_clause_id":"cl_a","xref_id":"xref_a"}]"#)
        .replace(r#""findings":[]"#,r#""findings":[{"dangling_target":"Section 12","finding_id":"fnd_clash_0","from_clause_id":"cl_a","kind":"dangling_reference","xref_id":"xref_a"}]"#);
    let a = r.run(&mut fuel());
    let graph = std::str::from_utf8(a.graph.as_ref().unwrap()).unwrap();
    assert_eq!(graph.matches(r#""finding_id":"fnd_clash_0""#).count(), 1);
    let Answer::Clash { bundle, .. } = &a.answers[0] else {
        panic!()
    };
    let cert = std::str::from_utf8(bundle.certificate.as_ref().unwrap()).unwrap();
    assert!(cert.contains(r#""covered":3,"#) && cert.contains(r#""total":5,"#));
}
