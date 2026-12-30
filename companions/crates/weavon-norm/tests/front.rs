use weavon_base::Fuel;
use weavon_current_engine::*;
use weavon_norm::*;

fn fuel() -> Fuel {
    Fuel::new(256 << 20, 200_000_000, 96)
}
fn room(text: &str) -> Room {
    Room::new(
        Baseline {
            document: Document::new(SourceId::new("terms.txt").unwrap(), text.into()),
            text_date: None,
            applied_through: None,
        },
        Date::new("2026-12-01").unwrap(),
    )
}

#[test]
fn scope_and_partition() {
    let mut r = room(
        "define {Café Straße} = price\n# A\ncl_fee: {Cafe\u{301} STRASSE} >= 40\ncl_gap: {Limit} <= 1\ncl_other: use reasonable effort\ncl_both: price > 0; best efforts",
    );
    r.variables.insert("price".into(), Type::Real);
    let NormOutcome::Complete(i) = inspect(&r, &mut fuel()).unwrap() else {
        panic!()
    };
    assert_eq!(i.clauses[2].references[0].target, Ok(0));
    assert_eq!(
        i.text(&i.clauses[2].anchor),
        Some("cl_fee: {Cafe\u{301} STRASSE} >= 40")
    );
    assert_eq!(
        i.coverage,
        Coverage {
            formalized: 2,
            partial: 1,
            out_of_fragment: 2,
            total: 5
        }
    );
    assert_eq!(term_key("  각 ẞ Σς ", &mut fuel()).unwrap(), "각 ss σσ");
}
#[test]
fn shares() {
    for (n, d, share) in [
        (0, 0, "0"),
        (1, 1, "1"),
        (2, 3, "0.6666667"),
        (1, 256, "0.0039062"),
        (3, 256, "0.0117188"),
    ] {
        let c = Coverage {
            formalized: n,
            total: d,
            partial: 0,
            out_of_fragment: d - n,
        };
        assert_eq!(c.share(&mut fuel()).unwrap(), share);
    }
    let c = Coverage {
        formalized: 1,
        total: 30_000_000,
        partial: 0,
        out_of_fragment: 29_999_999,
    };
    assert_eq!(c.share(&mut fuel()), Err(Error::WireRange));
}
#[test]
fn siblings_do_not_inherit_each_others_terms() {
    let mut r = room("1. [cl_def] define {fee} = x\n2. [cl_other] {fee} >= 1");
    r.variables.insert("x".into(), Type::Int);
    let NormOutcome::Complete(i) = inspect(&r, &mut fuel()).unwrap() else {
        panic!()
    };
    assert_eq!(i.clauses[1].references[0].target, Err("out_of_scope"));
}

fn checked(r: &Room) -> Box<Report> {
    let NormOutcome::Complete(report) = analyze(r, &mut fuel()).unwrap() else {
        panic!("expected report")
    };
    report
}

#[test]
fn nearest_term_then_exhibit_then_document_and_ambiguity() {
    let mut r = room(
        "define {Buyer} = Parent\n# Article\ndefine {Buyer} = Local\n## Fees\nO({buyer}, pay, [1,1])\n## Duplicates\ndefine {Name} = A\ndefine {NAME} = B\nO({name}, pay, [1,1])\n# Closing\nO({Buyer}, pay, [1,1])\nO({no such term}, act, [1,3])",
    );
    r.exhibits.push(Document::new(
        SourceId::new("exhibit.txt").unwrap(),
        "define {Buyer} = Annex\nO({buyer}, pay, [1,3])".into(),
    ));
    let report = checked(&r);
    let list = &report.inventory.clauses;
    for (index, def, expected) in [(4, 2, "Local"), (10, 0, "Parent"), (13, 12, "Annex")] {
        assert_eq!(list[index].references[0].target, Ok(def));
        let Atom::Duty { actor, .. } = &list[index].atoms[0] else {
            panic!()
        };
        assert_eq!(actor, expected);
    }
    assert!(matches!(
        list[8].diagnostics.as_slice(),
        [Diagnostic::AmbiguousShadow(_)]
    ));
    assert!(matches!(
        list[11].diagnostics.as_slice(),
        [Diagnostic::UndefinedTerm(_)]
    ));
    assert!(list[8].atoms.is_empty());
    assert!(report.evidence.graph.contains("ambiguous_shadow"));
    assert!(report.evidence.graph.contains("undefined_term"));
    assert_eq!(list[13].anchor.source, 1);
    assert_eq!(
        report.inventory.text(&list[13].anchor),
        Some("O({buyer}, pay, [1,3])")
    );
}

