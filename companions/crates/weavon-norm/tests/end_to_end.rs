#[path = "../examples/support/mod.rs"]
mod support;
use support::*;
use weavon_base::{
    BudgetError, Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
};
use weavon_current_engine::{AmendmentNumber, Citation, Effective, Outcome, RefusalReason};
use weavon_norm::*;
use weavon_proof_check::{Bundle, Fraction, Value};

fn clash(r: &Report) -> &Bundle {
    let Answer::Clash { bundle, .. } = &r.analysis.answers[0] else {
        panic!("expected clash")
    };
    bundle
}
fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}
fn graph(r: &Report) -> &str {
    text(r.analysis.graph.as_deref().unwrap())
}
fn wire(bytes: &[u8]) -> JsonValue {
    JsonValue::parse_bytes(bytes, &mut fuel()).unwrap()
}
fn field<'a>(node: JsonRef<'a>, key: &str) -> &'a str {
    let JsonKind::String(s) = node.get(key).unwrap().kind() else {
        panic!("expected text")
    };
    s
}
fn nums(node: JsonRef<'_>) -> Vec<i32> {
    (0..)
        .map_while(|i| node.element(i))
        .map(|n| {
            assert_eq!(field(n, "den"), "1");
            field(n, "num").parse().unwrap()
        })
        .collect()
}

#[test]
fn amended_farkas_core_and_whole_clause_models() {
    let report = run(&n5a(), &mut fuel());
    let inv = &report.inventory;
    assert_eq!(inv.edits.len(), 1);
    let cap = report
        .source_clause(weavon_proof_check::ClauseId(1))
        .unwrap();
    assert_eq!(cap.id, "cl_cap");
    assert_eq!(cap.anchor.bytes, 73..103);
    assert!(matches!(inv.edits[0].outcome, Outcome::Unique(_)));
    assert_eq!(inv.sources.len(), 2);
    assert_ne!(inv.sources[0].digest, inv.consolidated_digest);
    for (i, (span, addr)) in [(0..25, "1"), (26..72, "2"), (73..103, "3")]
        .into_iter()
        .enumerate()
    {
        let a = &inv.clauses[i].anchor;
        assert_eq!(a.bytes, span);
        assert_eq!(a.address, addr);
        assert_eq!(a.edits, if i == 1 { vec![0] } else { vec![] });
        assert_eq!(
            a.selection.revision().digest.as_bytes(),
            inv.consolidated_digest.as_bytes()
        );
        assert_eq!(
            a.selection.locator().to_string(),
            format!("agreement.txt#b{}", i + 1)
        );
        assert!(a.selection.revision().analysis.fingerprint.is_some());
        assert_eq!(Sha256::digest(inv.text(a).unwrap().as_bytes()), a.digest);
    }
    assert_eq!(
        inv.text(&inv.clauses[1].anchor),
        Some("2. [cl_tax] if tax_audit and Q4 then tax >= 50")
    );
    let b = clash(&report);
    let finding = wire(&b.finding);
    let root = finding.root();
    assert_eq!(
        root.get("minimal_deletion_checked").unwrap().kind(),
        JsonKind::Bool(true)
    );
    assert_eq!(
        root.get("core_clause_ids").unwrap().kind(),
        JsonKind::Array(3)
    );
    assert_eq!(
        root.get("witness_timeline").unwrap().kind(),
        JsonKind::Array(3)
    );
    let proof = root.get("refutation").unwrap();
    assert_eq!(field(proof, "kind"), "farkas");
    assert_eq!(nums(proof.get("multipliers").unwrap()), [1, 1, 1]);
    assert_eq!(field(proof.get("derived_rhs").unwrap(), "num"), "-10");
    let drops = root.get("dropped_witness_checks").unwrap();
    assert_eq!(drops.kind(), JsonKind::Array(3));
    for (j, (id, expected)) in [
        ("cl_buyer", ["0", "50"]),
        ("cl_cap", ["60", "50"]),
        ("cl_tax", ["60", "0"]),
    ]
    .into_iter()
    .enumerate()
    {
        let drop = drops.element(j).unwrap();
        assert_eq!(field(drop, "dropped_clause_id"), id);
        let model = drop.get("witness_assignment").unwrap();
        let values: Vec<_> = (0..)
            .map_while(|i| model.element(i))
            .filter_map(|x| x.get("rational"))
            .map(|x| field(x, "num"))
            .collect();
        assert_eq!(values, expected);
    }
    assert_eq!(
        field(root, "certificate_digest_sha256"),
        Sha256::digest(b.certificate.as_ref().unwrap()).to_string()
    );
    report.replay(&mut fuel()).unwrap();
}

