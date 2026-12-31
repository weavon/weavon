//! Tests the public formula and workbook interfaces.
use weavon_xlsx_calc_core::{
    ArrayKind, Budget, CalcRefusal as Refusal, CellPos, DateSystem, Engine, ExcelError as Error,
    Limits, SheetId, Value, Workbook, supported_functions,
};

const A1: CellPos = CellPos::new(0, 0);
const B1: CellPos = CellPos::new(0, 1);
const A2: CellPos = CellPos::new(1, 0);

fn sample() -> (Workbook, SheetId) {
    let mut book = Workbook::new();
    let sheet = book.add_sheet("L'été 五月");
    for (i, (label, amount)) in [("North", 10.), ("south", 20.), ("NORTH", 30.), ("N*", 40.)]
        .into_iter()
        .enumerate()
    {
        book.set_value(sheet, CellPos::new(i as u32, 0), label);
        book.set_value(sheet, CellPos::new(i as u32, 1), amount);
    }
    (book, sheet)
}

fn check(cases: &[(&str, Value)]) {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for (formula, want) in cases {
        assert_eq!(
            engine.evaluate(sheet, CellPos::new(6, 4), formula),
            Ok(want.clone()),
            "{formula}"
        );
    }
}

#[test]
fn zero_is_a_number_but_never_a_row() {
    check(&[("0", 0.0.into()), ("0.1+0.2-0.3", 0.0.into())]);
    assert_eq!(CellPos::parse("A0"), None);
    assert_eq!(CellPos::parse("$A$000"), None);
}

#[test]
fn syntax_errors_have_valid_byte_offsets() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for text in [
        "",
        "=",
        "{}",
        "{1,,2}",
        "{1;2,3}",
        "{-TRUE}",
        "{+\"abc\"}",
        "{1,}",
        "1E9999",
        "1E+",
        "1.2.3",
        "==1",
        "=é+*",
        "'五月",
        "SUM(1",
        "\"a",
        "[]]",
        "SUM(1))",
        "{一}",
        "💧#💧",
    ] {
        let result = engine.evaluate(sheet, A1, text);
        assert!(
            matches!(result,Err(Refusal::Malformed{offset}) if text.is_char_boundary(offset)),
            "{text} {result:?}"
        );
    }
}

#[test]
fn names_quotes_unicode_and_spaces() {
    check(&[
        ("=sUm('L''ÉTÉ 五月'!$B$1:B4)", 100.0.into()),
        (" SUM ( B1 ,\n B2 ) ", 30.0.into()),
        ("LEFT(\"東京é\",2)&RIGHT(\"🦀é\",1)", "東京é".into()),
        ("MID(\"東京é\",2,2)", "京é".into()),
        ("FIND(\"é\",\"🦀é\")", 3.0.into()),
        ("TEXTAFTER(\"東京Éx\",\"é\",1,1)", "x".into()),
        (
            "_XlFn._XlWs.FiLtEr({1;2},{TRUE;FALSE})",
            Value::Array(vec![vec![1.0.into()]]),
        ),
    ]);
}

#[test]
fn conditional_ranges_expand_only_for_one_criterion() {
    check(&[
        ("SUMIF(A1:A4,\"north\",B1)", 40.0.into()),
        ("AVERAGEIF(A1:A4,\"north\",B1:B2)", 20.0.into()),
        ("COUNTIF(A1:A4,\"n*\")", 3.0.into()),
        ("COUNTIF(A1:A4,\"N~*\")", 1.0.into()),
        ("COUNTIFS(A1:A4,\"n*\",B1:B4,\">15\")", 2.0.into()),
        ("SUMIFS(B1:B4,A1:A4,\"N*\",B1:B4,\">15\")", 70.0.into()),
        ("AVERAGEIFS(B1:B4,A1:A4,\"N*\",B1:B4,\">15\")", 35.0.into()),
        ("AVERAGEIF(A1:A4,\"west\",B1)", Error::Div0.into()),
        ("SUMIFS(B1,A1:A4,\"north\")", Error::Value.into()),
        (
            "COUNTIFS(B1:B4,\">10\",A1:A2,\"north\")",
            Error::Value.into(),
        ),
        ("SUMIF(A1:A4,\"north\",B1048576)", Error::Value.into()),
        ("COUNTIF(A:A,\"\")", 1048572.0.into()),
    ]);
}

