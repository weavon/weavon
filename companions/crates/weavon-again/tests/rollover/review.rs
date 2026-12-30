use super::*;

#[test]
fn m1_unknown_competitors_prevent_discovery() {
    for (unknown, code) in [
        (Cell::Stale, "E_STALE_CACHE"),
        (Cell::Unevaluated, "E_FORMULA_UNEVALUATED"),
        (Cell::BudgetExhausted, "E_FORMULA_BUDGET"),
    ] {
        let slots = [slot(1, "100"), slot(2, "110"), slot(3, "120")];
        let books = [
            book(1, unknown.clone(), val("100")),
            book(2, unknown.clone(), val("110")),
            book(3, unknown.clone(), val("120")),
        ];
        let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
        let current = book(4, Cell::Evaluated(n("130")), val("999"));
        let result = run(&history, &current, None);
        refused(&result, code);
        let first = book(1, val("100"), unknown);
        refused(&run(&[pair(&slots[0], &first)], &current, None), code);
    }
}

#[test]
fn m2_disguised_fields_cannot_be_confirmed_or_applied() {
    let labels = [
        "Si\u{2066}gnature",
        "Si\u{2067}gnature",
        "Si\u{2068}gnature",
        "Si\u{2069}gnature",
        "Si\u{061c}gnature",
        "Si\u{fe0f}gnature",
        "Si\u{1dc0}gnature",
        "Sígnature",
        "Si\u{301}gnature",
        "Sіgnature",
        "Cоnsent",
        "Nоtary",
        "Wіtness",
        "S I G N A T U R E",
        "S.I.G.",
        "I N I T I A L S",
        "C O N S E N T",
        "X ——————",
        "X ------",
        "Witnessed by",
        "Attested by",
        "Declared by",
        "Consented by",
        "Initialing box",
        "Notarised by",
        "Notarization date",
        "I, the applicant, hereby affirm",
        "I, John Doe, hereby swear",
        "Acknowledged and agreed",
        "Agreed to the terms",
        "Accepted the conditions",
    ];
    let books = [
        book(1, val("10"), val("20")),
        book(2, val("11"), val("21")),
        book(3, val("12"), val("22")),
    ];
    let current = book(4, val("13"), val("23"));
    let mut missed = vec![];
    for label in labels {
        let first = Slot::new(rev("report", 1), "field", 1, label, Target::Level, n("10")).unwrap();
        let block = format!("{label}: 12");
        let slots = [
            slot(1, "10"),
            slot(2, "11"),
            slot(3, "12").in_text(&block, block.len() - 2).unwrap(),
        ];
        let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
        let result = run(&history, &current, None);
        let forbidden = |r| {
            matches!(
                r,
                RefusalReason::SignatureOrAttestationForbidden | RefusalReason::AttestationRequired
            )
        };
        if !ConfirmedBinding::confirm(pair(&first, &books[0]), &key()).is_err_and(forbidden)
            || !matches!(&result.resolution,Resolution::Refused(r) if forbidden(r.reason()))
            || !apply_block(
                &block,
                &slots[2].locator(),
                slots[2].revision(),
                current.revision(),
                &[result.resolution],
            )
            .is_err_and(forbidden)
        {
            missed.push(label);
        }
    }
    assert!(missed.is_empty(), "{} missed {missed:?}", missed.len());
}

fn snapshot(p: usize, period: &str, key: &SemanticKey, raw: &str) -> Workbook {
    let sheet = Sheet::new(
        &key.sheet,
        (1, 1),
        vec![key.row_label_path.clone()],
        vec![key.col_label_path.clone()],
        vec![vec![val(raw)]],
    )
    .unwrap();
    Workbook::new(rev("book", p), period, vec![sheet]).unwrap()
}

#[test]
fn m3_each_workbook_label_can_forbid_a_binding() {
    for (source, code) in [
        (
            SemanticKey {
                sheet: "Signatures".into(),
                ..key()
            },
            "E_SIGNATURE_FORBIDDEN",
        ),
        (
            SemanticKey {
                row_label_path: vec!["Taxpayer Signature".into(), "Net".into()],
                ..key()
            },
            "E_SIGNATURE_FORBIDDEN",
        ),
        (
            SemanticKey {
                col_label_path: vec!["Actual".into(), "Date Signed".into()],
                ..key()
            },
            "E_SIGNATURE_FORBIDDEN",
        ),
        (
            SemanticKey {
                col_label_path: vec!["Cоnsent".into()],
                ..key()
            },
            "E_ATTESTATION_REQUIRED",
        ),
    ] {
        let s = slot(1, "10");
        let old = snapshot(1, "Q1", &source, "10");
        let new = snapshot(2, "Q2", &source, "11");
        let p = pair(&s, &old);
        let r = run(&[p], &new, None);
        refused(&r, code);
        let Resolution::Refused(reason) = r.resolution else {
            unreachable!()
        };
        assert_eq!(ConfirmedBinding::confirm(p, &source), Err(reason.reason()));
    }
}