#[test]
fn cycles_stop_before_lowering_and_missing_targets_stay_visible() {
    let r =
        room("cl_x: O(A, buy, [1,2]) overrides cl_y\ncl_y: notwithstanding cl_x, F(A, buy, [1,2])");
    let NormOutcome::Unresolved(inv) = analyze(&r, &mut fuel()).unwrap() else {
        panic!()
    };
    assert!(
        inv.clauses
            .iter()
            .all(|c| c.diagnostics.contains(&Diagnostic::PriorityCycle))
    );
    assert_eq!(inv.coverage.out_of_fragment, 2);
    let r = room("cl_x: O(A, buy, [1,2]) overrides cl_y\ncl_z: see cl_unknown\ncl_k: see cl_x");
    let report = checked(&r);
    assert_eq!(report.inventory.coverage.out_of_fragment, 3);
    assert!(report.evidence.graph.contains("dangling_override"));
    assert!(report.evidence.graph.contains("dangling_reference"));
    assert!(report.evidence.graph.contains("\"to_clause_id\":\"cl_x\""));
    assert!(report.instance.rows().is_empty());
}

#[test]
fn exact_types_and_strict_inequality() {
    let mut r = room(
        "value > 1/3\nvalue < 2/3\nflag = true\nday >= 2024-02-29\nphase != complete\nphase = stage\ncount >= 0",
    );
    let enum_ty = Type::Enum {
        domain: Some("phase".into()),
        values: ["complete".to_owned(), "open".to_owned()].into(),
    };
    r.variables = [
        ("value".into(), Type::Real),
        ("flag".into(), Type::Bool),
        ("day".into(), Type::TimeDay),
        ("phase".into(), enum_ty.clone()),
        ("stage".into(), enum_ty),
        ("count".into(), Type::Int),
    ]
    .into();
    let report = checked(&r);
    assert_eq!(report.inventory.coverage.formalized, 7);
    assert!(matches!(report.analysis.answers[0], Answer::Sat { .. }));
    assert!(report.evidence.graph.contains("\"strict\":true"));
    if let Some(Type::Enum { domain, .. }) = r.variables.get_mut("stage") {
        *domain = Some("another".into());
    }
    let report = checked(&r);
    assert_eq!(report.inventory.coverage.out_of_fragment, 1);
    assert!(report.inventory.clauses[5].atoms.is_empty());
}

#[test]
fn invalid_literals_and_sparse_columns_never_become_axioms() {
    let mut r = room(
        "n <= -0\nx = 2/4\nx <= 2/4\nx = 1/1\nn = 1/2\n0x < 1\nx + x <= 2\nmissing >= 9\nday >= 2026-02-29\nx = 001\nflag = TRUE\nn = 170141183460469231731687303715884105728",
    );
    r.variables = [
        ("n".into(), Type::Int),
        ("x".into(), Type::Real),
        ("day".into(), Type::TimeDay),
        ("flag".into(), Type::Bool),
    ]
    .into();
    let report = checked(&r);
    assert_eq!(report.inventory.coverage.out_of_fragment, 12);
    assert!(report.instance.rows().is_empty());
    assert!(
        report
            .inventory
            .clauses
            .iter()
            .all(|c| !c.diagnostics.is_empty())
    );
    assert!(matches!(
        report.inventory.clauses[7].diagnostics[0],
        Diagnostic::UnknownVariable(_)
    ));
}