#[test]
fn lookups_use_the_correct_axis_and_match_mode() {
    check(&[
        ("INDEX(B1:B4,MATCH(\"s?uth\",A1:A4,0))", 20.0.into()),
        ("MATCH(25,B1:B4,1)", 2.0.into()),
        ("MATCH(25,{40,30,20,10},-1)", 2.0.into()),
        ("VLOOKUP(\"north\",A1:B4,2,FALSE)", 10.0.into()),
        ("HLOOKUP(2,{1,2,3;5,6,7},2,FALSE)", 6.0.into()),
        ("XLOOKUP(\"north\",A1:A4,B1:B4,,0,-1)", 30.0.into()),
        ("XLOOKUP(25,B1:B4,A1:A4,,1)", "NORTH".into()),
        ("XLOOKUP(25,B1:B4,A1:A4,\"missing\")", "missing".into()),
        (
            "XLOOKUP(1,{1;2},{3,4;5,6})",
            Value::Array(vec![vec![3.0.into(), 4.0.into()]]),
        ),
        ("INDEX(A1:B4,2,3)", Error::Ref.into()),
        ("VLOOKUP(\"missing\",A1:B4,2,FALSE)", Error::Na.into()),
    ]);
}

#[test]
fn errors_have_left_to_right_priority() {
    check(&[
        ("1/0", Error::Div0.into()),
        ("SQRT(-1)", Error::Num.into()),
        ("1E308*10", Error::Num.into()),
        ("NoSuchName", Error::Name.into()),
        ("Unknown!A1", Error::Ref.into()),
        ("NA()", Error::Na.into()),
        ("\"-\"-#REF!", Error::Value.into()),
        ("#REF!-\"-\"", Error::Ref.into()),
        ("VLOOKUP(3,#REF!,0,FALSE)", Error::Ref.into()),
        ("MATCH(2,#REF!,0)", Error::Ref.into()),
        ("IFERROR(1/0,42)", 42.0.into()),
        ("IFNA(1/0,42)", Error::Div0.into()),
    ]);
}

#[test]
fn unused_branches_do_not_force_refusals() {
    check(&[
        ("IF(TRUE,42,NOW())", 42.0.into()),
        ("IF(FALSE,UNKNOWN(),3)", 3.0.into()),
        ("IFERROR(42,NOW())", 42.0.into()),
        ("IFNA(NA(),42)", 42.0.into()),
        ("IFNA(42,UNKNOWN())", 42.0.into()),
        (
            "IF({TRUE;TRUE},1,NOW())",
            Value::Array(vec![vec![1.0.into()], vec![1.0.into()]]),
        ),
        (
            "IFERROR({1,2},NOW())",
            Value::Array(vec![vec![1.0.into(), 2.0.into()]]),
        ),
        (
            "IFNA({1,#N/A},2)",
            Value::Array(vec![vec![1.0.into(), 2.0.into()]]),
        ),
    ]);
}

#[test]
fn filter_selects_rows_or_columns_and_checks_the_mask() {
    check(&[
        (
            "FILTER(A1:B4,B1:B4>20)",
            Value::Array(vec![
                vec!["NORTH".into(), 30.0.into()],
                vec!["N*".into(), 40.0.into()],
            ]),
        ),
        (
            "FILTER({1,2;3,4},{FALSE,TRUE})",
            Value::Array(vec![vec![2.0.into()], vec![4.0.into()]]),
        ),
        ("FILTER(A1:A4,B1:B4>40,\"empty\")", "empty".into()),
        ("FILTER(A1:A4,B1:B4>40)", Error::Calc.into()),
        ("FILTER(A1:A4,{TRUE;FALSE})", Error::Value.into()),
        ("FILTER(A1:A4,{TRUE;FALSE;#N/A;FALSE})", Error::Na.into()),
    ]);
}

#[test]
fn spill_cells_use_recalculated_values_and_refuse_changed_dimensions() -> Result<(), Refusal> {
    let (mut book, sheet) = sample();
    let pos = |row| CellPos::new(row, 3);
    book.set_array_formula(
        sheet,
        pos(0),
        pos(1),
        "FILTER(B1:B4,B1:B4>20)",
        ArrayKind::Dynamic,
    )?;
    book.set_value(sheet, pos(1), 999.);
    book.set_formula(sheet, pos(2), "SUM(D1:D2)");
    book.set_array_formula(
        sheet,
        pos(3),
        pos(5),
        "FILTER(B1:B4,B1:B4>20)",
        ArrayKind::Dynamic,
    )?;
    let mut engine = Engine::new(book);
    assert_eq!(engine.value(sheet, pos(2))?, 70.0.into());
    assert_eq!(engine.value(sheet, pos(1))?, 40.0.into());
    assert_eq!(engine.value(sheet, pos(5)), Err(Refusal::ArraySize));
    Ok(())
}