#[test]
fn m4_a_confirmation_cannot_be_its_own_destination() {
    let original = snapshot(1, "Q1 2026", &key(), "10");
    let saved = ConfirmedBinding::confirm(pair(&slot(1, "10"), &original), &key()).unwrap();
    let s = slot(2, "11");
    let other = snapshot(2, "Q2 2026", &key(), "11");
    for current in [
        &original,
        &snapshot(3, "q1 \u{2066} 2026", &key(), "12"),
        &snapshot(1, "Q3", &key(), "10"),
    ] {
        refused(
            &run(&[pair(&s, &other)], current, Some(&saved)),
            "E_ADDRESS_STALE",
        );
    }
}

#[test]
fn m4_period_aliases_do_not_add_support_or_hide_revisions() {
    let a = snapshot(1, "Q1 2026", &key(), "10");
    let b = snapshot(2, "q1 2026", &key(), "10");
    let c = snapshot(3, "Q\u{200b}1   2026", &key(), "10");
    let current = snapshot(4, "Q2 2026", &key(), "11");
    let slots = [slot(1, "10"), slot(2, "10"), slot(3, "10")];
    let past = [
        pair(&slots[0], &a),
        pair(&slots[1], &b),
        pair(&slots[2], &c),
    ];
    let r = run(&past, &current, None);
    assert!(
        matches!(r.resolution, Resolution::Ask(ref v) if v[0].binding().independent_matches()==1),
        "{}",
        r.resolution.to_json()
    );
    let saved = ConfirmedBinding::confirm(past[0], &key()).unwrap();
    let changed = slot(5, "11");
    refused(
        &run(&[pair(&changed, &b)], &current, Some(&saved)),
        "E_ADDRESS_STALE",
    );
    refused(&run(&past[1..2], &current, Some(&saved)), "E_ADDRESS_STALE");
    refused(&run(&past[..1], &c, None), "E_ADDRESS_STALE");
}