#[test]
fn cap_deletion_cannot_certify_a_nonminimal_core() {
    let mut r = n5a();
    let mut extra = amend(1, "buyer >= 60", "buyer >= 60; tax <= 40");
    extra.document = document("second.txt", extra.document.text());
    extra.number = AmendmentNumber::new(2);
    extra.effective = Effective::On(date("2026-11-02"));
    r.amendments.push(extra);
    let report = run(&r, &mut fuel());
    assert_eq!(report.inventory.edits.len(), 2);
    let finding = wire(&clash(&report).finding);
    let ids = finding.root().get("core_clause_ids").unwrap();
    assert_eq!(ids.kind(), JsonKind::Array(2));
    assert_eq!(ids.element(0).unwrap().kind(), JsonKind::String("cl_buyer"));
    assert_eq!(ids.element(1).unwrap().kind(), JsonKind::String("cl_tax"));
    assert_eq!(report.inventory.clauses[0].anchor.edits, vec![1]);
    assert_eq!(report.inventory.clauses[1].anchor.edits, vec![0]);
    assert!(report.evidence.graph.contains("\"sequence\":2"));
    report.replay(&mut fuel()).unwrap();
}

#[test]
fn calendar_amendment_and_dead_trigger() {
    let mut r = e10();
    let original = run(&r, &mut fuel());
    assert!(clash(&original).certificate.is_none());
    assert!(graph(&original).contains("deontic_obligation_prohibition_clash"));
    assert_eq!(original.instance.contexts()[0].windows[0].choices.len(), 30);
    r.amendments.push(amend(1, "2026-12-30", "2027-01-01"));
    let extended = run(&r, &mut fuel());
    let Answer::Sat { model, path, .. } = &extended.analysis.answers[0] else {
        panic!()
    };
    assert_eq!(path.edges.len(), 1);
    let ctx = &extended.instance.contexts()[0];
    let window = &ctx.windows[0];
    assert_eq!(window.last_day - ctx.states[ctx.initial as usize].day, 32);
    assert_eq!(window.choices.len(), 32);
    for (i, (_, v)) in window.choices.iter().enumerate() {
        assert!(model.values.contains(&(*v, Value::Bool(i == 31))));
    }
    assert_eq!(extended.inventory.clauses[0].anchor.edits, [0]);
    r.contexts.get_mut("notice").unwrap()[0]
        .facts
        .insert("start".into(), "false".into());
    let dead = run(&r, &mut fuel());
    assert!(matches!(
        dead.analysis.answers[0],
        Answer::Unreachable { .. }
    ));
    assert!(!graph(&dead).contains("norm_clash"));
}

#[test]
fn split_on_an_integer_and_real_control() {
    let mut r = room("2x <= 1\n-2x <= -1", &[("x", Type::Int)]);
    let result = run(&r, &mut fuel());
    let b = clash(&result);
    let finding = wire(&b.finding);
    let refutation = finding.root().get("refutation").unwrap();
    assert_eq!(field(refutation, "kind"), "split_farkas");
    assert_eq!(field(refutation, "split_bound"), "0");
    for (branch, weights) in [("left_branch", [0, 1, 2]), ("right_branch", [1, 0, 2])] {
        assert_eq!(
            nums(refutation.get(branch).unwrap().get("multipliers").unwrap()),
            weights
        );
    }
    assert!(text(b.certificate.as_ref().unwrap()).contains("split_proof"));
    r.variables.insert("x".into(), Type::Real);
    let real = run(&r, &mut fuel());
    let Answer::Sat { model, .. } = &real.analysis.answers[0] else {
        panic!()
    };
    assert_eq!(
        model.values[0].1,
        Value::Number(Fraction { num: 1, den: 2 })
    );
}

