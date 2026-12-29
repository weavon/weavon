#![cfg(test)]
//! Which formulas go to the engine, and which are refused.

use UnevaluatedCause::{
    ExternalWorkbookLink, Malformed, R1c1Indirect, SheetQualifiedError, StructuredReference,
    UnaryPlusOnText, UnsupportedFunction, VolatileUnresolved,
};
use weavon_xlsx_adapter::{Reference, UnevaluatedCause, classify, is_supported};

const SUPPORTED: &str = "
    ABS ACOS ADDRESS AGGREGATE AND AREAS ASIN ATAN ATAN2 AVEDEV AVERAGE AVERAGEA AVERAGEIF
    AVERAGEIFS CEILING CELL CHAR CHOOSE CLEAN CODE COLUMN COLUMNS COMBIN CONCAT CONCATENATE CONVERT
    CORREL COS COSH COUNT COUNTA COUNTBLANK COUNTIF COUNTIFS COVAR COVARIANCE.P COVARIANCE.S DATE
    DATEDIF DATEVALUE DAY DAYS DEGREES DEVSQ EDATE EOMONTH EVEN EXACT EXP FACT FALSE FILTER FIND
    FINDB FIXED FLOOR FORECAST FORECAST.LINEAR FORMULATEXT GCD GEOMEAN HARMEAN HLOOKUP HOUR
    HYPERLINK IF IFERROR IFNA IFS INDEX INT INTERCEPT ISBLANK ISERR ISERROR ISEVEN
    ISLOGICAL ISNA ISNUMBER ISODD ISOWEEKNUM ISTEXT KURT LARGE LCM LEFT LEFTB LEN LENB LN LOG LOG10
    LOOKUP LOWER MATCH MAX MAXA MAXIFS MEDIAN MID MIDB MIN MINA MINIFS MINUTE MMULT MOD MODE
    MODE.SNGL MONTH MROUND N NA NETWORKDAYS NETWORKDAYS.INTL NORM.DIST NORMDIST NOT NUMBERVALUE
    ODD OR PEARSON PERCENTILE PERCENTILE.INC PI POWER PRODUCT PROPER QUARTILE QUARTILE.INC
    QUOTIENT RADIANS RANK RANK.AVG RANK.EQ REPLACE REPLACEB REPT RIGHT RIGHTB ROUND
    ROUNDDOWN ROUNDUP ROW ROWS RSQ SEARCH SEARCHB SECOND SERIESSUM SIGN SIN SINH SKEW SLOPE SMALL
    SQRT STDEV STDEV.P STDEV.S STDEVA STDEVP SUBSTITUTE SUBTOTAL SUM SUMIF SUMIFS SUMPRODUCT SUMSQ
    SWITCH T TAN TANH TEXT TEXTAFTER TEXTBEFORE TEXTJOIN TIME TIMEVALUE TRANSPOSE TRIM
    TRIMMEAN TRUE TRUNC UPPER VALUE VAR VAR.P VAR.S VARP VLOOKUP WEEKDAY WEEKNUM WORKDAY
    WORKDAY.INTL XLOOKUP XMATCH XOR YEAR YEARFRAC";

fn causes(formula: &str) -> Vec<UnevaluatedCause> {
    classify(formula).causes
}

fn unsupported(name: &str) -> UnevaluatedCause {
    UnsupportedFunction { name: name.into() }
}

fn structured(text: &str) -> UnevaluatedCause {
    StructuredReference { text: text.into() }
}

fn deleted(text: &str) -> UnevaluatedCause {
    SheetQualifiedError { text: text.into() }
}

fn plus(operand: &str) -> UnevaluatedCause {
    let operand = operand.into();
    UnaryPlusOnText { operand }
}