#[test]
fn m6_a_slot_must_cover_the_whole_number() {
    let mut accepted = vec![];
    for (text, raw, unit) in [
        ("Net loss was (10).", "10", Unit::Dimensionless),
        ("- 10", "10", Unit::Dimensionless),
        ("$ 10", "10", Unit::Dimensionless),
        ("USD 10", "10", Unit::Dimensionless),
        ("10e6", "10", Unit::Dimensionless),
        ("$10 million", "$10", Unit::currency("USD").unwrap()),
        ("10k", "10", Unit::Dimensionless),
        ("10M", "10", Unit::Dimensionless),
        ("10 percentage points", "10", Unit::Percent),
    ] {
        let s = Slot::new(
            rev("report", 1),
            "sales",
            1,
            "Sales",
            Target::Level,
            Number::parse(raw, unit, 0).unwrap(),
        )
        .unwrap();
        if !matches!(s.in_text(text, text.find(raw).unwrap()), Err(Error::Input)) {
            accepted.push(text);
        }
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn d1_fine_zero_in_a_story_does_not_refuse_an_edit() {
    let s = slot(1, "0").in_text("Sales rose to 0.", 14).unwrap();
    let zero = n("0")
        .with_value(Decimal::new(0, -30).unwrap(), Rounding::HalfAway)
        .unwrap();
    let a = book(1, Cell::Value(zero), val("1"));
    let b = book(2, val("100000000000"), val("1"));
    let p = pair(&s, &a);
    let saved = ConfirmedBinding::confirm(p, &key()).unwrap();
    assert_eq!(
        unique(&run(&[p], &b, Some(&saved))).replacement(),
        "100000000000"
    );
}

#[test]
fn d2_equivalent_label_paths_are_ambiguous() {
    let s = slot(1, "10");
    for (rows, cols) in [
        (vec!["Sales", "Sales ", "Sales\u{200b}"], vec!["Actual"]),
        (vec!["Sales"], vec!["Actual", "Act\u{2066}ual"]),
        (vec!["Net Sales", "Net  Sales"], vec!["Actual"]),
    ] {
        let a = grid(
            1,
            &rows,
            &cols,
            vec![vec![val("10"); cols.len()]; rows.len()],
        );
        let source = SemanticKey {
            row_label_path: vec![rows[0].into()],
            ..key()
        };
        let p = pair(&s, &a);
        assert_eq!(
            ConfirmedBinding::confirm(p, &source),
            Err(RefusalReason::AmbiguousMatch)
        );
        refused(
            &run(&[p], &book(2, val("11"), val("1")), None),
            "E_AMBIGUOUS",
        );
    }
}

#[test]
fn d4_ordinary_financial_prose_allows_rollover() {
    for text in [
        "Revenue rose 10 after signing a new customer contract.",
        "Sales of road signs grew to 10.",
        "Higher orders were a sign of recovery at 10.",
    ] {
        let s = slot(1, "10")
            .in_text(text, text.find("10").unwrap())
            .unwrap();
        let a = book(1, val("10"), val("1"));
        let p = pair(&s, &a);
        let saved = ConfirmedBinding::confirm(p, &key()).unwrap();
        let result = run(&[p], &book(2, val("11"), val("1")), Some(&saved));
        assert_eq!(unique(&result).replacement(), "11");
        assert!(result.flips.is_empty(), "{:?}", result.flips);
    }
}

#[test]
fn m8_formula_budget_has_a_distinct_wire_reason() {
    let s = slot(1, "10");
    let a = book(1, val("10"), val("1"));
    let p = pair(&s, &a);
    let saved = ConfirmedBinding::confirm(p, &key()).unwrap();
    let current = book(2, Cell::BudgetExhausted, val("1"));
    for confirmation in [None, Some(&saved)] {
        let result = run(&[p], &current, confirmation);
        refused(&result, "E_FORMULA_BUDGET");
        assert!(
            result
                .resolution
                .to_json()
                .contains("\"reason\":\"formula_budget_exhausted\"")
        );
        assert!(
            matches!(result.resolution,Resolution::Refused(r) if r.reason()==RefusalReason::FormulaBudgetExhausted)
        );
    }
    assert_eq!(
        ConfirmedBinding::confirm(pair(&s, &current), &key()),
        Err(RefusalReason::FormulaBudgetExhausted)
    );
}

#[test]
fn m5_rollover_reports_the_claim_that_changes_sign() {
    for (noun, verb, replacement) in [("Profit", "fell", "-10"), ("Surplus", "declined", "-3")] {
        let text = format!("{noun} {verb} to 5.");
        let slots = [
            slot(1, "7"),
            slot(2, "6"),
            slot(3, "5")
                .in_text(&text, text.find('5').unwrap())
                .unwrap(),
        ];
        let books = [
            book(1, val("7"), val("17")),
            book(2, val("6"), val("16")),
            book(3, val("5"), val("15")),
        ];
        let history: Vec<_> = slots.iter().zip(&books).map(|(s, b)| pair(s, b)).collect();
        let current = book(4, val(replacement), val("1"));
        let result = run(&history, &current, None);
        assert_eq!(result.flips.len(), 1);
        assert_eq!(result.flips[0].cue, noun);
        assert_eq!(
            apply_block(
                &text,
                &slots[2].locator(),
                slots[2].revision(),
                current.revision(),
                &[result.resolution]
            )
            .unwrap(),
            format!("{noun} {verb} to {replacement}.")
        );
    }
}

#[test]
fn m7_accounting_currency_rolls_over_with_the_symbol_outside() {
    let usd = Unit::currency("USD").unwrap();
    let amount = |raw| Number::parse(raw, usd.clone(), 0).unwrap();
    let s = Slot::new(
        rev("report", 1),
        "net",
        1,
        "Net",
        Target::Level,
        amount("$(1,234.50)"),
    )
    .unwrap();
    let old = book(1, Cell::Value(amount("-1234.50")), Cell::Blank);
    let new = book(2, Cell::Value(amount("-2234.60")), Cell::Blank);
    let p = pair(&s, &old);
    let saved = ConfirmedBinding::confirm(p, &key()).unwrap();
    assert_eq!(
        unique(&run(&[p], &new, Some(&saved))).replacement(),
        "$(2,234.60)"
    );
}
