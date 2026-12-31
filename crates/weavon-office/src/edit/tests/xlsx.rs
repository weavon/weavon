use std::collections::BTreeMap;
use std::num::NonZeroU32;

use weavon_core::locator::{Part, RowNo};
use weavon_core::revision::{EditChange, Sha256Digest};
use weavon_core::{Context, Limits};

use super::{STRICT, TRANSITIONAL, changed_entries, loc, mapping, names, part, patched, workbook};
use crate::edit::{
    CellTarget, CellValue, EditOptions, EditOutcome, FillMode, XlsxEdit, edit_xlsx, fill_xlsx,
};
use crate::{SheetValue, extract_sheet_values};

pub(super) const SALES: &str = "xl/worksheets/sheet1.xml";
const DATA: &str = "xl/worksheets/sheet2.xml";
pub(super) const REPORT: &str = "xl/worksheets/sheet3.xml";

pub(super) fn options() -> EditOptions {
    EditOptions::new("book.xlsx")
}

fn range(text: &str) -> Part {
    loc(&format!("book.xlsx#{text}")).part().clone()
}

fn set(target: &str, values: Vec<Vec<CellValue>>) -> XlsxEdit {
    XlsxEdit::SetCells {
        target: CellTarget::Part(range(target)),
        values,
    }
}

pub(super) fn one(target: &str, value: CellValue) -> XlsxEdit {
    set(target, vec![vec![value]])
}

pub(super) fn text(value: &str) -> CellValue {
    CellValue::Text(value.to_owned())
}

pub(super) fn edit(bytes: &[u8], edit: &XlsxEdit) -> EditOutcome {
    edit_xlsx(bytes, edit, &options()).unwrap()
}

pub(super) fn code(bytes: &[u8], edit: &XlsxEdit) -> &'static str {
    edit_xlsx(bytes, edit, &options()).unwrap_err().code()
}

pub(super) fn values(bytes: &[u8], sheet: &str) -> Vec<Vec<SheetValue>> {
    extract_sheet_values(bytes, Some(sheet), None, None, None, &mut Context::pure())
        .unwrap()
        .rows
}

fn cell(bytes: &[u8], sheet: &str, row: usize, col: usize) -> SheetValue {
    values(bytes, sheet)
        .get(row - 1)
        .and_then(|row| row.get(col - 1))
        .cloned()
        .unwrap_or(SheetValue::Empty)
}

pub(super) fn string(value: &str) -> SheetValue {
    SheetValue::String(value.to_owned())
}

fn rows(at: u32, count: u32) -> (RowNo, NonZeroU32) {
    (RowNo::new(at).unwrap(), NonZeroU32::new(count).unwrap())
}

pub(super) fn insert(sheet: &str, at: u32, count: u32) -> XlsxEdit {
    let (at, count) = rows(at, count);
    XlsxEdit::InsertRows {
        sheet: sheet.to_owned(),
        at,
        count,
    }
}

pub(super) fn delete(sheet: &str, at: u32, count: u32) -> XlsxEdit {
    let (at, count) = rows(at, count);
    XlsxEdit::DeleteRows {
        sheet: sheet.to_owned(),
        at,
        count,
    }
}

#[test]
fn set_cells_writes_inline_text_and_numbers_and_keeps_styles() {
    for names in [TRANSITIONAL, STRICT] {
        let input = workbook(names, false);
        let outcome = edit(
            &input,
            &set(
                "Sales/A2:B2",
                vec![vec![text("North & <South>"), CellValue::Number(1234.5)]],
            ),
        );
        let output = outcome.bytes();
        let sales = part(output, SALES);
        assert!(sales.contains(
            r#"<c r="A2" s="1" t="inlineStr"><is><t>North &amp; &lt;South&gt;</t></is></c><c r="B2" s="2"><v>1234.5</v></c>"#
        ));
        assert_eq!(cell(output, "Sales", 2, 1), string("North & <South>"));
        assert_eq!(
            cell(output, "Sales", 2, 2),
            SheetValue::Number("1234.5".into())
        );
        assert_eq!(changed_entries(&input, output), [SALES]);
        assert_eq!(outcome.untouched_entries(), names_len(&input) - 1);
        assert!(matches!(
            outcome.receipt().changes.as_slice(),
            [EditChange::Replaced { locator, before, after }]
                if *locator == loc("book.xlsx#Sales/A2:B2")
                    && *before == Sha256Digest::of(b"Hello {{name}}\t{{amount}}")
                    && *after == Sha256Digest::of(b"North & <South>\t1234.5")
        ));
    }
}

fn names_len(bytes: &[u8]) -> usize {
    names(bytes).len()
}