#[test]
fn each_supported_function_can_go_to_the_engine() {
    let names: Vec<_> = SUPPORTED.split_whitespace().collect();
    assert_eq!(names.len(), 200);
    for name in names {
        assert!(is_supported(name), "{name}");
        if name == "CELL" {
            assert_eq!(causes(r#"CELL("row",A1)"#), []);
            continue;
        }
        for call in [
            format!("{name}()"),
            format!("_xlfn.{}(A1)", name.to_lowercase()),
            format!("SUM(1,_xlfn._xlws.{name}(A1))"),
        ] {
            assert_eq!(causes(&call), [], "{call}");
        }
    }
}

#[test]
fn clean_agency_formulas_go_to_the_engine() {
    for formula in [
        "SUM(D8:D17)",
        "=D18-E18+F18",
        "IFERROR(VLOOKUP($A5,'Datasheet 3'!$A:$C,3,FALSE),\"\")",
        "'Director''s report'!B$4*100",
        "SUM(Sheet1:Sheet3!A1)",
        "SUM('Q1 data:Q4 data'!A1:B2)",
        "SUM(1:3)+SUM($2:$5)+SUM(A:C)",
        "SUMPRODUCT((A1:A9=\"x\")*{1;2;-3})",
        "_xlfn._xlws.FILTER(A2:A9,B2:B9>0,\"none\")",
        "_xlfn.XLOOKUP(\"GETPIVOTDATA(A1)\",A:A,B:B)",
        "\"Sales[Amount] and 'x'!#REF! and INDIRECT(A1,FALSE)\"",
        "ADDRESS(ROW(),COLUMN(),,FALSE)",
        "#REF!+1",
        "IF(ISNA(#N/A),1.5E-3,.5)",
        "LOG10(A1)",
        "TaxRate*Sheet1!LocalName",
        "SUM((A1,B2:B3) C:C)",
        "A1:INDEX(A:A,5)",
        "10%%^-2",
        " SUM ( A1 ,\n B1 ) ",
        "A1<>B1",
        "TRUE",
    ] {
        assert_eq!(causes(formula), [], "{formula}");
    }
}

#[test]
fn gap_1_table_references_are_refused() {
    for (formula, reference) in [
        ("SUM(Table1[Col])", "Table1[Col]"),
        ("[@Col]*2", "[@Col]"),
        ("[@[Unit cost]]*2", "[@[Unit cost]]"),
        ("Table1[[#This Row],[Cell1]]", "Table1[[#This Row],[Cell1]]"),
        ("SUM(T_1[[#Headers],[a]:[b]])", "T_1[[#Headers],[a]:[b]]"),
        ("Table1[It''s '[note 3']]&\"\"", "Table1[It''s '[note 3']]"),
        ("SUM(Table1[])", "Table1[]"),
    ] {
        assert_eq!(causes(formula), [structured(reference)], "{formula}");
    }
}

#[test]
fn volatile_functions_do_not_pass_preflight() {
    for name in [
        "INDIRECT",
        "OFFSET",
        "NOW",
        "TODAY",
        "INFO",
        "RAND",
        "RANDARRAY",
        "RANDBETWEEN",
    ] {
        assert!(!is_supported(name));
        assert_eq!(causes(&format!("_xlfn.{name}()")), [VolatileUnresolved]);
    }
    for formula in [
        "INDIRECT(\"'\"&$B$2&\"'!\"&C45)",
        "INDIRECT(A1,TRUE)+INDIRECT(A1,1)+INDIRECT(A1,TRUE())",
    ] {
        assert_eq!(causes(formula), [VolatileUnresolved]);
    }
}

#[test]
fn gap_2_indirect_with_r1c1_text_is_refused() {
    for formula in [
        "INDIRECT(Calculation_HIDE!S8,FALSE)",
        "SUM(INDIRECT(\"R1C1\", 0))",
        "INDIRECT(A1,)",
        "INDIRECT(A1,FALSE())",
        "_xlfn.INDIRECT(A1,false)",
        "INDIRECT(IF(A1,\"a,b\",\"c\"),FALSE)",
        "INDIRECT(A1,B1)",
    ] {
        assert_eq!(
            causes(formula),
            [R1c1Indirect, VolatileUnresolved],
            "{formula}"
        );
    }
}

#[test]
fn gap_3_errors_on_a_sheet_are_refused() {
    for (formula, reference) in [
        ("'Monthly table (TIC)'!#REF!", "'Monthly table (TIC)'!#REF!"),
        ("Sheet1!#REF!-#REF!", "Sheet1!#REF!"),
        ("SUM(1,'It''s'!#REF!)", "'It''s'!#REF!"),
        ("Sheet1:Sheet3!#REF!", "Sheet1:Sheet3!#REF!"),
        ("#REF!$A$1+1", "#REF!$A$1"),
    ] {
        assert_eq!(causes(formula), [deleted(reference)], "{formula}");
    }
}

#[test]
fn gap_4_unary_plus_on_text_is_refused() {
    let first_cause = |formula: &str, is_text: bool| classify(formula).first_cause(|_| is_text);
    for (formula, operand) in [
        ("+\"Text\"", "+\"Text\""),
        ("=+(\"Text\")", "+(\"Text\")"),
        ("LEN(+\"Text\")", "+\"Text\""),
        ("+IF(+L13=1,\"a\",\"b\")", "+IF(+L13=1,\"a\",\"b\")"),
        ("+CONCATENATE(\"a\",B1)", "+CONCATENATE(\"a\",B1)"),
        ("1=+IFERROR(1,\"b\")", "+IFERROR(1,\"b\")"),
        ("+VLOOKUP(A1,B:C,2)", "+VLOOKUP(A1,B:C,2)"),
        ("+TaxName", "+TaxName"),
        ("+A1:A3", "+A1:A3"),
    ] {
        assert_eq!(
            first_cause(formula, false),
            Some(plus(operand)),
            "{formula}"
        );
    }

    for (formula, operand) in [
        ("+A3", "+A3"),
        ("+'Part 2'!C10", "+'Part 2'!C10"),
        ("VLOOKUP(+B1,C:D,2,FALSE)", "+B1"),
        ("\"x\"&+A3", "+A3"),
        ("+(A3)=1", "+(A3)"),
        ("+IF(B1>0,A3,1)", "+IF(B1>0,A3,1)"),
    ] {
        assert_eq!(first_cause(formula, true), Some(plus(operand)), "{formula}");
        assert_eq!(first_cause(formula, false), None, "{formula}");
    }

    for formula in [
        "+C32+B32",
        "+D3*100+1",
        "2*+A1",
        "1-+A1&\"x\"",
        "+A1%",
        "-+A1",
        "+-A1",
        "+SUM(A1:A9)",
        "+IF(A1+B1=C1,0,1)",
        "+5",
    ] {
        assert_eq!(first_cause(formula, true), None, "{formula}");
    }
}

#[test]
fn gap_5_functions_outside_the_core_are_refused() {
    for (formula, name) in [
        (
            "GETPIVOTDATA(\"Sum of x\",Pivot!$A$3,\"Year\",2024)",
            "GETPIVOTDATA",
        ),
        ("_xlfn.REGEXEXTRACT(A1,\"[0-9]{4}\",0,0)", "REGEXEXTRACT"),
        ("SUM(_xlfn.SINGLE(A1:A3))", "SINGLE"),
        ("@A1:A3", "SINGLE"),
        ("SUM(A1#)", "ANCHORARRAY"),
        ("getpivotdata (A1)", "GETPIVOTDATA"),
        ("_xlfn._xlws.SORT(A1:A3)", "SORT"),
        ("PMT(0.1,12,1000)", "PMT"),
        ("_xludf.DUMMYFUNCTION(1)", "_XLUDF.DUMMYFUNCTION"),
    ] {
        assert!(!is_supported(name), "{name}");
        assert_eq!(causes(formula), [unsupported(name)], "{formula}");
    }
}

#[test]
fn links_to_other_workbooks_are_refused() {
    for formula in [
        "[1]Sheet1!A1",
        "'[1]Part 1'!A3",
        "'C:\\data\\[Book 2.xlsx]Sheet 1'!$A$1",
        "[1]!Rate*2",
        "SUM([1]Sheet1:Sheet3!A1)",
    ] {
        assert_eq!(causes(formula), [ExternalWorkbookLink], "{formula}");
    }
}

#[test]
fn causes_are_in_reading_order_without_repeats() {
    assert_eq!(
        causes("GETPIVOTDATA(T[a],INDIRECT(B1,FALSE))+T[a]+GETPIVOTDATA(A1)+S!#REF!"),
        [
            unsupported("GETPIVOTDATA"),
            structured("T[a]"),
            R1c1Indirect,
            VolatileUnresolved,
            deleted("S!#REF!"),
        ],
    );
}

#[test]
fn text_that_is_not_a_formula_is_refused_at_its_first_wrong_part() {
    for (formula, character) in [
        ("", 2),
        ("=", 2),
        ("=SUM(A1", 8),
        ("=SUM(A1))", 9),
        ("=A1 5", 5),
        ("=\"open", 2),
        ("='open", 2),
        ("=Table1[Col", 8),
        ("=1+", 4),
        ("=é+*", 4),
        ("=A1~B1", 4),
        ("={1,A1}", 5),
        ("=1.2.3", 2),
        ("=Sheet1!", 9),
    ] {
        assert_eq!(causes(formula), [Malformed { character }], "{formula}");
    }
}

#[test]
fn deep_nesting_is_refused_and_does_not_overflow_the_stack() {
    let nested = |levels: usize| format!("{}1{}", "(".repeat(levels), ")".repeat(levels));
    assert_eq!(causes(&nested(64)), []);
    assert!(matches!(causes(&nested(100_000))[..], [Malformed { .. }]));
    assert_eq!(causes(&format!("{}1", "+-".repeat(100_000))), []);
    assert_eq!(
        causes(&format!("{}A1", "@".repeat(100_000))),
        [unsupported("SINGLE")]
    );
}

#[test]
fn precedents_name_each_cell_and_say_when_there_can_be_more() {
    let reference = |sheet: Option<&str>, first: &str, last: &str| Reference {
        sheet: sheet.map(Into::into),
        first: first.parse().unwrap(),
        last: last.parse().unwrap(),
    };
    let found = classify("$B$2+SUM('It''s'!C3:A1,D:D)").precedents;
    assert!(!found.open);
    assert_eq!(
        found.references,
        [
            reference(None, "B2", "B2"),
            reference(Some("It's"), "A1", "C3"),
            reference(None, "D1", "D1048576"),
        ],
    );
    for open in [
        "INDIRECT(A1)",
        "OFFSET(A1,1,1)",
        "Rate*2",
        "SUM(S1:S3!A1)",
        "A1:INDEX(B:B,2)",
    ] {
        assert!(classify(open).precedents.open, "{open}");
    }
}

#[test]
fn indirect_identifies_external_and_table_references_in_literal_text() {
    for (reference, cause) in [
        ("'[1]S'!A1", ExternalWorkbookLink),
        ("[1]S!A1", ExternalWorkbookLink),
        ("Sales[Amount]", structured("Sales[Amount]")),
        ("[@Amount]", structured("[@Amount]")),
    ] {
        let formula = format!("=INDIRECT(\"{reference}\")");
        assert_eq!(causes(&formula).first(), Some(&cause), "{formula}");
    }
    assert_eq!(causes("=LEN(\"Sales[Amount]\")"), []);
}

#[test]
fn arrays_need_items_and_equal_row_widths_and_numbers_must_be_finite() {
    for formula in [
        "={}",
        "={1,,2}",
        "={1;2,3}",
        "={1,2;3}",
        "={1;}",
        "={,1}",
        "={1 2}",
        "={--1}",
        "=1E9999",
        "={-1e9999}",
    ] {
        assert!(
            matches!(causes(formula).as_slice(), [Malformed { .. }]),
            "{formula}"
        );
    }
    for formula in ["={1}", "={-1,+2;TRUE,\"x\"}", "={#N/A,#REF!}", "=1e308"] {
        assert_eq!(causes(formula), [], "{formula}");
    }
}
