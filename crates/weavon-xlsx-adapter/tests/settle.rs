#![cfg(test)]
//! No cached value stays after a calculation, and each gap has a refusal.

use std::collections::HashMap;

use weavon_xlsx_adapter::{
    BudgetExhausted, Cell, CellAddress, CellContent, CellValue, ErrorCode, Evaluation,
    FormulaState, Number, Refusal, RefusalReason, Sheet, UnevaluatedCause, Workbook, WorkbookXml,
};

const OLD: f64 = 111.0;
const NEW: f64 = 222.0;

fn number(value: f64) -> CellValue {
    Number::new(value).unwrap().into()
}

fn at(text: &str) -> CellAddress {
    let (sheet, pos) = text.split_once('/').unwrap();
    CellAddress::new(sheet, pos.parse().unwrap())
}

fn workbook(cells: &[(&str, &str)]) -> Workbook {
    let mut sheets = Vec::<Sheet>::new();
    for (place, text) in cells {
        let CellAddress { sheet, pos } = at(place);
        let index = sheets
            .iter()
            .position(|s| s.name() == sheet)
            .unwrap_or_else(|| {
                sheets.push(Sheet::new(sheet));
                sheets.len() - 1
            });
        let cell = if text.starts_with('=') {
            CellContent::formula(text, FormulaState::Cached(number(OLD))).into()
        } else {
            Cell::from(CellValue::from(*text))
        };
        sheets[index].cells.insert(pos, cell);
    }
    let mut workbook = Workbook::default();
    for sheet in sheets {
        workbook.push(sheet).unwrap();
    }
    workbook
}

fn computed(places: &[&str]) -> Evaluation {
    Evaluation {
        values: places
            .iter()
            .map(|place| (at(place), number(NEW)))
            .collect(),
        ..Evaluation::default()
    }
}

fn state(workbook: &Workbook, place: &str) -> FormulaState {
    match workbook.content(&at(place)) {
        Some(CellContent::Formula { state, .. }) => state.clone(),
        other => panic!("{place} is not a formula: {other:?}"),
    }
}

fn codes(refusals: &[Refusal]) -> Vec<(String, &'static str)> {
    refusals
        .iter()
        .map(|refusal| (refusal.at.to_string(), refusal.code().as_str()))
        .collect()
}

fn places(refusals: &[Refusal]) -> Vec<String> {
    refusals
        .iter()
        .map(|refusal| refusal.at.to_string())
        .collect()
}

fn depends_on(origin: &str, code: ErrorCode) -> RefusalReason {
    let origin = at(origin);
    RefusalReason::DependsOn { origin, code }
}

#[test]
fn a_clean_calculation_replaces_each_cached_value() {
    let mut workbook = workbook(&[("S/A1", "Label"), ("S/A2", "=1+1"), ("S/A3", "=A2*2")]);
    assert_eq!(workbook.preflight(), []);
    assert_eq!(workbook.settle(computed(&["S/A1", "S/A2", "S/A3"])), []);
    for place in ["S/A2", "S/A3"] {
        assert_eq!(
            state(&workbook, place),
            FormulaState::Evaluated(number(NEW))
        );
        assert_eq!(workbook.trusted_value(&at(place)), Ok(Some(&number(NEW))));
    }
    assert_eq!(
        workbook.trusted_value(&at("S/A1")),
        Ok(Some(&"Label".into()))
    );
    let xml = WorkbookXml::write(&workbook).unwrap();
    assert!(!xml.calc_pr.contains("fullCalcOnLoad"));
}