#[test]
fn both_excel_calendars_handle_their_epoch() {
    check(&[
        ("DATE(1900,2,28)", 59.0.into()),
        ("DATE(1900,2,29)", 60.0.into()),
        ("DATE(1900,3,1)", 61.0.into()),
        ("DAY(60)", 29.0.into()),
        ("EDATE(31,1)", 60.0.into()),
        ("EOMONTH(31,1)", 60.0.into()),
        ("DATEVALUE(\"1900-02-29\")", 60.0.into()),
        ("DAY(0)", 0.0.into()),
    ]);
    let (mut book, sheet) = sample();
    book.set_date_system(DateSystem::Excel1904);
    let mut engine = Engine::new(book);
    assert_eq!(engine.evaluate(sheet, A1, "DATE(1904,1,1)"), Ok(0.0.into()));
    assert_eq!(engine.evaluate(sheet, A1, "YEAR(0)"), Ok(1904.0.into()));
}

#[test]
fn rounding_at_a_decimal_tie() {
    check(&[
        (
            "ROUND(-984693652.16999984-21570102.330000002,0)",
            (-1006263755.0).into(),
        ),
        ("ROUND(2.675,2)", 2.68.into()),
        ("ROUND(0.49999999999999,0)", 0.0.into()),
    ]);
}

#[test]
fn adapter_refusals_are_distinct_from_excel_errors() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    let mut evaluate = |formula| engine.evaluate(sheet, A1, formula);
    for formula in [
        "NOW()",
        "TODAY()",
        "RAND()",
        "RANDBETWEEN(1,2)",
        "_xlfn.RANDARRAY()",
        "INFO(\"system\")",
        "CELL(\"row\")",
        "OFFSET(B1,1,0)",
        "INDIRECT(\"B1\")",
    ] {
        assert!(
            matches!(evaluate(formula), Err(Refusal::Volatile { .. })),
            "{formula}"
        );
    }
    for formula in [
        "_xlfn.SINGLE(B1)",
        "@A1",
        "A1#",
        "GETPIVOTDATA(A1)",
        "_xlfn.REGEXEXTRACT(A1,\"x\")",
        "_xlfn._xlws.SORT(A1:A3)",
        "IFERROR(UNKNOWN(),0)",
    ] {
        assert!(
            matches!(evaluate(formula), Err(Refusal::UnsupportedFunction { .. })),
            "{formula}"
        );
    }
    assert!(matches!(
        evaluate("INDIRECT(\"R1C1\",FALSE)"),
        Err(Refusal::R1c1Reference)
    ));
    assert!(matches!(
        evaluate("SUM(Table1[Column])"),
        Err(Refusal::StructuredReference { .. })
    ));
    for formula in ["[1]Sheet1!A1", "'[1]Sheet'!A1", "[1]Sheet1:Sheet3!A1"] {
        assert_eq!(evaluate(formula), Err(Refusal::ExternalReference));
    }
    for formula in ["'Old'!#REF!", "#REF!$A$1", "+A1", "+\"Text\""] {
        assert_eq!(
            evaluate(formula).map_err(|e| e.code()),
            Err("E_FORMULA_UNEVALUATED"),
            "{formula}"
        );
    }
    assert_eq!(supported_functions().count(), 200);
}

#[test]
fn cycles_and_refused_precedents_are_not_values() {
    let (mut book, sheet) = sample();
    book.set_formula(sheet, A1, "A2");
    book.set_formula(sheet, A2, "A1");
    book.set_formula(sheet, B1, "IFERROR(A1,7)");
    let mut engine = Engine::new(book);
    assert_eq!(engine.value(sheet, A1), Err(Refusal::Cycle));
    assert_eq!(engine.value(sheet, A2), Err(Refusal::Cycle));
    assert!(
        matches!(engine.value(sheet,B1),Err(Refusal::Precedent{cause,..}) if *cause==Refusal::Cycle)
    );
}