#[test]
fn context_and_date_boundaries() {
    let mut r = room("if ready then O(Worker, send, [1,2])");
    r.variables.insert("ready".into(), Type::Bool);
    assert_eq!(analyze(&r, &mut fuel()).err(), Some(Error::InvalidContext));
    r.baseline.text_date = Some(Date::new("2026-11-01").unwrap());
    r.contexts.insert(
        "pre".into(),
        vec![Event {
            day: Date::new("2026-10-01").unwrap(),
            name: "open".into(),
            facts: [("ready".into(), "true".into())].into(),
            guards: vec![],
        }],
    );
    assert_eq!(analyze(&r, &mut fuel()).err(), Some(Error::InvalidContext));
    r.effective_date = Date::new("0000-01-01").unwrap();
    assert_eq!(analyze(&r, &mut fuel()).err(), Some(Error::InvalidDate));
}

#[test]
fn combining_marks_and_non_latin_full_folds() {
    for (a, b) in [
        ("  E\u{301}cole ", "éCOLE"),
        ("a\u{301}\u{323}", "ạ\u{301}"),
        ("Å", "å"),
        ("ﬃ", "FFI"),
        ("각", "각"),
        ("ᾈ", "ἀι"),
        ("İ", "i\u{307}"),
    ] {
        assert_eq!(
            term_key(a, &mut fuel()).unwrap(),
            term_key(b, &mut fuel()).unwrap()
        );
    }
}

#[test]
fn long_interval_spends_budget_before_materializing_occurrences() {
    let mut f = Fuel::new(1 << 20, 20_000_000, 96);
    let r = room("O(A, notify, [0001-01-01, 9999-12-31])");
    assert!(matches!(analyze(&r, &mut f), Err(Error::Budget(_))));
    assert_eq!(f.depth(), 0);
}

#[test]
fn distinct_line_selections_can_share_a_legal_address() {
    let r = room("unmarked paragraph\r\n\n  more words  \r\n");
    let report = checked(&r);
    let a = &report.inventory.clauses[0].anchor;
    let b = &report.inventory.clauses[1].anchor;
    assert_eq!(a.address, b.address);
    assert_ne!(a.selection.locator(), b.selection.locator());
    assert_eq!(report.inventory.text(b), Some("more words"));
}

#[test]
fn repeated_amendment_keeps_the_chain_refusal() {
    let mut r = room("1. Heading. Pay now.");
    let a = Amendment {
        document: Document::new(
            SourceId::new("first.txt").unwrap(),
            "No text changes.".into(),
        ),
        number: AmendmentNumber::new(1),
        effective: Effective::On(Date::new("2026-11-01").unwrap()),
        cites: vec![],
        instructions: vec![],
    };
    r.amendments = vec![a.clone(), a];
    assert!(matches!(
        analyze(&r, &mut fuel()),
        Ok(NormOutcome::BlockedConsolidation { .. })
    ));
}

#[test]
fn scoped_numeric_terms_bind_exact_rationals() {
    let mut r = room(
        "define {rate} = 3/5\nx <= {RATE}\n# Region\ndefine {rate} = 2/3\nx < {Rate}\n# Standard\nx >= {rate}",
    );
    r.variables.insert("x".into(), Type::Real);
    let report = checked(&r);
    assert_eq!(report.inventory.coverage.scope(), AnalysisScope::AllClauses);
    for (i, n, d) in [(1, 3, 5), (4, 2, 3), (6, -3, 5)] {
        let Atom::Linear { rhs, .. } = report.inventory.clauses[i].atoms[0] else {
            panic!()
        };
        assert_eq!((rhs.num, rhs.den), (n, d));
    }
}