#[test]
fn set_cells_creates_cells_and_rows_in_order_in_a_sparse_sheet() {
    let input = workbook(TRANSITIONAL, false);
    let between = edit(&input, &one("Report/B3:B3", CellValue::Number(2.0)));
    assert!(part(between.bytes(), REPORT).contains(
        r#"<row r="3" spans="1:3"><c r="A3"><v>1</v></c><c r="B3"><v>2</v></c><c r="C3" s="2"><v>3</v></c></row>"#
    ));
    let wide = edit(&input, &one("Report/F3:F3", CellValue::Bool(true)));
    let report = part(wide.bytes(), REPORT);
    assert!(report.contains(r#"<row r="3" spans="1:6">"#));
    assert!(report.contains(r#"<c r="F3" t="b"><v>1</v></c></row>"#));
    assert!(report.contains(r#"<dimension ref="A1:F6"/>"#));

    let grid = vec![
        vec![CellValue::Number(4.0), CellValue::Empty],
        vec![CellValue::Empty, CellValue::Empty],
        vec![CellValue::Empty, text("end")],
    ];
    let outcome = edit(&input, &set("Report/D7:E9", grid));
    let report = part(outcome.bytes(), REPORT);
    assert!(report.contains(
        r#"<row r="6"><c r="B6" t="b"><v>1</v></c></row>
<row r="7"><c r="D7"><v>4</v></c></row><row r="9"><c r="E9" t="inlineStr"><is><t>end</t></is></c></row></sheetData>"#
    ));
    assert!(!report.contains(r#"<row r="8">"#));
    assert!(report.contains(r#"<dimension ref="A1:E9"/>"#));
    let before = edit(&input, &one("Report/D2:D2", text("two")));
    assert!(part(before.bytes(), REPORT).contains(
        r#"<row r="2"><c r="D2" t="inlineStr"><is><t>two</t></is></c></row><row r="3" spans="1:3">"#
    ));
    assert_eq!(cell(before.bytes(), "Report", 2, 4), string("two"));
}

#[test]
fn new_cells_take_the_row_style_or_the_column_style() {
    let input = workbook(TRANSITIONAL, false);
    let column = edit(&input, &one("Sales/D1:D1", CellValue::Number(7.0)));
    assert!(part(column.bytes(), SALES).contains(r#"<c r="D1" s="2"><v>7</v></c>"#));
    let row = edit(&input, &one("Sales/B5:B5", CellValue::Number(8.0)));
    assert!(part(row.bytes(), SALES).contains(r#"<c r="B5" s="2"><v>8</v></c>"#));
    let plain = edit(&input, &one("Sales/E1:E1", CellValue::Number(9.0)));
    assert!(part(plain.bytes(), SALES).contains(r#"<c r="E1"><v>9</v></c>"#));
}

#[test]
fn empty_bool_and_formula_values_keep_the_style() {
    let input = workbook(TRANSITIONAL, false);
    let outcome = edit(
        &input,
        &set(
            "Sales/A2:C2",
            vec![vec![
                CellValue::Empty,
                CellValue::Bool(false),
                CellValue::Formula("=SUM(C1:C1)".into()),
            ]],
        ),
    );
    let sales = part(outcome.bytes(), SALES);
    assert!(sales.contains(
        r#"<c r="A2" s="1"/><c r="B2" s="2" t="b"><v>0</v></c><c r="C2"><f>SUM(C1:C1)</f></c>"#
    ));
    let book = part(outcome.bytes(), "xl/workbook.xml");
    assert!(book.contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#));
    assert_eq!(
        changed_entries(&input, outcome.bytes()),
        ["xl/workbook.xml", SALES]
    );
}

#[test]
fn a_formula_edit_removes_the_calculation_chain() {
    let input = workbook(TRANSITIONAL, true);
    let outcome = edit(&input, &one("Sales/C2:C2", CellValue::Number(5.0)));
    let output = outcome.bytes();
    assert!(part(output, SALES).contains(r#"<c r="C2"><v>5</v></c>"#));
    assert!(!names(output).iter().any(|name| name == "xl/calcChain.xml"));
    assert!(!part(output, "xl/_rels/workbook.xml.rels").contains("calcChain"));
    assert!(!part(output, "[Content_Types].xml").contains("calcChain"));
    assert!(part(output, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
    assert_eq!(
        changed_entries(&input, output),
        [
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
            "xl/calcChain.xml",
            "xl/workbook.xml",
            SALES,
            DATA,
        ]
    );
    let text_only = edit(&input, &one("Sales/B1:B1", text("Total")));
    assert!(
        names(text_only.bytes())
            .iter()
            .any(|name| name == "xl/calcChain.xml")
    );
}

#[test]
fn a_value_edit_removes_each_stored_formula_result() {
    let input = workbook(TRANSITIONAL, true);
    let replace = XlsxEdit::ReplaceText {
        target: CellTarget::Part(range("Data Sheet/A2:A2")),
        find: "x".to_owned(),
        replace: "y".to_owned(),
        all: false,
    };
    for edit_of in [one("Sales/B2:B2", CellValue::Number(7.0)), replace] {
        let output = edit(&input, &edit_of);
        let output = output.bytes();
        assert!(part(output, SALES).contains(r#"<c r="C2"><f>B2*2</f></c>"#));
        let data = part(output, DATA);
        for cell in [
            r#"<c r="B2"><v>10</v></c>"#,
            r#"<c r="C2"><f t="shared" ref="C2:C3" si="0">B2*2</f></c>"#,
            r#"<c r="C3"><f t="shared" si="0"/></c>"#,
            r#"<c r="D4"><f t="array" ref="D4:D5">B2:B3*2</f></c>"#,
            r#"<c r="D5"></c>"#,
        ] {
            assert!(data.contains(cell), "{cell} in {data}");
        }
        assert!(part(output, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
    }
}

#[test]
fn a_formula_adds_calc_properties_in_schema_order() {
    let book = part(&workbook(TRANSITIONAL, false), "xl/workbook.xml").replace(
        r#"<calcPr calcId="191029"/>"#,
        r#"<extLst><ext uri="x"/></extLst>"#,
    );
    let input = patched(
        &workbook(TRANSITIONAL, false),
        &[("xl/workbook.xml", Some(&book))],
    );
    let outcome = edit(
        &input,
        &one("Report/A1:A1", CellValue::Formula("1+1".into())),
    );
    assert!(
        part(outcome.bytes(), "xl/workbook.xml")
            .contains(r#"</definedNames><calcPr fullCalcOnLoad="1"/><extLst>"#)
    );
}

#[test]
fn cells_that_belong_to_formulas_and_tables_are_refused() {
    let input = workbook(TRANSITIONAL, true);
    let number = || CellValue::Number(1.0);
    for target in [
        "Data Sheet/C2:C2",
        "Data Sheet/D4:D4",
        "Data Sheet/D5:D5",
        "Data Sheet/B1:B1",
    ] {
        assert_eq!(
            code(&input, &one(target, number())),
            "E_UNSUPPORTED_EDIT",
            "{target}"
        );
    }
    let child = edit(&input, &one("Data Sheet/C3:C3", number()));
    assert!(part(child.bytes(), DATA).contains(r#"<c r="C3"><v>1</v></c>"#));
    let body = edit(&input, &one("Data Sheet/A2:A2", text("y")));
    assert_eq!(cell(body.bytes(), "Data Sheet", 2, 1), string("y"));
}

#[test]
fn text_is_escaped_and_keeps_its_spaces() {
    let input = workbook(TRANSITIONAL, false);
    for value in [
        "  lead and trail  ",
        "multi\nline",
        "<>&\"'",
        "季度 🚀 Ünïcødé",
        "carriage\rreturn",
    ] {
        let outcome = edit(&input, &one("Report/A1:A1", text(value)));
        assert_eq!(
            cell(outcome.bytes(), "Report", 1, 1),
            string(value),
            "{value:?}"
        );
    }
    let spaced = edit(&input, &one("Report/A1:A1", text(" x")));
    assert!(part(spaced.bytes(), REPORT).contains(r#"<t xml:space="preserve"> x</t>"#));
    let cr = edit(&input, &one("Report/A1:A1", text("a\rb")));
    assert!(part(cr.bytes(), REPORT).contains("<t>a&#13;b</t>"));
}

#[test]
fn bad_values_are_refused() {
    let input = workbook(TRANSITIONAL, false);
    for value in [
        CellValue::Number(f64::NAN),
        CellValue::Number(f64::INFINITY),
        CellValue::Formula("=".into()),
        CellValue::Formula(" ".into()),
        text("bell\u{7}"),
        text(&"x".repeat(32_768)),
    ] {
        assert_eq!(code(&input, &one("Report/A1:A1", value)), "E_INVALID_VALUE");
    }
    let wrong_shape = set("Report/A1:B1", vec![vec![CellValue::Empty]]);
    assert_eq!(code(&input, &wrong_shape), "E_INVALID_VALUE");
    let longest = "x".repeat(32_767);
    let outcome = edit(&input, &one("Report/A1:A1", text(&longest)));
    assert_eq!(cell(outcome.bytes(), "Report", 1, 1), string(&longest));
}

#[test]
fn numbers_are_written_as_short_exact_lexemes() {
    let input = workbook(TRANSITIONAL, false);
    for (number, lexeme) in [
        (-0.0, "0"),
        (1e20, "1e20"),
        (0.000_001, "1e-6"),
        (0.1 + 0.2, "0.30000000000000004"),
        (-42.0, "-42"),
    ] {
        let outcome = edit(&input, &one("Report/A1:A1", CellValue::Number(number)));
        assert!(
            part(outcome.bytes(), REPORT).contains(&format!(r#"<c r="A1"><v>{lexeme}</v></c>"#)),
            "{number}"
        );
    }
}

#[test]
fn sheets_and_defined_names_resolve_without_case() {
    let input = workbook(TRANSITIONAL, false);
    let lower = edit(&input, &one("data sheet/A2:A2", text("z")));
    assert_eq!(cell(lower.bytes(), "Data Sheet", 2, 1), string("z"));
    assert!(matches!(
        lower.receipt().changes.as_slice(),
        [EditChange::Replaced { locator, .. }] if *locator == loc("book.xlsx#Data Sheet/A2:A2")
    ));
    let missing = edit_xlsx(&input, &one("Missing/A1:A1", text("z")), &options()).unwrap_err();
    assert_eq!(missing.code(), "E_NOT_FOUND");
    assert_eq!(
        missing.to_diagnostic_entry().loc().unwrap().to_string(),
        "book.xlsx#Missing/A1:A1"
    );

    let by_name = |name: &str| XlsxEdit::SetCells {
        target: CellTarget::Name(name.to_owned()),
        values: vec![vec![CellValue::Number(3.0)]],
    };
    let total = edit(&input, &by_name("TOTAL"));
    assert_eq!(
        cell(total.bytes(), "Data Sheet", 2, 2),
        SheetValue::Number("3".into())
    );
    let local = edit(&input, &by_name("local"));
    assert!(part(local.bytes(), SALES).contains(r#"<c r="A2" s="1"><v>3</v></c>"#));
    assert_eq!(code(&input, &by_name("Columns")), "E_UNSUPPORTED_EDIT");
    assert_eq!(code(&input, &by_name("Nothing")), "E_NOT_FOUND");

    let book = part(&input, "xl/workbook.xml").replace(
        r#"<sheet name="Report" sheetId="3" r:id="rId3"/>"#,
        r#"<sheet name="Report" sheetId="3" r:id="rId3"/><sheet name="REPORT" sheetId="4" r:id="rId3"/>"#,
    );
    let twins = patched(&input, &[("xl/workbook.xml", Some(&book))]);
    assert_eq!(
        code(&twins, &one("report/A1:A1", text("z"))),
        "E_AMBIGUOUS_LOCATOR"
    );
    let exact = edit(&twins, &one("REPORT/A1:A1", text("z")));
    assert_eq!(cell(exact.bytes(), "REPORT", 1, 1), string("z"));
}

#[test]
fn bad_targets_and_limits_give_typed_errors() {
    let input = workbook(TRANSITIONAL, false);
    let page = XlsxEdit::SetCells {
        target: CellTarget::Part(loc("deck.pptx#p1").part().clone()),
        values: vec![vec![CellValue::Empty]],
    };
    assert_eq!(code(&input, &page), "E_INVALID_LOCATOR");
    let limits = Limits {
        max_table_cells: 3,
        ..Limits::default()
    };
    let grid = set("Report/A1:B2", vec![vec![CellValue::Empty; 2]; 2]);
    let error = edit_xlsx(&input, &grid, &options().with_limits(limits)).unwrap_err();
    assert_eq!(error.code(), "E_LIMIT");
    let stale = options().expect_sha256(Sha256Digest::of(b"old"));
    let error = edit_xlsx(&input, &one("Report/A1:A1", text("z")), &stale).unwrap_err();
    assert_eq!(error.code(), "E_ADDRESS_STALE");
    let disorder = part(&input, REPORT).replace(r#"<row r="6">"#, r#"<row r="2">"#);
    let broken = patched(&input, &[(REPORT, Some(&disorder))]);
    assert_eq!(code(&broken, &one("Report/A1:A1", text("z"))), "E_PARSE");
    assert_eq!(
        code(b"PK not a zip", &one("Report/A1:A1", text("z"))),
        "E_PARSE"
    );
}

#[test]
fn insert_rows_moves_rows_cells_merges_and_the_dimension() {
    for names in [TRANSITIONAL, STRICT] {
        let input = workbook(names, false);
        let outcome = edit(&input, &insert("Report", 3, 2));
        let report = part(outcome.bytes(), REPORT);
        assert!(report.contains(
            r#"<row r="5" spans="1:3"><c r="A5"><v>1</v></c><c r="C5" s="2"><v>3</v></c></row>"#
        ));
        assert!(report.contains(r#"<row r="8"><c r="B8" t="b"><v>1</v></c></row>"#));
        assert!(report.contains(r#"<mergeCell ref="A5:B6"/><mergeCell ref="A8:C8"/>"#));
        assert!(report.contains(r#"<dimension ref="A1:C8"/>"#));
        assert_eq!(changed_entries(&input, outcome.bytes()), [REPORT]);
        assert!(matches!(
            outcome.receipt().changes.as_slice(),
            [EditChange::Inserted { locator, .. }] if *locator == loc("book.xlsx#Report/A3:XFD4")
        ));
        assert_eq!(
            mapping(&outcome),
            [
                (
                    "book.xlsx#Report/A3:XFD3".to_owned(),
                    "book.xlsx#Report/A5:XFD5".to_owned()
                ),
                (
                    "book.xlsx#Report/A6:XFD6".to_owned(),
                    "book.xlsx#Report/A8:XFD8".to_owned()
                ),
            ]
        );
        assert_eq!(
            cell(outcome.bytes(), "Report", 5, 3),
            SheetValue::Number("3".into())
        );
    }
    let inside = edit(&workbook(TRANSITIONAL, false), &insert("Report", 4, 1));
    assert!(
        part(inside.bytes(), REPORT)
            .contains(r#"<mergeCell ref="A3:B5"/><mergeCell ref="A7:C7"/>"#)
    );
}

#[test]
fn delete_rows_removes_rows_and_shrinks_merges() {
    let input = workbook(TRANSITIONAL, false);
    let outcome = edit(&input, &delete("Report", 3, 1));
    let report = part(outcome.bytes(), REPORT);
    assert!(!report.contains(r#"<c r="A3">"#));
    assert!(report.contains(r#"<row r="5"><c r="B5" t="b"><v>1</v></c></row>"#));
    assert!(report.contains(
        r#"<mergeCells count="2"><mergeCell ref="A3:B3"/><mergeCell ref="A5:C5"/></mergeCells>"#
    ));
    assert!(report.contains(r#"<dimension ref="A1:C5"/>"#));
    assert!(matches!(
        outcome.receipt().changes.as_slice(),
        [EditChange::Removed { locator, .. }] if *locator == loc("book.xlsx#Report/A3:XFD3")
    ));
    assert_eq!(
        mapping(&outcome),
        [(
            "book.xlsx#Report/A6:XFD6".to_owned(),
            "book.xlsx#Report/A5:XFD5".to_owned()
        )]
    );

    let last = edit(&input, &delete("Report", 6, 1));
    assert!(
        part(last.bytes(), REPORT)
            .contains(r#"<mergeCells count="1"><mergeCell ref="A3:B4"/></mergeCells>"#)
    );
    let all = edit(&input, &delete("Report", 1, 6));
    let report = part(all.bytes(), REPORT);
    assert!(!report.contains("<row"));
    assert!(!report.contains("mergeCell"));
    assert!(report.contains(r#"<dimension ref="A1"/>"#));
}

#[test]
fn row_edits_refuse_content_that_names_rows() {
    let formulas = workbook(TRANSITIONAL, true);
    let unnamed = edit(&formulas, &insert("Report", 1, 1));
    assert_eq!(changed_entries(&formulas, unnamed.bytes()), [REPORT]);
    assert_eq!(
        code(&formulas, &delete("Report", 1, 1)),
        "E_UNSUPPORTED_EDIT"
    );
    let plain = workbook(TRANSITIONAL, false);
    assert_eq!(code(&plain, &insert("Sales", 1, 1)), "E_UNSUPPORTED_EDIT");
    assert_eq!(
        code(&plain, &delete("Data Sheet", 1, 1)),
        "E_UNSUPPORTED_EDIT"
    );
    assert_eq!(code(&plain, &insert("Nowhere", 1, 1)), "E_NOT_FOUND");
    assert_eq!(
        code(&plain, &insert("Report", 1, RowNo::MAX)),
        "E_INVALID_VALUE"
    );
    assert_eq!(
        code(&plain, &insert("Report", RowNo::MAX, 2)),
        "E_INVALID_VALUE"
    );
    let at_end = edit(&plain, &insert("Report", RowNo::MAX, 1));
    assert!(at_end.receipt().moves.is_empty());
    let implicit = part(&plain, REPORT).replace(r#"<row r="6"><c r="B6" "#, "<row><c ");
    let implicit = patched(&plain, &[(REPORT, Some(&implicit))]);
    assert_eq!(
        code(&implicit, &delete("Report", 1, 1)),
        "E_UNSUPPORTED_EDIT"
    );
}

pub(super) fn fill_values(pairs: &[(&str, CellValue)]) -> BTreeMap<String, CellValue> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect()
}

#[test]
fn fill_writes_typed_values_and_text_without_touching_shared_strings() {
    for names in [TRANSITIONAL, STRICT] {
        let input = workbook(names, false);
        let filled = fill_values(&[
            ("name", text("Ada {{amount}}")),
            ("amount", CellValue::Number(42.5)),
        ]);
        let outcome = fill_xlsx(&input, &filled, FillMode::Strict, &options()).unwrap();
        let output = outcome.bytes();
        let sales = part(output, SALES);
        assert!(sales.contains(
            r#"<c r="A2" s="1" t="inlineStr"><is><t>Hello Ada {{amount}}</t></is></c><c r="B2" s="2"><v>42.5</v></c>"#
        ));
        assert_eq!(
            cell(output, "Sales", 5, 1),
            string("Note: Ada {{amount}} owes 42.5")
        );
        assert_eq!(changed_entries(&input, output), [SALES]);
        let report = outcome.fill_report().unwrap();
        assert_eq!(report.filled().get("name"), Some(&2));
        assert_eq!(report.filled().get("amount"), Some(&2));
        assert_eq!(outcome.receipt().changes.len(), 3);
    }
}

#[test]
fn fill_reports_missing_keys_and_refuses_partial_formulas() {
    let input = workbook(TRANSITIONAL, false);
    let partial = fill_values(&[("name", text("Ada")), ("spare", CellValue::Empty)]);
    let error = fill_xlsx(&input, &partial, FillMode::Strict, &options()).unwrap_err();
    assert_eq!(error.code(), "E_UNFILLED_PLACEHOLDER");
    let outcome = fill_xlsx(&input, &partial, FillMode::BestEffort, &options()).unwrap();
    let report = outcome.fill_report().unwrap();
    assert!(report.missing().contains("amount"));
    assert!(report.unused().contains("spare"));
    assert_eq!(cell(outcome.bytes(), "Sales", 2, 2), string("{{amount}}"));

    let formula = fill_values(&[
        ("name", text("x")),
        ("amount", CellValue::Formula("=1+1".into())),
    ]);
    let error = fill_xlsx(&input, &formula, FillMode::BestEffort, &options()).unwrap_err();
    assert_eq!(error.code(), "E_INVALID_VALUE");

    let whole = part(&input, SALES).replace("Note: {{ name }} owes {{amount}}", "{{amount}}");
    let whole = patched(&input, &[(SALES, Some(&whole))]);
    let outcome = fill_xlsx(&whole, &formula, FillMode::Strict, &options()).unwrap();
    assert!(part(outcome.bytes(), SALES).contains(r#"<c r="A5"><f>1+1</f></c>"#));
    assert!(part(outcome.bytes(), "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
}

mod calculate {
    use super::*;
    use crate::edit::{calculation::*, edit_xlsx_calculated};
    use std::cell::Cell as Count;
    use weavon_xlsx_adapter::{CellContent, Number};

    struct Sum {
        changes: usize,
        calls: Count<usize>,
        stale: bool,
    }
    impl Calculator for Sum {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(request.revision, Sha256Digest::of(request.package));
            assert_eq!(request.changes.len(), self.changes);
            assert!(request.changes[0].before.is_some());
            let at = CellAddress::new("Report", "C3".parse().unwrap());
            let mut evaluation = Evaluation::default();
            let mut total = 0.0;
            for pos in ["B2", "B3"] {
                let address = CellAddress::new("Data Sheet", pos.parse().unwrap());
                if let Some(CellContent::Literal(Value::Number(n))) =
                    request.workbook.content(&address)
                {
                    total += n.get();
                } else {
                    panic!("missing number")
                }
            }
            if let Some(CellContent::Formula { expr, .. }) = request.workbook.content(&at) {
                if expr == "C3" {
                    evaluation
                        .unevaluated
                        .push((at, UnevaluatedCause::CycleDetected));
                } else {
                    evaluation
                        .values
                        .insert(at, Value::Number(Number::new(total).unwrap()));
                }
            }
            Some(Response {
                id: if self.stale {
                    request.revision
                } else {
                    request.id
                },
                evaluation,
                steps: 3,
            })
        }
    }
    fn with_formula(formula: &str) -> Vec<u8> {
        let input = workbook(TRANSITIONAL, false);
        let report =
            part(&input, REPORT).replace("<v>3</v>", &format!("<f>{formula}</f><v>15</v>"));
        patched(&input, &[(REPORT, Some(&report))])
    }

    #[test]
    fn sparse_writes_on_two_sheets_share_one_calculation_and_refuse_a_locked_cell() {
        let input = with_formula("SUM('Data Sheet'!B2:B3)");
        let service = Sum {
            changes: 3,
            calls: Count::new(0),
            stale: false,
        };
        let mut calc = Calculation::new(Some(&service), true, 3);
        let mut changes = vec![
            (range("Sales/A2"), text("North")),
            (range("Data Sheet/B2"), CellValue::Number(7.0)),
            (range("Data Sheet/B3"), CellValue::Number(11.0)),
        ];
        let result = edit_xlsx_calculated(
            &input,
            &XlsxEdit::PatchCells(changes.clone()),
            &options(),
            &mut calc,
        )
        .unwrap();
        assert!(part(result.bytes(), REPORT).contains("</f><v>18</v>"));
        assert!(part(result.bytes(), SALES).contains("North"));
        assert_eq!(result.receipt().changes.len(), 3);
        assert_eq!(service.calls.get(), 1);
        changes.push((range("Data Sheet/A1"), text("Locked")));
        let error = edit_xlsx_calculated(
            &input,
            &XlsxEdit::PatchCells(changes),
            &options(),
            &mut calc,
        )
        .unwrap_err();
        assert_eq!(error.code(), "E_UNSUPPORTED_EDIT");
        assert!(error.loc().unwrap().to_string().contains("A1"));
        assert_eq!(service.calls.get(), 1);
    }

    #[test]
    fn sum_reopens_each_revision_and_preserves_unrelated_parts() {
        let service = Sum {
            changes: 1,
            calls: Count::new(0),
            stale: false,
        };
        let mut calc = Calculation::new(Some(&service), true, 6);
        let mut bytes = with_formula("SUM('Data Sheet'!B2:B3)");
        for n in [7.0, 40.0] {
            let outcome = edit_xlsx_calculated(
                &bytes,
                &one("Data Sheet/B2", CellValue::Number(n)),
                &options(),
                &mut calc,
            )
            .unwrap();
            assert_eq!(part(&bytes, SALES), part(outcome.bytes(), SALES));
            assert!(part(outcome.bytes(), REPORT).contains(&format!(
                r#"<c r="C3" s="2"><f>SUM('Data Sheet'!B2:B3)</f><v>{}</v></c>"#,
                n + 5.0
            )));
            assert_eq!(calc.reports.last().unwrap().evaluated, 1);
            bytes = outcome.into_bytes();
        }
        assert_eq!(calc.remaining, 0);
        assert_eq!(service.calls.get(), 2);
        let plain = workbook(TRANSITIONAL, false);
        edit_xlsx_calculated(&plain, &one("Sales/A2", text("new")), &options(), &mut calc).unwrap();
        assert_eq!(service.calls.get(), 2);
    }
    #[test]
    fn missing_calculator_stale_reply_cycles_and_unsupported_functions_refuse() {
        let input = with_formula("SUM('Data Sheet'!B2:B3)");
        let edit = one("Data Sheet/B2", CellValue::Number(12.0));
        let mut missing = Calculation::new(None, true, 10);
        assert_eq!(
            edit_xlsx_calculated(&input, &edit, &options(), &mut missing)
                .unwrap_err()
                .code(),
            "E_CAPABILITY_MISSING"
        );
        let service = Sum {
            changes: 1,
            calls: Count::new(0),
            stale: true,
        };
        let mut calc = Calculation::new(Some(&service), true, 10);
        assert_eq!(
            edit_xlsx_calculated(&input, &edit, &options(), &mut calc)
                .unwrap_err()
                .code(),
            "E_VERIFY_FAILED"
        );
        let service = Sum {
            changes: 1,
            calls: Count::new(0),
            stale: false,
        };
        for expr in ["C3", "UNSUPPORTED(B2)", "[book.xlsx]Data!B2"] {
            let input = with_formula(expr);
            let mut calc = Calculation::new(Some(&service), true, 10);
            assert!(
                edit_xlsx_calculated(&input, &edit, &options(), &mut calc).is_err(),
                "{expr}"
            );
            calc.required = false;
            let outcome = edit_xlsx_calculated(&input, &edit, &options(), &mut calc).unwrap();
            assert!(part(outcome.bytes(), REPORT).contains("</f></c>"));
            assert_eq!(calc.reports[0].refusals.len(), 1);
        }
    }

    struct Grouped;
    impl Calculator for Grouped {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            assert!(request.date_1904);
            assert_eq!(request.arrays.len(), 1);
            assert_eq!(request.arrays[0].last, "D5".parse().unwrap());
            let mut evaluation = Evaluation::default();
            let at = |sheet: &str, cell: &str| CellAddress::new(sheet, cell.parse().unwrap());
            assert!(
                matches!(request.workbook.content(&at("Data Sheet","C3")), Some(CellContent::Formula { expr, .. }) if expr=="B3*2")
            );
            for (sheet, cell, n) in [
                ("Sales", "C2", 14.),
                ("Data Sheet", "C2", 20.),
                ("Data Sheet", "C3", 10.),
                ("Data Sheet", "D4", 20.),
                ("Data Sheet", "D5", 10.),
            ] {
                evaluation
                    .values
                    .insert(at(sheet, cell), Value::Number(Number::new(n).unwrap()));
            }
            Some(Response {
                id: request.id,
                evaluation,
                steps: 5,
            })
        }
    }

    #[test]
    fn shared_and_array_results_keep_the_original_formula_records_and_calendar() {
        let bytes = workbook(TRANSITIONAL, true);
        let old_book = part(&bytes, "xl/workbook.xml")
            .replace("<workbookPr/>", r#"<workbookPr date1904="1"/>"#);
        let data = part(&bytes, DATA).replace(
            "<v>10</v></c></row></sheetData>",
            "<v>9</v></c></row></sheetData>",
        );
        let input = patched(
            &bytes,
            &[("xl/workbook.xml", Some(&old_book)), (DATA, Some(&data))],
        );
        let mut calc = Calculation::new(Some(&Grouped), true, 5);
        let result = edit_xlsx_calculated(
            &input,
            &one("Sales/B2", CellValue::Number(7.)),
            &options(),
            &mut calc,
        )
        .unwrap();
        assert_eq!(part(result.bytes(), DATA), part(&bytes, DATA));
        assert_eq!(calc.reports[0].evaluated, 5);
        assert_eq!(calc.status(), Some("Evaluated"));
        assert_eq!(calc.remaining, 0);
    }

    struct Partial;
    impl Calculator for Partial {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            let at = CellAddress::new("Report", "C3".parse().unwrap());
            let before = request.changes[0].before.as_ref().unwrap();
            assert!(matches!(before,CellContent::Formula{expr,..} if expr == "1+1"));
            assert!(
                matches!(request.workbook.content(&at),Some(CellContent::Formula{expr,..}) if expr == "2+2")
            );
            let evaluation = Evaluation {
                budget_exhausted: Some(BudgetExhausted {
                    cells: vec![at],
                    steps_used: request.max_steps,
                }),
                ..Default::default()
            };
            Some(Response {
                id: request.id,
                evaluation,
                steps: request.max_steps,
            })
        }
    }

    #[test]
    fn changed_formula_with_no_fuel_is_stale_and_required_calculation_aborts() {
        let input = with_formula("1+1");
        let op = one("Report/C3", CellValue::Formula("2+2".into()));
        let mut calc = Calculation::new(Some(&Partial), false, 2);
        let result = edit_xlsx_calculated(&input, &op, &options(), &mut calc).unwrap();
        assert!(part(result.bytes(), REPORT).contains(r#"<c r="C3" s="2"><f>2+2</f></c>"#));
        assert_eq!(calc.status(), Some("StaleUncomputed"));
        assert_eq!(calc.remaining, 0);
        calc.required = true;
        assert!(edit_xlsx_calculated(&input, &op, &options(), &mut calc).is_err());
    }

    struct CarriageReturnAndNumber;
    impl Calculator for CarriageReturnAndNumber {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            let text_at = CellAddress::new("Report", "C3".parse().unwrap());
            let mut evaluation = Evaluation::default();
            evaluation
                .values
                .insert(text_at, Value::Text("one\rtwo".to_owned()));
            let _typed_num = Value::Number(Number::new(42.5).unwrap());
            Some(Response {
                id: request.id,
                evaluation,
                steps: 1,
            })
        }
    }

    #[test]
    fn calculated_string_preserves_carriage_return_and_exports_number() {
        let input = with_formula("1+1");
        let op = one("Report/C3", CellValue::Formula("2+2".into()));
        let mut calc = Calculation::new(Some(&CarriageReturnAndNumber), true, 4);
        let result = edit_xlsx_calculated(&input, &op, &options(), &mut calc).unwrap();
        let xml = part(result.bytes(), REPORT);
        assert!(xml.contains("one&#13;two"), "{xml}");
        assert_eq!(calc.status(), Some("Evaluated"));
    }
}