#[test]
fn an_exhausted_budget_never_leaves_a_cached_value() {
    let mut workbook = workbook(&[
        ("Data/A1", "=1+1"),
        ("Data/A2", "=SUM(B1:B9)"),
        ("Data/A3", "=A2+1"),
        ("Data/A4", "=2+2"),
        ("Data/A5", "=A1"),
    ]);
    let evaluation = Evaluation {
        budget_exhausted: Some(BudgetExhausted {
            cells: vec![at("Data/A2")],
            steps_used: 1_000_000,
        }),
        ..computed(&["Data/A1", "Data/A2", "Data/A3", "Data/A5"])
    };
    let refusals = workbook.settle(evaluation);

    let budget = RefusalReason::BudgetExhausted {
        steps_used: 1_000_000,
    };
    let reasons: Vec<_> = refusals
        .iter()
        .map(|refusal| refusal.reason.clone())
        .collect();
    assert_eq!(places(&refusals), ["Data/A2", "Data/A3", "Data/A4"]);
    let downstream = depends_on("Data/A2", ErrorCode::FormulaBudget);
    assert_eq!(reasons, [budget.clone(), downstream, budget]);
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.code().as_str() == "E_FORMULA_BUDGET")
    );
    assert!(
        refusals
            .iter()
            .all(|refusal| refusal.code().reason() == "formula_budget_exhausted")
    );

    for place in ["Data/A2", "Data/A3", "Data/A4"] {
        assert_eq!(state(&workbook, place), FormulaState::StaleUncomputed);
    }
    for place in ["Data/A1", "Data/A5"] {
        assert_eq!(
            state(&workbook, place),
            FormulaState::Evaluated(number(NEW))
        );
    }
    let xml = WorkbookXml::write(&workbook).unwrap();
    assert!(!xml.sheet_data[0].contains("<v>111</v>"));
    assert!(xml.sheet_data[0].contains(r#"<c r="A3"><f>A2+1</f></c>"#));
    assert!(xml.calc_pr.contains(r#"fullCalcOnLoad="1""#));
}

#[test]
fn each_cause_from_the_engine_is_refused() {
    for cause in [
        UnevaluatedCause::VolatileUnresolved,
        UnevaluatedCause::CycleDetected,
        UnevaluatedCause::ExternalWorkbookLink,
        UnevaluatedCause::UnsupportedFunction { name: "PMT".into() },
    ] {
        let mut workbook = workbook(&[("S/A1", "=NOW()")]);
        let evaluation = Evaluation {
            unevaluated: vec![(at("S/A1"), cause.clone())],
            ..computed(&["S/A1"])
        };
        let refusals = workbook.settle(evaluation);
        assert_eq!(
            workbook.trusted_value(&at("S/A1")),
            Err(refusals[0].clone())
        );
        assert_eq!(refusals[0].reason, RefusalReason::Unevaluated(cause));
        assert_eq!(codes(&refusals), [("S/A1".into(), "E_FORMULA_UNEVALUATED")]);
        assert_eq!(state(&workbook, "S/A1"), FormulaState::StaleUncomputed);
    }
}

#[test]
fn a_formula_that_the_engine_does_not_report_is_refused() {
    let mut workbook = workbook(&[("S/A1", "=1+1"), ("S/A2", "=2+2")]);
    let refusals = workbook.settle(computed(&["S/A2"]));
    assert_eq!(places(&refusals), ["S/A1"]);
    let no_result = RefusalReason::Unevaluated(UnevaluatedCause::NoResult);
    assert_eq!(refusals[0].reason, no_result);
}

#[test]
fn each_agency_gap_is_refused_with_its_cell_and_formula_even_when_the_engine_gives_a_value() {
    let gaps = [
        ("Gaps/A1", "=SUM(Table1[Col])"),
        ("Gaps/A2", "=INDIRECT(Hidden!S8,FALSE)"),
        ("Gaps/A3", "='Monthly table (TIC)'!#REF!"),
        ("Gaps/A4", "=+\"Text\""),
        ("Gaps/A5", "=+Data!A1"),
        ("Gaps/A6", "=GETPIVOTDATA(\"x\",A9)"),
        ("Gaps/A7", "=_xlfn.REGEXEXTRACT(A9,\"x\")"),
        ("Gaps/A8", "=_xlfn.SINGLE(A9:A10)"),
    ];
    let cells = [&[("Data/A1", "Title")][..], &gaps[..]].concat();
    let mut workbook = workbook(&cells);
    let before = workbook.preflight();
    let refusals = workbook.settle(computed(&gaps.map(|(place, _)| place)));
    assert_eq!(refusals, before);

    let found: Vec<_> = refusals
        .iter()
        .map(|refusal| (refusal.at.to_string(), refusal.formula.clone()))
        .collect();
    assert_eq!(
        found,
        gaps.map(|(place, formula)| (place.into(), formula.into()))
    );
    for refusal in &refusals {
        assert_eq!(refusal.code(), ErrorCode::FormulaUnevaluated);
        let message = refusal.to_string();
        assert!(message.contains(&refusal.at.to_string()), "{message}");
        assert!(message.contains(&refusal.formula), "{message}");
        assert_eq!(
            state(&workbook, &refusal.at.to_string()),
            FormulaState::StaleUncomputed,
        );
    }
}

#[test]
fn a_refusal_reaches_each_formula_that_can_read_the_cell() {
    let cells = [
        ("In/B4", "=GETPIVOTDATA(A1)"),
        ("In/C1", "=A1"),
        ("Out/A1", "=in!B4*2"),
        ("Out/A2", "=A1+1"),
        ("Out/A3", "=SUM(IN!A1:C9)"),
        ("Out/A4", "=SUM(In!B:B)"),
        ("Out/A5", "=SUM(In!4:4)"),
        ("Out/A6", "=INDIRECT(\"In!B\"&4)"),
        ("Out/A7", "=TaxRate"),
        ("Out/A8", "=B4+In!B5+SUM(In!C1:D9)"),
        ("Out/A9", "=Missing!B4"),
    ];
    let reached = [
        "In/B4", "Out/A1", "Out/A2", "Out/A3", "Out/A4", "Out/A5", "Out/A6", "Out/A7",
    ];
    let mut workbook = workbook(&cells);
    let refusals = workbook.settle(computed(&cells.map(|(place, _)| place)));
    assert_eq!(places(&refusals), reached);
    for refusal in &refusals[1..] {
        let expected = if refusal.at == at("Out/A6") {
            RefusalReason::Unevaluated(UnevaluatedCause::VolatileUnresolved)
        } else {
            depends_on("In/B4", ErrorCode::FormulaUnevaluated)
        };
        assert_eq!(refusal.reason, expected, "{}", refusal.at);
    }
    for place in ["In/C1", "Out/A8", "Out/A9"] {
        assert_eq!(
            state(&workbook, place),
            FormulaState::Evaluated(number(NEW))
        );
    }
}

#[test]
fn defined_names_are_calculated_when_nothing_is_refused() {
    let mut workbook = workbook(&[("S/A1", "=Rate"), ("S/A2", "=A1*TaxRate")]);
    assert_eq!(workbook.settle(computed(&["S/A1", "S/A2"])), []);
}

#[test]
fn a_cycle_of_formulas_after_a_refusal_ends() {
    let mut workbook = workbook(&[("S/A1", "=A2+S!#REF!"), ("S/A2", "=A1"), ("S/A3", "=A3+A2")]);
    assert_eq!(
        places(&workbook.settle(Evaluation::default())),
        ["S/A1", "S/A2", "S/A3"]
    );
    assert_eq!(places(&workbook.preflight()), ["S/A1", "S/A2", "S/A3"]);
}

#[test]
fn unary_plus_uses_the_value_that_the_cell_has_now() {
    let refused = |content: CellContent, values: HashMap<CellAddress, CellValue>| {
        let mut workbook = workbook(&[("S/B1", "=+A3")]);
        let a3 = at("S/A3").pos;
        let mut sheet = workbook.sheet_mut("s").unwrap();
        sheet.cells.insert(a3, content.into());
        let evaluation = Evaluation {
            values,
            ..computed(&[])
        };
        !workbook.settle(evaluation).is_empty()
    };
    let values = |a3: CellValue| HashMap::from([(at("S/A3"), a3), (at("S/B1"), number(NEW))]);
    let cached = |value| CellContent::formula("C1", FormulaState::Cached(value));

    assert!(refused(
        CellContent::Literal("Title".into()),
        values(number(1.0))
    ));
    assert!(!refused(
        CellContent::Literal(number(5.0)),
        values("x".into())
    ));
    assert!(refused(cached(number(5.0)), values("now text".into())));
    assert!(!refused(cached("was text".into()), values(number(5.0))));
    let mut unknown = workbook(&[("S/B1", "=+A3")]);
    assert_eq!(unknown.preflight(), []);
    let stale = CellContent::formula("C1", FormulaState::StaleUncomputed);
    let mut sheet = unknown.sheet_mut("S").unwrap();
    sheet.cells.insert(at("S/A3").pos, stale.into());
    assert_eq!(places(&unknown.preflight()), ["S/B1"]);
}

#[test]
fn only_a_literal_or_a_computed_value_is_trusted() {
    let mut workbook = workbook(&[("S/A1", "=B1*2"), ("S/A2", "=B1*3"), ("S/A3", "Label")]);
    let cached = workbook.trusted_value(&at("S/A1")).unwrap_err();
    assert_eq!(cached.code().as_str(), "E_STALE_CACHE");
    assert_eq!(cached.code().reason(), "stale_cache");
    assert_eq!(cached.reason, RefusalReason::StaleCache);
    assert_eq!((cached.at, cached.formula), (at("S/A1"), "=B1*2".into()));

    workbook.settle(computed(&["S/A1"]));
    assert_eq!(workbook.trusted_value(&at("S/A1")), Ok(Some(&number(NEW))));
    let stale = workbook.trusted_value(&at("S/A2")).unwrap_err();
    assert_eq!(stale.code().as_str(), "E_FORMULA_UNEVALUATED");
    assert_eq!(
        workbook.trusted_value(&at("S/A3")),
        Ok(Some(&"Label".into()))
    );
    assert_eq!(workbook.trusted_value(&at("S/Z9")), Ok(None));
    assert_eq!(workbook.trusted_value(&at("None/A1")), Ok(None));
}

#[test]
fn a_long_formula_is_quoted_in_part() {
    let long = format!("=GETPIVOTDATA(\"{}\")", "é".repeat(1_000));
    let refusals = workbook(&[("S/A1", &long)]).preflight();
    let message = refusals[0].to_string();
    assert!(message.contains("éé..."), "{message}");
    assert!(message.chars().count() < 700, "{message}");
    assert_eq!(refusals[0].formula, long);
}

#[test]
fn two_sheets_cannot_have_the_same_name() {
    let mut workbook = Workbook::default();
    workbook.push(Sheet::new("Données")).unwrap();
    assert_eq!(
        workbook.push(Sheet::new("DONNÉES")).unwrap_err().0,
        "DONNÉES"
    );
    assert_eq!(workbook.sheets().len(), 1);
}

#[test]
fn conditional_totals_read_the_full_criteria_shape_from_the_third_argument() {
    for function in ["SUMIF", "AVERAGEIF"] {
        let formula = format!("={function}(A1:A2,1,B1)");
        let mut book = workbook(&[
            ("Data/B2", "=TYPE(1)"),
            ("Data/C1", &formula),
            ("Data/D1", "=C1"),
            ("Data/E1", "=SUMIF(A1,1,B1)"),
            ("Out/A1", "=SUMIF(Z1:AA2,1,'dAtA'!$A$1)"),
            ("Out/A2", "=AVERAGEIF(Z1:Z2,1,Data!B1:B1)"),
            ("Out/A3", "=SUMIF(Z1,1,Data!B1:B2)"),
        ]);
        let before = book.preflight();
        let after = book.settle(computed(&[
            "Data/B2", "Data/C1", "Data/D1", "Data/E1", "Out/A1", "Out/A2", "Out/A3",
        ]));
        assert_eq!(
            places(&before),
            ["Data/C1", "Data/D1", "Data/B2", "Out/A1", "Out/A2"],
            "{function}"
        );
        assert_eq!(after, before);
        for refusal in after {
            assert_eq!(book.trusted_value(&refusal.at), Err(refusal.clone()));
            if refusal.at == at("Data/B2") {
                assert_eq!(
                    refusal.reason,
                    RefusalReason::Unevaluated(UnevaluatedCause::UnsupportedFunction {
                        name: "TYPE".into()
                    })
                );
            } else {
                assert_eq!(
                    refusal.reason,
                    depends_on("Data/B2", ErrorCode::FormulaUnevaluated)
                );
            }
        }
        for place in ["Data/E1", "Out/A3"] {
            assert_eq!(book.trusted_value(&at(place)), Ok(Some(&number(NEW))));
        }
    }
}

#[test]
fn editing_an_input_removes_settled_values_until_the_next_calculation() {
    let mut book = workbook(&[
        ("Data/B1", "=A1"),
        ("Data/C1", "=B1"),
        ("Out/A1", "=data!C1"),
    ]);
    let cells = ["Data/B1", "Data/C1", "Out/A1"];
    let results = |value: bool| Evaluation {
        values: cells.map(|place| (at(place), value.into())).into(),
        ..Evaluation::default()
    };
    let change = |book: &mut Workbook, value: bool| {
        book.sheet_mut("DATA")
            .unwrap()
            .cells
            .insert(at("Data/A1").pos, CellValue::Bool(value).into());
    };
    change(&mut book, true);
    assert!(book.settle(results(true)).is_empty());
    assert_eq!(book.trusted_value(&at("Data/C1")), Ok(Some(&true.into())));
    change(&mut book, false);
    for place in cells {
        assert_eq!(
            book.trusted_value(&at(place)).unwrap_err().code(),
            ErrorCode::StaleCache
        );
        assert_eq!(state(&book, place), FormulaState::StaleUncomputed);
    }
    let xml = WorkbookXml::write(&book).unwrap();
    assert!(xml.calc_pr.contains(r#"fullCalcOnLoad="1""#));
    assert!(xml.sheet_data.iter().all(|data| !data.contains("<v>1</v>")));
    assert!(xml.sheet_data[0].contains("<f>A1</f></c>"));
    assert!(xml.sheet_data[0].contains("<f>B1</f></c>"));
    assert!(book.settle(results(false)).is_empty());
    assert_eq!(book.trusted_value(&at("Out/A1")), Ok(Some(&false.into())));
    let xml = WorkbookXml::write(&book).unwrap();
    assert!(!xml.calc_pr.contains("fullCalcOnLoad"));
    assert!(xml.sheet_data[0].contains("<f>B1</f><v>0</v>"));
}

#[test]
fn sheet_case_never_hides_a_failure_or_changes_its_reported_address() {
    for budget in [false, true] {
        let mut book = workbook(&[
            ("Data/B1", "=1"),
            ("Data/C1", "=B1"),
            ("Data/D1", "=1"),
            ("Out/A1", "=dAtA!C1"),
        ]);
        let mut result = computed(&["Data/B1", "DATA/C1", "data/D1", "Out/A1"]);
        let reason = if budget {
            result.budget_exhausted = Some(BudgetExhausted {
                cells: vec![at("data/B1")],
                steps_used: 42,
            });
            RefusalReason::BudgetExhausted { steps_used: 42 }
        } else {
            result
                .unevaluated
                .push((at("data/B1"), UnevaluatedCause::VolatileUnresolved));
            RefusalReason::Unevaluated(UnevaluatedCause::VolatileUnresolved)
        };
        let refused = book.settle(result);
        assert_eq!(places(&refused), ["Data/B1", "Data/C1", "Out/A1"]);
        assert_eq!(refused[0].reason, reason);
        assert_eq!(refused[1].reason, depends_on("Data/B1", reason.code()));
        assert_eq!(refused[2].reason, refused[1].reason);
        for refusal in refused {
            let alias = CellAddress::new(refusal.at.sheet.to_uppercase(), refusal.at.pos);
            assert_eq!(book.trusted_value(&alias), Err(refusal));
        }
        assert_eq!(book.trusted_value(&at("DaTa/D1")), Ok(Some(&number(NEW))));
    }
}

#[test]
fn trusted_value_preserves_budget_details_and_dependency_origins() {
    let mut book = workbook(&[("Data/B1", "=1"), ("Data/C1", "=B1")]);
    let refused = book.settle(Evaluation {
        budget_exhausted: Some(BudgetExhausted {
            cells: vec![at("Data/B1")],
            steps_used: 17,
        }),
        ..computed(&["Data/C1"])
    });
    for place in ["Data/B1", "Data/C1"] {
        let error = book.trusted_value(&at(place)).unwrap_err();
        assert_eq!(error.code().as_str(), "E_FORMULA_BUDGET");
        assert!(refused.contains(&error));
    }
    assert!(book.settle(computed(&["Data/B1", "Data/C1"])).is_empty());
    assert_eq!(book.trusted_value(&at("Data/C1")), Ok(Some(&number(NEW))));
}

#[test]
fn preflight_and_settlement_refuse_volatile_calls_and_their_readers() {
    for formula in [
        "=NOW()",
        "=TODAY()",
        "=RAND()",
        "=RANDBETWEEN(1,2)",
        "=_xlfn.RANDARRAY()",
        "=INFO(\"osversion\")",
        "=CELL(\"row\")",
        "=CELL(\"row\",)",
        "=INDIRECT(\"B1\")",
        "=OFFSET(B1,1,0)",
    ] {
        let mut book = workbook(&[("S/A1", formula), ("S/A2", "=A1")]);
        let before = book.preflight();
        assert_eq!(places(&before), ["S/A1", "S/A2"], "{formula}");
        assert_eq!(
            before[0].reason,
            RefusalReason::Unevaluated(UnevaluatedCause::VolatileUnresolved),
            "{formula}"
        );
        assert_eq!(
            before[1].reason,
            depends_on("S/A1", ErrorCode::FormulaUnevaluated)
        );
        assert_eq!(book.settle(computed(&["S/A1", "S/A2"])), before);
        assert_eq!(book.trusted_value(&at("S/A1")), Err(before[0].clone()));
    }
    assert!(
        workbook(&[("S/A1", "=CELL(\"row\",B1)")])
            .preflight()
            .is_empty()
    );
}

#[test]
fn resolution_pairs_cover_cached_uncomputed_and_budget_refusals() {
    let mut book = workbook(&[("S/A1", "=1"), ("S/A2", "=TYPE(1)"), ("S/A3", "=A1")]);
    let cached = book.trusted_value(&at("S/A1")).unwrap_err();
    let mut refusals = vec![cached];
    refusals.extend(book.settle(Evaluation {
        budget_exhausted: Some(BudgetExhausted {
            cells: vec![at("S/A1")],
            steps_used: 1,
        }),
        ..computed(&["S/A3"])
    }));
    let pairs: Vec<_> = refusals
        .iter()
        .map(|r| (r.code().reason(), r.code().as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("stale_cache", "E_STALE_CACHE"),
            ("formula_budget_exhausted", "E_FORMULA_BUDGET"),
            ("unevaluated_formula", "E_FORMULA_UNEVALUATED"),
            ("formula_budget_exhausted", "E_FORMULA_BUDGET"),
        ]
    );
    for (reason, code) in pairs {
        println!("xlsx_calc {reason} {code}");
    }
}

#[test]
fn sheet_edits_preserve_the_index_and_discard_imported_caches() {
    let mut book = workbook(&[("Données/A1", "input"), ("Out/B1", "=Données!A1")]);
    let input = at("Données/A1").pos;
    assert_eq!(book.sheet_mut("DONNÉES").unwrap().name(), "Données");
    assert!(book.sheet_mut("Other").is_none());
    assert_eq!(state(&book, "Out/B1"), FormulaState::Cached(number(OLD)));
    let removed = book.sheet_mut("données").unwrap().cells.remove(&input);
    assert_eq!(removed, Some(Cell::from(CellValue::from("input"))));
    assert_eq!(state(&book, "Out/B1"), FormulaState::StaleUncomputed);
    assert!(book.push(Sheet::new("DONNÉES")).is_err());
    let formula = CellContent::formula("=1", FormulaState::Evaluated(number(OLD)));
    book.sheet_mut("données")
        .unwrap()
        .cells
        .insert(input, formula.into());
    assert_eq!(state(&book, "Données/A1"), FormulaState::StaleUncomputed);
    let xml = WorkbookXml::write(&book).unwrap();
    assert!(xml.sheet_data.iter().all(|data| !data.contains("<v>")));
    assert!(xml.calc_pr.contains("fullCalcOnLoad"));
}

#[test]
fn a_new_sheet_invalidates_settled_references_only_if_insertion_succeeds() {
    let mut book = workbook(&[("S/A1", "=Other!B1")]);
    assert!(book.settle(computed(&["S/A1"])).is_empty());
    assert!(book.push(Sheet::new("s")).is_err());
    assert_eq!(book.trusted_value(&at("S/A1")), Ok(Some(&number(NEW))));
    book.push(Sheet::new("Other")).unwrap();
    assert_eq!(
        book.trusted_value(&at("S/A1")).unwrap_err().code(),
        ErrorCode::StaleCache
    );
}

#[test]
fn conflicting_values_for_case_aliases_are_never_trusted() {
    let mut book = workbook(&[("Data/B1", "=1"), ("Data/C1", "=B1")]);
    let mut result = computed(&["Data/B1", "Data/C1"]);
    result.values.insert(at("DATA/B1"), number(OLD));
    let refusals = book.settle(result);
    assert_eq!(places(&refusals), ["Data/B1", "Data/C1"]);
    assert_eq!(
        refusals[0].reason,
        RefusalReason::Unevaluated(UnevaluatedCause::NoResult)
    );
}

#[test]
fn large_workbook_settle_propagates_refusals_and_keeps_cause_precedence() {
    let mut sheet = Sheet::new("Big");
    let mut values = HashMap::new();
    for row in 0..2_000u32 {
        let pos = weavon_xlsx_adapter::CellPos::new(row, 0).unwrap();
        let expr = if row == 0 {
            "=1".to_owned()
        } else {
            format!("=A{row}")
        };
        sheet.cells.insert(
            pos,
            CellContent::formula(&expr, FormulaState::Cached(number(OLD))).into(),
        );
        values.insert(CellAddress::new("Big", pos), number(f64::from(row + 1)));
    }
    let mut book = Workbook::default();
    book.push(sheet).unwrap();
    let eval = Evaluation {
        values,
        unevaluated: vec![(at("Big/A1500"), UnevaluatedCause::VolatileUnresolved)],
        budget_exhausted: Some(BudgetExhausted {
            cells: vec![at("Big/A1500")],
            steps_used: 42,
        }),
    };
    let refusals = book.settle(eval);
    assert_eq!(refusals.len(), 501);
    assert_eq!(refusals[0].at, at("Big/A1500"));
    assert_eq!(
        refusals[0].reason,
        RefusalReason::Unevaluated(UnevaluatedCause::VolatileUnresolved)
    );
    assert_eq!(
        book.trusted_value(&at("Big/A1499")),
        Ok(Some(&number(1499.0)))
    );
    assert!(book.trusted_value(&at("Big/A2000")).is_err());
}
