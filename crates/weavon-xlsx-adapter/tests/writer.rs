#![cfg(test)]
//! The XML of each cell state, and when Excel must calculate the file.

use weavon_xlsx_adapter::{
    Cell, CellContent, CellPos, CellValue, ErrorValue, FormulaState, Number, Sheet, Workbook,
    WorkbookXml, WriteError, WriteErrorKind,
};

const KEEP: &str = r#"<calcPr calcId="191029"/>"#;
const RECALCULATE: &str = r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#;

fn number(value: f64) -> CellValue {
    Number::new(value).unwrap().into()
}

fn formula(text: &str, state: FormulaState) -> Cell {
    CellContent::formula(text, state).into()
}

fn workbook(sheets: &[(&str, &[(&str, Cell)])]) -> Workbook {
    let mut workbook = Workbook::default();
    for (name, cells) in sheets {
        let mut sheet = Sheet::new(*name);
        for (pos, cell) in *cells {
            sheet.cells.insert(pos.parse().unwrap(), cell.clone());
        }
        workbook.push(sheet).unwrap();
    }
    workbook
}

fn write(cell: Cell) -> WorkbookXml {
    WorkbookXml::write(&workbook(&[("S", &[("A1", cell)])])).unwrap()
}

fn cell_xml(cell: Cell) -> String {
    let data = write(cell).sheet_data.remove(0);
    data.strip_prefix(r#"<sheetData><row r="1">"#)
        .and_then(|data| data.strip_suffix("</row></sheetData>"))
        .unwrap()
        .to_owned()
}

fn values_with_type_and_v() -> [(CellValue, &'static str, &'static str); 8] {
    [
        (number(12.5), "", "<v>12.5</v>"),
        (number(0.0), "", "<v>0</v>"),
        ("a & b".into(), r#" t="str""#, "<v>a &amp; b</v>"),
        ("".into(), r#" t="str""#, "<v></v>"),
        (true.into(), r#" t="b""#, "<v>1</v>"),
        (false.into(), r#" t="b""#, "<v>0</v>"),
        (ErrorValue::Div0.into(), r#" t="e""#, "<v>#DIV/0!</v>"),
        (ErrorValue::NA.into(), r#" t="e""#, "<v>#N/A</v>"),
    ]
}

#[test]
fn a_cached_formula_keeps_its_value_and_makes_excel_calculate() {
    for (value, kind, v) in values_with_type_and_v() {
        let cell = formula("=SUM(B1:B3)", FormulaState::Cached(value));
        assert_eq!(write(cell.clone()).calc_pr, RECALCULATE);
        assert_eq!(
            cell_xml(cell),
            format!(r#"<c r="A1"{kind}><f>SUM(B1:B3)</f>{v}</c>"#),
        );
    }
}

#[test]
fn an_evaluated_formula_keeps_its_value_and_excel_does_not_calculate() {
    for (value, kind, v) in values_with_type_and_v() {
        let cell = formula("SUM(B1:B3)", FormulaState::Evaluated(value));
        assert_eq!(write(cell.clone()).calc_pr, KEEP);
        assert_eq!(
            cell_xml(cell),
            format!(r#"<c r="A1"{kind}><f>SUM(B1:B3)</f>{v}</c>"#),
        );
    }
}

#[test]
fn an_uncomputed_formula_has_no_value_and_makes_excel_calculate() {
    let cell = formula("=SUM(B1:B3)", FormulaState::StaleUncomputed);
    assert_eq!(write(cell.clone()).calc_pr, RECALCULATE);
    assert_eq!(cell_xml(cell), r#"<c r="A1"><f>SUM(B1:B3)</f></c>"#);
}

#[test]
fn one_cell_on_any_sheet_makes_excel_calculate_the_workbook() {
    let evaluated = || formula("1+1", FormulaState::Evaluated(number(2.0)));
    let literal = || Cell::from(number(1.0));
    let calc_pr = |last: Cell| {
        let first: &[_] = &[("A1", evaluated()), ("A2", literal())];
        let second: &[_] = &[("A1", evaluated()), ("B9", last)];
        let workbook = workbook(&[("One", first), ("Two", second), ("Three", first)]);
        WorkbookXml::write(&workbook).unwrap().calc_pr
    };
    assert_eq!(calc_pr(literal()), KEEP);
    assert_eq!(calc_pr(evaluated()), KEEP);
    let cached = FormulaState::Cached(number(2.0));
    assert_eq!(calc_pr(formula("A1", cached)), RECALCULATE);
    let stale = FormulaState::StaleUncomputed;
    assert_eq!(calc_pr(formula("A1", stale)), RECALCULATE);
}

#[test]
fn a_literal_has_no_formula() {
    for (value, expected) in [
        (number(-3.25), r#"<c r="A1"><v>-3.25</v></c>"#),
        (true.into(), r#"<c r="A1" t="b"><v>1</v></c>"#),
        (
            ErrorValue::Ref.into(),
            r#"<c r="A1" t="e"><v>#REF!</v></c>"#,
        ),
        ("text".into(), r#"<c r="A1" t="s"><v>0</v></c>"#),
    ] {
        let cell = Cell::from(value);
        assert_eq!(write(cell.clone()).calc_pr, KEEP);
        assert_eq!(cell_xml(cell), expected);
    }
}

#[test]
fn cells_are_in_row_order_with_their_styles() {
    let styled = Cell {
        content: None,
        style: Some(4),
    };
    let mut total = formula("SUM(A2:B2)", FormulaState::Evaluated(number(3.0)));
    total.style = Some(7);
    let cells: &[_] = &[
        ("AA10", total),
        ("B2", number(2.0).into()),
        ("A2", number(1.0).into()),
        ("XFD1048576", styled),
    ];
    let xml = WorkbookXml::write(&workbook(&[("S", cells), ("Empty", &[])])).unwrap();
    assert_eq!(
        xml.sheet_data,
        [
            concat!(
                "<sheetData>",
                r#"<row r="2"><c r="A2"><v>1</v></c><c r="B2"><v>2</v></c></row>"#,
                r#"<row r="10"><c r="AA10" s="7"><f>SUM(A2:B2)</f><v>3</v></c></row>"#,
                r#"<row r="1048576"><c r="XFD1048576" s="4"/></row>"#,
                "</sheetData>",
            ),
            "<sheetData></sheetData>",
        ],
    );
    assert_eq!(xml.shared_strings, None);
}

#[test]
fn literal_text_is_shared_between_sheets() {
    let one: &[_] = &[
        ("A1", Cell::from(CellValue::from("Total"))),
        ("A2", CellValue::from(" x").into()),
    ];
    let two: &[_] = &[("A1", Cell::from(CellValue::from("Total")))];
    let xml = WorkbookXml::write(&workbook(&[("One", one), ("Two", two)])).unwrap();
    assert!(xml.sheet_data[1].contains(r#"<c r="A1" t="s"><v>0</v></c>"#));
    assert_eq!(
        xml.shared_strings.unwrap(),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
            r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main""#,
            r#" count="3" uniqueCount="2"><si><t>Total</t></si>"#,
            r#"<si><t xml:space="preserve"> x</t></si></sst>"#,
        ),
    );
}

#[test]
fn text_is_escaped_in_the_formula_and_in_the_value() {
    for (text, escaped) in [
        (
            r#"<a> & "b" 'c'"#,
            "&lt;a&gt; &amp; &quot;b&quot; &apos;c&apos;",
        ),
        ("]]>", "]]&gt;"),
        ("a\tb\nc", "a\tb\nc"),
        ("a\r\nb\u{1}", "a_x000D_\nb_x0001_"),
        ("_x000D_ _x00zz_ _x41_", "_x005F_x000D_ _x00zz_ _x41_"),
        ("a\u{FFFF}\u{1F600}é", "a_xFFFF_\u{1F600}é"),
    ] {
        let state = FormulaState::Cached(text.into());
        assert_eq!(
            cell_xml(formula(text, state)),
            format!(r#"<c r="A1" t="str"><f>{escaped}</f><v>{escaped}</v></c>"#),
        );
        let shared = write(CellValue::from(text).into()).shared_strings.unwrap();
        assert!(
            shared.contains(&format!("<si><t>{escaped}</t></si>")),
            "{shared}"
        );
    }
    let state = FormulaState::Cached(" x ".into());
    assert_eq!(
        cell_xml(formula(" A1\n", state)),
        concat!(
            r#"<c r="A1" t="str"><f xml:space="preserve"> A1"#,
            "\n",
            r#"</f><v xml:space="preserve"> x </v></c>"#,
        ),
    );
}

#[test]
fn a_number_reads_back_as_the_same_number() {
    for (value, text) in [
        (0.1 + 0.2, "0.30000000000000004"),
        (1_000_000.0, "1000000"),
        (-0.0, "0"),
        (1e-5, "0.00001"),
        (1.5e-7, "1.5E-7"),
        (9_007_199_254_740_993.0, "9007199254740992"),
        (1e16, "1E16"),
        (-1.7976931348623157e308, "-1.7976931348623157E308"),
        (5e-324, "5E-324"),
    ] {
        let xml = cell_xml(number(value).into());
        assert_eq!(xml, format!(r#"<c r="A1"><v>{text}</v></c>"#));
        assert_eq!(text.parse::<f64>().unwrap(), value);
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(Number::new(value), None);
    }
}

#[test]
fn the_leading_equals_sign_is_not_stored() {
    let stale = || FormulaState::StaleUncomputed;
    let direct = CellContent::Formula {
        expr: "=A2".into(),
        state: stale(),
    };
    for content in [
        CellContent::formula("A2", stale()),
        CellContent::formula("=A2", stale()),
        direct,
    ] {
        assert_eq!(content.formula_text().unwrap(), "=A2");
        assert_eq!(cell_xml(content.into()), r#"<c r="A1"><f>A2</f></c>"#);
    }
}

#[test]
fn a_cell_that_excel_cannot_open_is_an_error_with_its_place() {
    let cached = |text: &str| FormulaState::Cached(text.into());
    let long = "é".repeat(32_768);
    let too_long = format!("\"{}\"", "a".repeat(8_191));
    for (cell, expected) in [
        (
            Cell::from(CellValue::from(&*long)),
            WriteErrorKind::TextTooLong,
        ),
        (formula("A1", cached(&long)), WriteErrorKind::TextTooLong),
        (
            formula(&too_long, cached("")),
            WriteErrorKind::FormulaTooLong,
        ),
        (formula("= ", cached("")), WriteErrorKind::EmptyFormula),
    ] {
        let error = WorkbookXml::write(&workbook(&[("Data", &[("C7", cell)])])).unwrap_err();
        let WriteError { at, kind } = error;
        assert_eq!((at.to_string().as_str(), kind), ("Data/C7", expected));
    }
    let longest = Cell::from(CellValue::from(&long[2..]));
    assert_eq!(cell_xml(longest), r#"<c r="A1" t="s"><v>0</v></c>"#);
}

#[test]
fn a_position_is_inside_the_sheet() {
    for text in ["A1", "Z9", "AA10", "AZ1", "ZZ1", "AAA1", "XFD1048576"] {
        assert_eq!(text.parse::<CellPos>().unwrap().to_string(), text);
    }
    let b7 = "$b$7".parse::<CellPos>().unwrap();
    assert_eq!((b7.row(), b7.column()), (6, 1));
    for text in [
        "", "A", "1", "A0", "XFE1", "A1048577", "A1:B2", "A01", "AAAA1", "Ä1",
    ] {
        assert!(text.parse::<CellPos>().is_err(), "{text}");
    }
    assert_eq!(CellPos::new(1_048_576, 0), None);
    assert_eq!(CellPos::new(0, 16_384), None);
}