#[test]
fn depth_has_a_hard_ceiling() {
    let (book, sheet) = sample();
    let mut engine = Engine::with_limits(
        book,
        Limits {
            depth: u32::MAX,
            ..Limits::default()
        },
    );
    let oversized = format!("{}1{}", "IF(TRUE,".repeat(3000), ",2)".repeat(3000));
    assert!(matches!(
        engine.evaluate(sheet, A1, &oversized),
        Err(Refusal::Malformed { offset: 8192 })
    ));
    let text = format!("{}1{}", "IF(TRUE,".repeat(700), ",2)".repeat(700));
    assert_eq!(
        engine.evaluate(sheet, A1, &text),
        Err(Refusal::BudgetExhausted(Budget::Depth))
    );
}

#[test]
fn long_flat_expressions_and_deep_default_limits() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for text in [
        format!("{}1{}", "(".repeat(1200), ")".repeat(1200)),
        format!("1{}", "%".repeat(3000)),
        format!("{}1", "-".repeat(3000)),
    ] {
        assert_eq!(
            engine.evaluate(sheet, A1, &text),
            Err(Refusal::BudgetExhausted(Budget::Depth))
        );
    }
    assert_eq!(
        engine.evaluate(sheet, A1, &format!("{}1", "1+".repeat(3000))),
        Ok(3001.0.into())
    );
}

#[test]
fn array_limits_cover_constants_and_spill_rectangles() -> Result<(), Refusal> {
    let (mut book, sheet) = sample();
    book.set_array_formula(sheet, A1, A2, "1", ArrayKind::Fixed)?;
    let mut engine = Engine::with_limits(
        book,
        Limits {
            array_cells: 1,
            ..Limits::default()
        },
    );
    assert_eq!(
        engine.value(sheet, A1),
        Err(Refusal::BudgetExhausted(Budget::ArrayCells))
    );
    assert_eq!(
        engine.evaluate(sheet, B1, "SUM({1,2})"),
        Err(Refusal::BudgetExhausted(Budget::ArrayCells))
    );
    Ok(())
}

#[test]
fn nested_calls_fit_the_default_limit() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for function in ["IF(TRUE,", "SUM(", "ABS(", "IFERROR("] {
        let end = if function.starts_with("IF") {
            ",2)"
        } else {
            ")"
        };
        let formula = format!("{}1{}", function.repeat(95), end.repeat(95));
        assert_eq!(engine.evaluate(sheet, A1, &formula), Ok(1.0.into()));
    }
}

#[test]
fn budget_refusals_reach_downstream_cells() {
    for (limits, formula, kind) in [
        (
            Limits {
                total_steps: 0,
                ..Limits::default()
            },
            "1",
            Budget::TotalSteps,
        ),
        (
            Limits {
                formula_steps: 2,
                ..Limits::default()
            },
            "1+1",
            Budget::FormulaSteps,
        ),
        (
            Limits {
                depth: 2,
                ..Limits::default()
            },
            "(((1)))",
            Budget::Depth,
        ),
        (
            Limits {
                array_cells: 1,
                ..Limits::default()
            },
            "SUM({1,2})",
            Budget::ArrayCells,
        ),
        (
            Limits {
                text_bytes: 1,
                ..Limits::default()
            },
            "\"é\"",
            Budget::TextBytes,
        ),
    ] {
        let (mut book, sheet) = sample();
        book.set_formula(sheet, A1, formula);
        book.set_formula(sheet, A2, "IFERROR(A1,3)");
        let mut engine = Engine::with_limits(book, limits);
        let error = Refusal::BudgetExhausted(kind);
        assert_eq!(engine.value(sheet, A1), Err(error.clone()));
        assert!(
            matches!(engine.value(sheet,A2),Err(e) if e.code()=="E_FORMULA_BUDGET" && e.root_cause()==&error),
            "{kind:?}"
        );
    }
}

#[test]
fn long_dependencies_do_not_use_recursive_calls() -> Result<(), Refusal> {
    let (mut book, sheet) = sample();
    let next = book.set_formula(sheet, A2, "A1+1");
    book.set_value(sheet, A1, 1.0);
    for row in 2..10000 {
        book.share_formula(sheet, CellPos::new(row, 0), next);
    }
    let mut engine = Engine::new(book);
    assert_eq!(engine.value(sheet, CellPos::new(9999, 0))?, 10000.0.into());
    Ok(())
}