#[test]
fn permission_conflict_disjoint_windows_actors_and_override() {
    for (a, b, has_clash) in [
        ("P(A, send, [1,5])", "F(A, send, [5,8])", true),
        ("O(A, send, [1,5])", "F(A, send, [5,8])", false),
        ("O(A, send, [1,5])", "P(A, send, [1,5])", false),
        ("O(A, send, [1,5])", "F(A, send, [6,8])", false),
        ("O(A, send, [1,5])", "F(B, send, [1,5])", false),
        (
            "notwithstanding cl_b, O(A, send, [1,5])",
            "F(A, send, [1,5])",
            false,
        ),
        (
            "P(A, send, [1,5]) overrides cl_b",
            "F(A, send, [1,5])",
            false,
        ),
    ] {
        let r = room(&format!("cl_a: {a}\ncl_b: {b}"), &[]);
        let report = run(&r, &mut fuel());
        assert_eq!(report.inventory.coverage.formalized, 2);
        assert_eq!(
            matches!(report.analysis.answers[0], Answer::Clash { .. }),
            has_clash
        );
        if !has_clash {
            assert!(matches!(report.analysis.answers[0], Answer::Sat { .. }));
        }
    }
}

#[test]
fn refusal_keeps_c12_evidence_and_precedes_context_validation() {
    for cause in ["double", "order", "cite", "target"] {
        let mut r = room("1. [cl_one] x <= 5; y <= 5\n2. [cl_two] z >= 8", &[]);
        let mut a = amend(if cause == "target" { 9 } else { 1 }, "5", "10");
        if cause == "order" {
            a.effective = Effective::On(date("2025-12-31"));
        }
        if cause == "cite" {
            a.cites
                .push(Citation::Number(AmendmentNumber::new(2).unwrap()));
        }
        r.amendments.push(a);
        r.contexts.insert("invalid".into(), vec![]);
        let NormOutcome::BlockedConsolidation {
            sources,
            resolutions,
        } = analyze(&r, &mut fuel()).unwrap()
        else {
            panic!()
        };
        assert_eq!(sources.len(), 2);
        let resolution = &resolutions[0];
        assert!(resolution.to_json().contains("weavon.resolution"));
        if matches!(cause, "order" | "cite") {
            let Outcome::Refused(refusal) = &resolution.outcome else {
                panic!()
            };
            assert_eq!(refusal.reason, RefusalReason::OutOfOrderAmendment);
        } else {
            assert!(!matches!(resolution.outcome, Outcome::Unique(_)));
        }
    }
}

#[test]
fn full_suite_graphs_are_stable_and_replayable() {
    for (name, r) in suite() {
        let a = run(&r, &mut fuel());
        let b = run(&r, &mut fuel());
        assert_eq!(graph(&a), graph(&b), "{name}");
        assert_eq!(a.analysis.answers, b.analysis.answers);
        a.replay(&mut fuel()).unwrap();
    }
}

#[test]
fn corrupted_pins_graph_and_certificate_are_rejected() {
    let mut report = run(&n5a(), &mut fuel());
    report.inventory.sources[0].text.push(' ');
    assert!(report.replay(&mut fuel()).is_err());
    report.inventory.sources[0].text.pop();
    report.analysis.graph.as_mut().unwrap()[0] = b'[';
    assert!(report.replay(&mut fuel()).is_err());
    report.analysis.graph.as_mut().unwrap()[0] = b'{';
    report.replay(&mut fuel()).unwrap();
    let Answer::Clash { bundle, .. } = &mut report.analysis.answers[0] else {
        panic!()
    };
    bundle.certificate.as_mut().unwrap()[0] = b'[';
    assert!(report.replay(&mut fuel()).is_err());
}

