use std::{io::Write, sync::Mutex};
use weavon_again::*;

fn record(r: Rollover) -> Rollover {
    static LOCK: Mutex<()> = Mutex::new(());
    let line = r.resolution.to_jsonl();
    assert_eq!(line.lines().count(), 1);
    assert_eq!(line, format!("{}\n", r.resolution.to_json()));
    let graph = r.graph.to_json();
    if let Some(folder) = std::env::var_os("AGAIN_RECORDS") {
        let _lock = LOCK.lock().unwrap();
        for (name, body) in [("resolution", line.trim_end()), ("number_graph", &graph)] {
            let file = std::path::Path::new(&folder).join(format!("{name}.jsonl"));
            let mut output = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .unwrap();
            writeln!(output, "{body}").unwrap();
        }
    }
    r
}
fn rev(file: &str, period: usize) -> Revision {
    Revision::new(file, format!("{file} {period}").as_bytes(), "office-edit-1").unwrap()
}
fn n(raw: &str) -> Number {
    Number::parse(raw, Unit::Dimensionless, 0).unwrap()
}
fn slot(p: usize, raw: &str) -> Slot {
    Slot::new(rev("report", p), "sales", 4, "Sales", Target::Level, n(raw)).unwrap()
}
fn val(raw: &str) -> Cell {
    Cell::Value(n(raw))
}
fn labels(names: &[&str]) -> Vec<Vec<String>> {
    names.iter().map(|s| vec![s.to_string()]).collect()
}
fn grid(p: usize, rows: &[&str], cols: &[&str], cells: Vec<Vec<Cell>>) -> Workbook {
    let sheet = Sheet::new("Data", (3, 2), labels(rows), labels(cols), cells).unwrap();
    Workbook::new(rev("book", p), &format!("P{p}"), vec![sheet]).unwrap()
}
fn book(p: usize, x: Cell, y: Cell) -> Workbook {
    grid(p, &["Sales", "Ads"], &["Actual"], vec![vec![x], vec![y]])
}
fn key() -> SemanticKey {
    SemanticKey {
        sheet: "Data".into(),
        row_label_path: vec!["Sales".into()],
        col_label_path: vec!["Actual".into()],
    }
}
fn pair<'a>(report: &'a Slot, workbook: &'a Workbook) -> Pair<'a> {
    Pair { report, workbook }
}
fn run(history: &[Pair<'_>], b: &Workbook, c: Option<&ConfirmedBinding>) -> Rollover {
    record(rollover(
        history,
        b,
        c,
        history.last().unwrap().report.revision(),
        b.revision(),
    ))
}
fn refused(r: &Rollover, code: &str) {
    let Resolution::Refused(reason) = &r.resolution else {
        panic!("expected {code}, received {:?}", r.resolution)
    };
    assert_eq!(reason.code(), code);
    assert!(r.flips.is_empty());
}
fn unique(r: &Rollover) -> &Proposal {
    let Resolution::Unique(p) = &r.resolution else {
        panic!("expected unique, received {:?}", r.resolution)
    };
    p
}
#[test]
fn decoy_diverges_after_the_first_period() {
    let slots = [
        slot(1, "10").in_text("Sales reached 10.", 14).unwrap(),
        slot(2, "11"),
        slot(3, "12"),
        slot(4, "13"),
    ];
    let books = [
        book(1, val("10"), val("10")),
        book(2, val("11"), val("9")),
        book(3, val("12"), val("8")),
        book(4, val("13"), val("7")),
    ];
    let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
    let current = book(5, val("14"), val("99"));
    for count in 1..=3 {
        let result = run(&history[..count], &current, None);
        let Resolution::Ask(candidates) = result.resolution else {
            panic!("silent decoy")
        };
        assert_eq!(candidates.len(), if count == 1 { 2 } else { 1 });
        assert_eq!(candidates[0].binding().key(), &key());
        assert_eq!(candidates[0].replacement(), "14");
        assert!(candidates[0].quotes().any(|s| s == "Sales reached 10."));
        assert!(candidates[0].quotes().any(|s| s == "10"));
        assert!(candidates[0].quotes().any(|s| s == "14"));
    }
    let r = run(&history, &current, None);
    assert_eq!(unique(&r).binding().independent_matches(), 3);
}
#[test]
fn single_and_double_ask_even_with_one_exact_match() {
    let (s, t) = (slot(1, "10"), slot(2, "11"));
    let (a, b, c) = (
        book(1, val("10"), val("20")),
        book(2, val("11"), val("22")),
        book(3, val("12"), val("24")),
    );
    let history = [pair(&s, &a), pair(&t, &b)];
    for i in 1..=2 {
        assert!(matches!(run(&history[..i],&c,None).resolution,Resolution::Ask(v) if v.len()==1))
    }
    assert!(matches!(
        run(&[history[0], history[1], history[0]], &c, None).resolution,
        Resolution::Ask(_)
    ));
    let clone = Workbook::new(
        a.revision().clone(),
        "P4",
        vec![
            Sheet::new(
                "Data",
                (3, 2),
                labels(&["Sales", "Ads"]),
                labels(&["Actual"]),
                vec![vec![val("10")], vec![val("20")]],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    assert!(matches!(
        run(
            &[history[0], history[1], pair(&slot(4, "10"), &clone)],
            &c,
            None
        )
        .resolution,
        Resolution::Ask(_)
    ));
}
#[test]
fn persistent_ambiguity_and_explicit_choice() {
    let slots = [slot(1, "10"), slot(2, "11"), slot(3, "12")];
    let books = [
        book(1, val("10"), val("10")),
        book(2, val("11"), val("11")),
        book(3, val("12"), val("12")),
    ];
    let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
    let current = book(4, val("21"), val("29"));
    assert!(matches!(run(&history,&current,None).resolution,Resolution::Ask(v) if v.len()==2));
    let b = ConfirmedBinding::confirm(history[0], &key()).unwrap();
    assert_eq!(
        unique(&run(&history, &current, Some(&b))).replacement(),
        "21"
    );
    assert_eq!(
        unique(&run(&history[2..], &current, Some(&b))).replacement(),
        "21"
    );
    let only = book(4, val("21"), Cell::Stale);
    assert!(matches!(run(&history,&only,None).resolution,Resolution::Ask(v) if v.len()==1));
}
#[test]
fn three_unique_pairs_flag_only_the_flipped_clause() {
    let slots = [
        slot(1, "10"),
        slot(2, "11"),
        slot(3, "12")
            .in_text("Sales rose to 12 but costs fell to 6.", 14)
            .unwrap(),
    ];
    let books = [
        book(1, val("10"), val("7")),
        book(2, val("11"), val("6")),
        book(3, val("12"), val("6")),
    ];
    let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
    let r = run(&history, &book(4, Cell::Evaluated(n("8")), val("6")), None);
    assert_eq!(unique(&r).replacement(), "8");
    assert_eq!(unique(&r).binding().independent_matches(), 3);
    assert_eq!(r.flips.len(), 1);
    assert_eq!(r.flips[0].old_delta.unwrap().amount(), 1);
    assert_eq!(r.flips[0].new_delta.amount(), -4);
    assert_eq!(r.flips[0].cue, "rose");
    assert!(r.graph.to_json().contains("xlsx_formula_evaluated"));
    assert!(
        run(&history, &book(4, val("15"), val("6")), None)
            .flips
            .is_empty()
    );
}
#[test]
fn saved_confirmation_rechecks_evidence() {
    let s = slot(1, "10");
    let a = book(1, val("10"), val("9"));
    let original = pair(&s, &a);
    let b = ConfirmedBinding::confirm(original, &key()).unwrap();
    let json = b.to_json();
    let restored = ConfirmedBinding::from_json(&json, original).unwrap();
    assert_eq!(restored, b);
    assert_eq!(restored.to_json(), json);
    for invalid in [
        json.replace("Sales", "Profit"),
        json.replace("Actual", "Previous"),
        json.replace("version\":1", "version\":1,\"version\":1"),
        format!("{json}[]"),
        json.replace("version\":1", "version\":NaN"),
    ] {
        assert_eq!(
            ConfirmedBinding::from_json(&invalid, original),
            Err(Error::Binding)
        );
    }
    assert_eq!(
        ConfirmedBinding::from_json(&json, pair(&slot(2, "10"), &a)),
        Err(Error::Binding)
    );
    refused(
        &run(
            &[pair(&slot(2, "10"), &a)],
            &book(2, val("13"), val("9")),
            Some(&b),
        ),
        "E_ADDRESS_STALE",
    );
    assert!(ConfirmedBinding::confirm(pair(&slot(1, "9"), &a), &key()).is_err());
}
#[test]
fn stale_live_revisions_are_never_eligible() {
    let s = slot(1, "10");
    let a = book(1, val("10"), val("9"));
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    let c = book(2, val("15"), val("9"));
    let changed = Revision::new("report", b"report 1", "v2").unwrap();
    for (r, w) in [
        (&rev("report", 2), c.revision()),
        (s.revision(), &rev("book", 3)),
        (&changed, c.revision()),
    ] {
        refused(
            &record(rollover(&[p], &c, Some(&b), r, w)),
            "E_ADDRESS_STALE",
        )
    }
    refused(
        &record(rollover(&[], &c, None, s.revision(), c.revision())),
        "E_SOURCE_MISSING",
    );
    refused(&run(&[p], &a, None), "E_ADDRESS_STALE");
}
#[test]
fn every_structural_change_expires_the_confirmation() {
    let s = slot(1, "10");
    let a = grid(
        1,
        &["Sales", "Ads"],
        &["Actual", "Prior"],
        vec![vec![val("10"), val("6")], vec![val("8"), val("9")]],
    );
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    let rows = &["Sales", "Ads"][..];
    let cols = &["Actual", "Prior"][..];
    for (r, c, code) in [
        (&["Revenue", "Ads"][..], cols, "E_SOURCE_MISSING"),
        (rows, &["Current", "Prior"][..], "E_SOURCE_MISSING"),
        (&["Sales", "Ads", "Extra"][..], cols, "E_NO_MATCH"),
        (&["Ads", "Sales"][..], cols, "E_NO_MATCH"),
        (&["Sales"][..], cols, "E_NO_MATCH"),
        (rows, &["Actual", "Extra", "Prior"][..], "E_NO_MATCH"),
        (rows, &["Prior", "Actual"][..], "E_NO_MATCH"),
        (rows, &["Actual"][..], "E_NO_MATCH"),
        (&["Sales", "Sales"][..], cols, "E_AMBIGUOUS"),
        (rows, &["Actual", "Actual"][..], "E_AMBIGUOUS"),
    ] {
        let next = grid(2, r, c, vec![vec![val("25"); c.len()]; r.len()]);
        refused(&run(&[p], &next, Some(&b)), code);
    }
}
#[test]
fn display_drift_and_untrusted_values() {
    let s = slot(1, "10");
    let a = book(1, val("10"), val("9"));
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    for (cell, code) in [
        (
            Cell::Value(Number::parse("5%", Unit::Percent, 0).unwrap()),
            "E_NO_MATCH",
        ),
        (
            Cell::Value(Number::parse("1", Unit::Dimensionless, 3).unwrap()),
            "E_NO_MATCH",
        ),
        (val("10.0"), "E_NO_MATCH"),
        (val("(10)"), "E_NO_MATCH"),
        (
            Cell::Value(
                n("10")
                    .with_value(Decimal::new(10, 0).unwrap(), Rounding::HalfEven)
                    .unwrap(),
            ),
            "E_NO_MATCH",
        ),
        (Cell::Stale, "E_STALE_CACHE"),
        (Cell::Unevaluated, "E_FORMULA_UNEVALUATED"),
        (Cell::Blank, "E_SOURCE_MISSING"),
    ] {
        let c = book(2, cell, val("10"));
        for confirmation in [None, Some(&b)] {
            refused(&run(&[p], &c, confirmation), code)
        }
    }
    refused(
        &run(
            &[pair(&slot(1, "10.0"), &a)],
            &book(2, val("3"), val("8")),
            Some(&b),
        ),
        "E_NO_MATCH",
    );
}
#[test]
fn typed_and_disguised_attestation_targets() {
    let a = book(1, val("10"), val("9"));
    let c = book(2, val("12"), val("8"));
    for (target, label, code) in [
        (Target::Signature, "Name", "E_SIGNATURE_FORBIDDEN"),
        (Target::DateSigned, "Date", "E_ATTESTATION_REQUIRED"),
        (Target::Consent, "Box", "E_ATTESTATION_REQUIRED"),
        (Target::Attestation, "Question", "E_ATTESTATION_REQUIRED"),
        (Target::Level, "TaxpayerSignature1", "E_SIGNATURE_FORBIDDEN"),
        (Target::Table, "DATE_SIGNED", "E_SIGNATURE_FORBIDDEN"),
        (
            Target::Level,
            "I accept these terms",
            "E_ATTESTATION_REQUIRED",
        ),
        (Target::Level, "Initial each page", "E_SIGNATURE_FORBIDDEN"),
        (Target::Level, "Certified by", "E_ATTESTATION_REQUIRED"),
        (Target::Chart, "Jane /S/ Smith", "E_SIGNATURE_FORBIDDEN"),
    ] {
        let s = Slot::new(rev("report", 1), "field", 1, label, target, n("10")).unwrap();
        refused(&run(&[pair(&s, &a)], &c, None), code);
        assert!(ConfirmedBinding::confirm(pair(&s, &a), &key()).is_err());
    }
    for label in [
        "Middle initial",
        "Certified Mail",
        "Certified Summary of Federal Service",
    ] {
        let s = Slot::new(rev("report", 1), "field", 1, label, Target::Level, n("10")).unwrap();
        assert!(matches!(
            run(&[pair(&s, &a)], &c, None).resolution,
            Resolution::Ask(_)
        ));
    }
}
#[test]
fn explicit_formats_and_signed_changes() {
    let usd = Unit::currency("USD").unwrap();
    for (raw, unit, scale, old, new, expected) in [
        (
            "($1,234.50)",
            usd.clone(),
            6,
            "-1234500000",
            "-1578920000",
            "($1,578.92)",
        ),
        (
            "$2.1 million",
            usd.clone(),
            0,
            "2100000",
            "2510000",
            "$2.5 million",
        ),
        ("+$2.10", usd, 3, "2100", "2510", "+$2.51"),
        ("+5.1%", Unit::Percent, 0, "5.12", "-2.28", "-2.3%"),
    ] {
        let printed = Number::parse(raw, unit.clone(), scale).unwrap();
        let x = |s| Cell::Value(Number::parse(s, unit.clone(), 0).unwrap());
        let a = book(1, x(old), val("9"));
        let c = book(2, x(new), val("8"));
        let s = Slot::new(
            rev("report", 1),
            "field",
            1,
            "Sales",
            Target::Change,
            printed,
        )
        .unwrap()
        .in_text(&format!("Sales rose {raw}."), 11)
        .unwrap();
        let p = pair(&s, &a);
        let b = ConfirmedBinding::confirm(p, &key()).unwrap();
        let r = run(&[p], &c, Some(&b));
        assert_eq!(unique(&r).replacement(), expected);
        if unit == Unit::Percent {
            assert_eq!(r.flips[0].new_delta.amount(), -228)
        }
    }
}
#[test]
fn input_boundaries() {
    for name in ["", "a#b", "a\nb"] {
        assert!(Revision::new(name, b"", "v1").is_err())
    }
    for name in ["", "Data/1", "Data?", "Bad:Name", "Bad#Name"] {
        assert!(
            Sheet::new(
                name,
                (1, 1),
                labels(&["x"]),
                labels(&["y"]),
                vec![vec![val("1")]]
            )
            .is_err()
        )
    }
    assert!(
        Sheet::new(
            "Data",
            (usize::MAX, 1),
            labels(&["x"]),
            labels(&["y"]),
            vec![vec![val("1")]]
        )
        .is_err()
    );
    assert!(slot(1, "1").in_text("é1", 1).is_err());
    assert!(slot(1, "1").in_text("2", 0).is_err());
}

#[path = "rollover/series.rs"]
mod series;

#[test]
fn atomic_block_edits_preserve_prose_and_check_both_revisions() {
    let text = "Sales rose to 10 and costs fell to 9.";
    let sales = slot(1, "10").in_text(text, 14).unwrap();
    let cost = Slot::new(rev("report", 1), "cost", 4, "Ads", Target::Level, n("9"))
        .unwrap()
        .in_text(text, 35)
        .unwrap();
    let a = book(1, val("10"), val("9"));
    let b = book(2, val("4"), val("123"));
    let sales_pair = pair(&sales, &a);
    let cost_pair = pair(&cost, &a);
    let sales_choice = ConfirmedBinding::confirm(sales_pair, &key()).unwrap();
    let cost_choice = ConfirmedBinding::confirm(
        cost_pair,
        &SemanticKey {
            row_label_path: vec!["Ads".into()],
            ..key()
        },
    )
    .unwrap();
    let first = run(&[sales_pair], &b, Some(&sales_choice));
    let second = run(&[cost_pair], &b, Some(&cost_choice));
    assert_eq!(first.flips[0].cue, "rose");
    assert_eq!(second.flips[0].cue, "fell");
    let edits = [second.resolution, first.resolution];
    let apply = |text, report, book, edits: &[Resolution]| {
        apply_block(text, "report#b4", report, book, edits)
    };
    assert_eq!(
        apply(text, sales.revision(), b.revision(), &edits).unwrap(),
        "Sales rose to 4 and costs fell to 123."
    );
    let changed = rev("report", 2);
    for (block, r, w) in [
        (text, &changed, b.revision()),
        (text, sales.revision(), a.revision()),
        ("Other", sales.revision(), b.revision()),
    ] {
        assert_eq!(
            apply(block, r, w, &edits),
            Err(RefusalReason::StaleRevision)
        )
    }
    for bad in [edits[0].clone(), run(&[sales_pair], &b, None).resolution] {
        assert_eq!(
            apply(
                text,
                sales.revision(),
                b.revision(),
                &[edits[0].clone(), bad]
            ),
            Err(RefusalReason::AmbiguousMatch)
        );
    }
}
#[test]
fn unsigned_magnitude_preserves_the_sign_in_provenance() {
    let pct = |s| Number::parse(s, Unit::Percent, 0).unwrap();
    let s = Slot::new(
        rev("report", 1),
        "sales",
        4,
        "Sales",
        Target::Magnitude,
        pct("4%"),
    )
    .unwrap()
    .in_text("Sales fell by 4%.", 14)
    .unwrap();
    let a = book(1, Cell::Value(pct("-4%")), val("9"));
    let c = book(2, Cell::Value(pct("+3%")), val("8"));
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    let r = run(&[p], &c, Some(&b));
    assert_eq!(unique(&r).replacement(), "3%");
    assert_eq!(r.flips[0].old_delta.unwrap().amount(), -4);
    assert_eq!(r.flips[0].new_delta.amount(), 3);
    assert_eq!(r.flips[0].new_quote, "+3%");
}
#[test]
fn confirmation_cannot_move_to_an_equal_decoy() {
    let s = slot(1, "10");
    let a = book(1, val("10"), val("10"));
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    let changed = b.to_json().replace("[\"Sales\"]", "[\"Ads\"]");
    assert_eq!(
        ConfirmedBinding::from_json(&changed, p),
        Err(Error::Binding)
    );
}
#[test]
fn benchmark_and_period_directions_are_distinct() {
    let text = "Sales of 10 exceeded the budget.";
    let s = slot(1, "10")
        .in_text(text, 9)
        .unwrap()
        .against(n("7"))
        .unwrap();
    let a = book(1, val("10"), val("1"));
    let p = pair(&s, &a);
    let b = ConfirmedBinding::confirm(p, &key()).unwrap();
    let lower = run(&[p], &book(2, val("8"), val("1")), Some(&b));
    assert!(lower.flips.is_empty());
    let lost = run(&[p], &book(2, val("6"), val("1")), Some(&b));
    assert_eq!(lost.flips[0].old_delta.unwrap().amount(), 3);
    assert_eq!(lost.flips[0].new_delta.amount(), -1);
}
#[test]
fn partial_numbers_are_never_editable() {
    for (text, index) in [
        ("100", 0),
        ("110", 1),
        ("10.5", 0),
        ("10,500", 0),
        ("-10", 1),
        ("10%", 0),
        ("$10", 1),
    ] {
        assert!(slot(1, "10").in_text(text, index).is_err());
    }
}
#[test]
fn stable_keys_allow_coordinate_shifts_and_nested_labels() {
    let sheet = |origin, raw| {
        Sheet::new(
            "Data",
            origin,
            vec![
                vec!["Sales".into(), "Net".into()],
                vec!["Ads".into(), "Net".into()],
            ],
            labels(&["Actual"]),
            vec![vec![val(raw)], vec![val("7")]],
        )
        .unwrap()
    };
    let first = sheet((3, 2), "10");
    let key = first.key(0, 0).unwrap();
    let old = Workbook::new(rev("book", 1), "P1", vec![first]).unwrap();
    let new = Workbook::new(rev("book", 2), "P2", vec![sheet((1048575, 16384), "30")]).unwrap();
    let s = slot(1, "10");
    let p = pair(&s, &old);
    let b = ConfirmedBinding::confirm(p, &key).unwrap();
    let r = run(&[p], &new, Some(&b));
    assert_eq!(unique(&r).replacement(), "30");
    assert!(r.resolution.to_json().contains("book#Data/XFD1048575"));
}

#[test]
fn wire_escapes_labels_and_keeps_exact_amounts() {
    let s = Slot::new(
        rev("résumé.docx", 1),
        "past-0",
        4,
        "Sales \"net\"\nQ1",
        Target::Level,
        n("10"),
    )
    .unwrap()
    .in_text("Sales\u{2028}10", 8)
    .unwrap();
    let make = |p, raw| grid(p, &["North \"A\"\n📈"], &["Actual"], vec![vec![val(raw)]]);
    let a = make(1, "10");
    let p = pair(&s, &a);
    let source = SemanticKey {
        row_label_path: vec!["North \"A\"\n📈".into()],
        ..key()
    };
    let b = ConfirmedBinding::confirm(p, &source).unwrap();
    assert_eq!(ConfirmedBinding::from_json(&b.to_json(), p).unwrap(), b);
    let c = make(2, "9007199254740993");
    let result = run(&[p], &c, Some(&b));
    assert_eq!(unique(&result).replacement(), "9007199254740993");
    assert!(
        result
            .resolution
            .to_json()
            .contains("\"amount_i128\":\"9007199254740993\"")
    );
    assert!(result.resolution.to_json().contains("\\u2028"));
}

#[test]
fn inconsistent_histories_do_not_prove_a_binding() {
    let s = [slot(1, "10"), slot(2, "11"), slot(3, "12")];
    let a = book(1, val("10"), val("20"));
    let b = book(2, val("11"), val("20"));
    let c = book(3, val("20"), val("12"));
    let d = book(4, val("18"), val("25"));
    let changed = book(3, val("12.0"), val("20"));
    for last in [&c, &changed] {
        refused(
            &run(
                &[pair(&s[0], &a), pair(&s[1], &b), pair(&s[2], last)],
                &d,
                None,
            ),
            "E_NO_MATCH",
        );
    }
    let empty = Workbook::new(rev("empty", 1), "P1", vec![]).unwrap();
    refused(&run(&[pair(&s[0], &empty)], &d, None), "E_SOURCE_MISSING");
}

#[path = "rollover/review.rs"]
mod review;