#[test]
fn bad_references_in_criteria_and_lookups_propagate() {
    check(&[
        ("COUNTIF(#REF!,1)", Error::Ref.into()),
        ("COUNTIFS(B1:B4,1,#REF!,2)", Error::Ref.into()),
        ("XLOOKUP(2,#REF!,B1:B4)", Error::Ref.into()),
        ("FILTER(B1:B4,#N/A)", Error::Na.into()),
        ("VLOOKUP(2,#REF!,#N/A)", Error::Ref.into()),
        ("HLOOKUP(2,#REF!,#N/A)", Error::Ref.into()),
        ("MATCH(2,#REF!,#N/A)", Error::Ref.into()),
        ("XMATCH(2,#REF!,#N/A)", Error::Ref.into()),
        ("XLOOKUP(2,#REF!,B1:B4,,#N/A)", Error::Ref.into()),
        ("COUNTIF(#REF!,#N/A)", Error::Ref.into()),
        ("SUMIFS(#REF!,B1:B4,#N/A)", Error::Ref.into()),
        ("IFERROR(VLOOKUP(2,#REF!,#N/A),42)", 42.0.into()),
        ("XLOOKUP(10,B1:B4,B1:B4,#N/A)", 10.0.into()),
        ("SUMIF(#REF!,1)", Error::Ref.into()),
    ]);
}

#[test]
fn defined_names_respect_scope_and_detect_cycles() {
    let (mut book, sheet) = sample();
    let other = book.add_sheet("Other");
    book.define_name("Rate", None, "42");
    book.define_name("Rate", Some(other), "7");
    book.define_name("FirstRate", None, "LastRate");
    book.define_name("LastRate", None, "FirstRate");
    let mut engine = Engine::new(book);
    assert_eq!(engine.evaluate(sheet, A1, "rate"), Ok(42.0.into()));
    assert_eq!(engine.evaluate(other, A1, "RATE"), Ok(7.0.into()));
    assert_eq!(engine.evaluate(sheet, A1, "FirstRate"), Err(Refusal::Cycle));
}

#[test]
fn sparse_array_matches_use_the_requested_end() {
    check(&[
        ("XMATCH(TRUE,B1:B10=0,0,-1)", 10.0.into()),
        ("XLOOKUP(0,B1:B10*1,ROW(B1:B10),,0,-1)", 10.0.into()),
    ]);
}

#[test]
fn large_lcm_and_nonfinite_inputs_do_not_escape_as_numbers() {
    let (mut book, sheet) = sample();
    book.set_value(sheet, A1, f64::NAN);
    let mut engine = Engine::new(book);
    assert_eq!(engine.evaluate(sheet, B1, "A1"), Ok(Error::Num.into()));
    assert_eq!(
        engine.evaluate(sheet, B1, "LCM(9007199254740991,2)"),
        Ok(Error::Num.into())
    );
}

#[test]
fn arrays_obey_byte_limits_even_when_their_rows_repeat() {
    let (book, sheet) = sample();
    let mut engine = Engine::with_limits(
        book,
        Limits {
            text_bytes: 15,
            ..Limits::default()
        },
    );
    assert_eq!(
        engine.evaluate(sheet, A1, "FILTER(A1:A4,B1:B4>0)"),
        Err(Refusal::BudgetExhausted(Budget::TextBytes))
    );
    assert_eq!(
        engine.evaluate(sheet, A1, "IF({TRUE;TRUE},REPT(\"x\",8),0)"),
        Err(Refusal::BudgetExhausted(Budget::TextBytes))
    );
    assert_eq!(
        engine.evaluate(sheet, A1, "IF({TRUE;TRUE},REPT(\"x\",7),0)"),
        Ok(Value::Array(vec![vec!["xxxxxxx".into()]; 2]))
    );
}

#[test]
fn matrix_overflow_produces_an_excel_error() {
    check(&[(
        "MMULT({1E308},{10})",
        Value::Array(vec![vec![Error::Num.into()]]),
    )]);
}

#[test]
fn a_formula_cannot_retry_its_way_past_the_step_limit() {
    let (mut book, sheet) = sample();
    book.set_formula(sheet, A1, "A2+1");
    book.set_formula(sheet, A2, "1");
    let mut engine = Engine::with_limits(
        book,
        Limits {
            formula_steps: 5,
            ..Limits::default()
        },
    );
    assert_eq!(
        engine.value(sheet, A1),
        Err(Refusal::BudgetExhausted(Budget::FormulaSteps))
    );
}