#[test]
fn honest_partial_and_empty_graphs() {
    let r = room(
        "# Heading\nx > 1\nx < 9; discretionary costs\nA reasonable price.",
        &[("x", Type::Int)],
    );
    let report = run(&r, &mut fuel());
    let c = report.inventory.coverage;
    assert_eq!(c.scope(), AnalysisScope::Fragment);
    assert_eq!(
        (c.total, c.formalized, c.partial, c.out_of_fragment),
        (3, 1, 1, 1)
    );
    assert!(graph(&report).contains("\"formalized_share\":0.3333333"));
    assert!(graph(&report).contains("\"partially_formalized\""));
    assert!(graph(&report).contains("open_textured_standard"));
    for forbidden in [
        "verdict",
        "compliant",
        "consistent",
        "no_norm_clash",
        "\"sat\"",
    ] {
        assert!(!graph(&report).contains(forbidden));
    }
    let empty = run(&room("# Heading", &[]), &mut fuel());
    assert_eq!(empty.inventory.coverage.total, 0);
    assert_eq!(
        empty.inventory.coverage.scope(),
        AnalysisScope::Inapplicable
    );
    assert!(graph(&empty).contains("\"formalized_share\":0"));
    assert!(graph(&empty).contains("no_normative_clauses"));
    assert!(graph(&empty).contains("\"applicability\":\"inapplicable\""));
}

#[test]
fn checked_clash_survives_sat_and_unknown_contexts() {
    let mut r = n5a();
    r.contexts.insert(
        "safe".into(),
        vec![event(
            "none",
            &[("tax_audit", "false"), ("Q4", "true")],
            &[],
        )],
    );
    let paths = run(&r, &mut fuel());
    assert!(matches!(
        *paths.analysis.answers,
        [Answer::Clash { .. }, Answer::Sat { .. }, Answer::Sat { .. }]
    ));
    let ids = paths.evidence.checkpoints.iter().map(|c| c.id.as_str());
    assert!(ids.eq(["audit", "audit:0", "safe"]));
    assert!(graph(&paths).contains("norm_clash"));
    let mut mixed = room(
        "if audit then x < 0\nif audit then x >= 0\nif audit = false then x > 5; x < 4",
        &[("audit", Type::Bool), ("x", Type::Int)],
    );
    for (id, state) in [("a", "true"), ("b", "false")] {
        mixed
            .contexts
            .insert(id.into(), vec![event("decide", &[("audit", state)], &[])]);
    }
    let result = run(&mixed, &mut fuel());
    assert!(matches!(
        *result.analysis.answers,
        [
            Answer::Clash { .. },
            Answer::Unknown {
                cause: Stop::Singleton,
                ..
            }
        ]
    ));
    assert!(result.analysis.graph.is_none());
    assert!(clash(&result).certificate.is_some());
    result.replay(&mut fuel()).unwrap();
}

#[test]
fn budget_boundaries_are_atomic_and_balanced() {
    let r = n5a();
    let mut measured = fuel();
    let before = (measured.bytes_left(), measured.steps_left());
    run(&r, &mut measured);
    let bytes = before.0 - measured.bytes_left();
    let steps = before.1 - measured.steps_left();
    let (mut low, mut high) = (0, bytes);
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        let mut trial = Fuel::new(mid, steps, 96);
        match analyze(&r, &mut trial) {
            Ok(NormOutcome::Complete(_)) => high = mid,
            Err(Error::Budget(BudgetError::BytesExhausted)) => low = mid,
            _ => panic!("unexpected budget outcome"),
        }
        assert_eq!(trial.depth(), 0);
    }
    let bytes = high;
    for (b, s, d, err) in [
        (0, steps, 96, BudgetError::BytesExhausted),
        (bytes, 0, 96, BudgetError::StepsExhausted),
        (bytes, steps, 1, BudgetError::DepthExceeded),
        (bytes - 1, steps, 96, BudgetError::BytesExhausted),
        (bytes, steps - 1, 96, BudgetError::StepsExhausted),
    ] {
        let mut f = Fuel::new(b, s, d);
        assert_eq!(
            analyze(&r, &mut f).err(),
            Some(Error::Budget(err)),
            "left {f:?} initial {b} {s} {d}"
        );
        assert_eq!(f.depth(), 0);
    }
    let mut exact = Fuel::new(bytes, steps, 96);
    run(&r, &mut exact);
    assert_eq!(
        (exact.bytes_left(), exact.steps_left(), exact.depth()),
        (0, 0, 0)
    );
}

#[test]
fn empty_intermediate_activation_does_not_erase_a_sibling_clash() {
    let mut r = room(
        "if enabled then x >= 5\nif enabled then x <= 3",
        &[("x", Type::Int), ("enabled", Type::Bool)],
    );
    let on = event("on", &[("enabled", "true")], &[]);
    let off = event("off", &[("enabled", "false")], &[]);
    r.contexts.insert("a".into(), vec![on.clone()]);
    r.contexts.insert("b".into(), vec![off, on]);
    let result = run(&r, &mut fuel());
    assert!(matches!(
        *result.analysis.answers,
        [
            Answer::Clash { .. },
            Answer::Unknown {
                cause: Stop::NoReplay,
                ..
            }
        ]
    ));
    assert!(result.analysis.graph.is_none());
    result.replay(&mut fuel()).unwrap();
}

#[path = "../examples/support/corpus.rs"]
mod corpus;

#[test]
fn statutory_prose_and_cleared_development_inventory() {
    let mut r = room(
        "# Section\nThe permit expires at the end of the month.\nPay the fee within thirty days.",
        &[],
    );
    r.role = Role::Statute;
    let report = run(&r, &mut fuel());
    assert_eq!(report.inventory.coverage.out_of_fragment, 2);
    assert!(graph(&report).contains("\"role\":\"statute\""));
    if let Some(path) = std::env::var_os("NORM_WEAVON_CORPUS_DIR") {
        let mut counts = [0usize; 5];
        corpus::sweep(std::path::Path::new(&path), |r| {
            let NormOutcome::Complete(inv) = inspect(r, &mut fuel()).unwrap() else {
                panic!("failed development input")
            };
            let link = |d: &Diagnostic| {
                matches!(
                    d,
                    Diagnostic::MissingReference(_)
                        | Diagnostic::DanglingOverride(_)
                        | Diagnostic::UnreadLink(_)
                )
            };
            assert!(!inv.clauses.iter().any(|c| c.diagnostics.iter().any(link)));
            let c = inv.coverage;
            assert_eq!(c.total, c.formalized + c.partial + c.out_of_fragment);
            assert_eq!(
                inv.clauses.len(),
                r.baseline
                    .document
                    .text()
                    .split(['\r', '\n'])
                    .filter(|line| !line.trim().is_empty())
                    .count()
            );
            for (n, v) in
                counts
                    .iter_mut()
                    .zip([1, c.total, c.formalized, c.partial, c.out_of_fragment])
            {
                *n += v;
            }
        });
        assert_eq!(counts, [566, 62_619, 0, 0, 62_619]);
        println!("Corpus inputs, total, formalized, partial, outside {counts:?}");
    }
}

#[test]
fn replay_rejects_a_reachable_context_relabelled_unreachable() {
    let mut report = run(&room("x <= 1", &[("x", Type::Int)]), &mut fuel());
    let Answer::Sat { context, .. } = report.analysis.answers[0] else {
        panic!("expected a reachable target")
    };
    report.analysis.answers[0] = Answer::Unreachable { context };
    assert_eq!(report.replay(&mut fuel()), Err(Error::Provenance));
}