#[test]
fn utf16_formula_length_excludes_the_equals_sign() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    let text = "🦀".repeat(4095);
    let formula = format!("=\"{text}\"");
    assert_eq!(engine.evaluate(sheet, A1, &formula), Ok(text.into()));
    let too_long = format!("{formula}%");
    assert!(
        matches!(engine.evaluate(sheet,A1,&too_long),Err(Refusal::Malformed{offset}) if offset==formula.len())
    );
}

#[test]
fn totals_include_evaluation_retries_but_no_cached_reads() -> Result<(), Refusal> {
    let (mut book, sheet) = sample();
    book.set_formula(sheet, A1, "A2+1");
    book.set_formula(sheet, A2, "1");
    let mut engine = Engine::new(book);
    assert_eq!(engine.steps_used(), 0);
    assert_eq!(engine.value(sheet, A1)?, 2.0.into());
    let steps = engine.steps_used();
    assert!(steps > 1);
    assert_eq!(engine.value(sheet, A1)?, 2.0.into());
    assert_eq!(engine.steps_used(), steps);
    Ok(())
}

#[test]
fn comparison_inputs_cannot_replace_calculated_values() {
    let (mut book, sheet) = sample();
    book.set_formula(sheet, A1, "NOW()");
    book.set_formula(sheet, A2, "A1+1");
    let mut probe = weavon_xlsx_calc_core::FormulaProbe::new(book.clone());
    probe.assume(sheet, A1, 9.0.into());
    probe.assume(sheet, A2, 1000.0.into());
    assert_eq!(probe.evaluate_again(sheet, A2), Some(Ok(10.0.into())));
    assert!(matches!(
        probe.evaluate_again(sheet, A1),
        Some(Err(Refusal::Volatile { .. }))
    ));
    let mut engine = Engine::new(book);
    assert!(matches!(
        engine.value(sheet, A2),
        Err(Refusal::Precedent { .. })
    ));
}

#[test]
fn only_constant_a1_style_makes_indirect_a_volatile_refusal() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for style in ["TRUE", "TRUE()", "1", "(TRUE)"] {
        let formula = format!(r#"INDIRECT("B1",{style})"#);
        assert!(
            matches!(
                engine.evaluate(sheet, A1, &formula),
                Err(Refusal::Volatile { .. })
            ),
            "{formula}"
        );
    }
    for style in ["", "FALSE()", "0", "B1"] {
        let formula = format!(r#"INDIRECT("B1",{style})"#);
        assert_eq!(
            engine.evaluate(sheet, A1, &formula),
            Err(Refusal::R1c1Reference),
            "{formula}"
        );
    }
    assert_eq!(
        engine.evaluate(sheet, A1, r#"INDIRECT("'[1]S'!A1")"#),
        Err(Refusal::ExternalReference)
    );
    assert!(matches!(
        engine.evaluate(sheet, A1, r#"INDIRECT("Sales[Amount]")"#),
        Err(Refusal::StructuredReference { .. })
    ));
}

#[test]
fn stored_formulas_keep_refusals_separate_from_error_values() {
    let (mut book, sheet) = sample();
    let cell = CellPos::new(0, 2);
    book.set_formula(sheet, cell, "IFERROR(OFFSET(B1,1,0),42)");
    let mut engine = Engine::new(book);
    let refused = Err(Refusal::Volatile {
        name: "OFFSET".into(),
    });
    assert_eq!(engine.value(sheet, cell), refused);
    assert_eq!(engine.evaluate_again(sheet, cell), Some(refused));
    check(&[
        ("IFERROR(#REF!,42)", 42.0.into()),
        ("IF(TRUE,1,'Old'!#REF!)", 1.0.into()),
    ]);
}

#[test]
fn unary_plus_refuses_possible_text_outside_arithmetic() {
    let (book, sheet) = sample();
    let mut engine = Engine::new(book);
    for formula in [
        "+A1",
        "+B1:B4",
        "+TaxName",
        "+VLOOKUP(A1,B:C,2)",
        "+INDEX(A1:B4,1,1)",
        r#"1=+IFERROR(1,"b")"#,
        r#"+IF(TRUE,1,"a")"#,
    ] {
        assert_eq!(
            engine.evaluate(sheet, A1, formula),
            Err(Refusal::UnaryPlusOnText),
            "{formula}"
        );
    }
    check(&[
        ("+#NAME?", Error::Name.into()),
        ("+IF(TRUE,1,2)", 1.0.into()),
        ("+B1", 10.0.into()),
        ("+A1+1", Error::Value.into()),
        ("2*+A1", Error::Value.into()),
    ]);
}
