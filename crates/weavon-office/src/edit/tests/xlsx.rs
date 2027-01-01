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
        r#"<c r="A2" s="1"/><c r="B2" s="2" t="b"><v>0</v></c><c r="C2"><f>SUM(C1:C1)</f><v>45000</v></c>"#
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
fn a_value_edit_recalculates_supported_formulas_and_clears_unsupported_results() {
    let input = workbook(TRANSITIONAL, true);
    let sales_edit = edit(&input, &one("Sales/B2:B2", CellValue::Number(7.0)));
    assert!(
        part(sales_edit.bytes(), SALES).contains(r#"<c r="C2"><f>B2*2</f><v>14</v></c>"#),
        "{}",
        part(sales_edit.bytes(), SALES)
    );
    assert_eq!(
        changed_entries(&input, sales_edit.bytes()),
        ["xl/workbook.xml", SALES]
    );
    assert!(
        sales_edit.warnings().is_empty(),
        "{:?}",
        sales_edit.warnings()
    );

    let replace = XlsxEdit::ReplaceText {
        target: CellTarget::Part(range("Sales/B2:B2")),
        find: "amount".to_owned(),
        replace: "value".to_owned(),
        all: false,
    };
    let text_edit = edit(&input, &replace);
    assert!(
        part(text_edit.bytes(), SALES).contains(r#"<c r="C2" t="e"><f>B2*2</f><v>#VALUE!</v></c>"#),
        "{}",
        part(text_edit.bytes(), SALES)
    );
    assert_eq!(
        changed_entries(&input, text_edit.bytes()),
        ["xl/sharedStrings.xml", "xl/workbook.xml", SALES]
    );

    let data_edit = edit(&input, &one("Data Sheet/B2:B2", CellValue::Number(12.0)));
    let data = part(data_edit.bytes(), DATA);
    for cell in [
        r#"<c r="B2"><v>12</v></c>"#,
        r#"<c r="C2"><f t="shared" ref="C2:C3" si="0">B2*2</f><v>24</v></c>"#,
        r#"<c r="C3"><f t="shared" si="0"/><v>10</v></c>"#,
        r#"<c r="D4"><f t="array" ref="D4:D5">B2:B3*2</f></c>"#,
        r#"<c r="D5"></c>"#,
    ] {
        assert!(data.contains(cell), "{cell} in {data}");
    }
    assert_eq!(
        changed_entries(&input, data_edit.bytes()),
        ["xl/workbook.xml", DATA]
    );
    assert!(part(data_edit.bytes(), "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
    assert!(
        data_edit
            .warnings()
            .iter()
            .any(|w| w.code == crate::XLSX_FORMULA_UNCACHED_CODE && w.message.contains("D4")),
        "expected uncached warning for array formula D4: {:?}",
        data_edit.warnings()
    );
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
    assert!(part(outcome.bytes(), SALES).contains(r#"<c r="A5"><f>1+1</f><v>2</v></c>"#));
    assert!(part(outcome.bytes(), "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
}

fn custom_three_sheet_book(data_rows: &str, totals_rows: &str) -> Vec<u8> {
    let base = workbook(TRANSITIONAL, false);
    let s1 = format!(
        r#"<worksheet xmlns="{s}"><sheetData>{data_rows}</sheetData></worksheet>"#,
        s = TRANSITIONAL.s
    );
    let s2 = format!(
        r#"<worksheet xmlns="{s}"><sheetData>{totals_rows}</sheetData></worksheet>"#,
        s = TRANSITIONAL.s
    );
    let s3 = format!(
        r#"<worksheet xmlns="{s}"><sheetData><row r="1"><c r="A1"><v>11</v></c></row></sheetData></worksheet>"#,
        s = TRANSITIONAL.s
    );
    patched(
        &base,
        &[(SALES, Some(&s1)), (DATA, Some(&s2)), (REPORT, Some(&s3))],
    )
}

#[test]
fn edit_leaves_unrelated_worksheets_byte_identical_with_no_warnings() {
    let sibling = custom_three_sheet_book(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*2</f><v>4</v></c></row>"#,
        r#"<row r="1"><c r="A1"><f>SIN(1.5707963267948966)</f><v>1</v></c></row>"#,
    );
    let out_sib = edit(&sibling, &one("Sales/A1:A1", CellValue::Number(10.0)));
    assert_eq!(
        changed_entries(&sibling, out_sib.bytes()),
        ["xl/workbook.xml", SALES]
    );
    assert!(out_sib.warnings().is_empty(), "{:?}", out_sib.warnings());
    assert!(part(out_sib.bytes(), DATA).contains("<v>1</v>"));

    let constant = custom_three_sheet_book(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*2</f><v>4</v></c></row>"#,
        r#"<row r="1"><c r="A1" t="n"><f>Report!A1</f><v>11</v></c></row>"#,
    );
    let out_const = edit(&constant, &one("Sales/A1:A1", CellValue::Number(10.0)));
    assert_eq!(
        changed_entries(&constant, out_const.bytes()),
        ["xl/workbook.xml", SALES]
    );
    assert!(
        out_const.warnings().is_empty(),
        "{:?}",
        out_const.warnings()
    );
}

#[test]
fn edit_resolves_implicit_cell_and_row_coordinates_for_recalculation() {
    let implicit = custom_three_sheet_book(
        r#"<row r="1"><c r="A1"><v>2</v></c><c><f>A1*2</f><v>4</v></c><c r="C1"><f>B1+1</f><v>5</v></c></row><row><c><f>C1+10</f><v>15</v></c></row>"#,
        "",
    );
    let out_imp = edit(&implicit, &one("Sales/A1:A1", CellValue::Number(10.0)));
    let imp_xml = part(out_imp.bytes(), SALES);
    assert!(imp_xml.contains("<c><f>A1*2</f><v>20</v></c>"), "{imp_xml}");
    assert!(
        imp_xml.contains(r#"<c r="C1"><f>B1+1</f><v>21</v></c>"#),
        "{imp_xml}"
    );
    assert!(
        imp_xml.contains("<c><f>C1+10</f><v>31</v></c>"),
        "{imp_xml}"
    );
}

#[test]
fn edit_clears_data_table_followers_and_warns_dependents() {
    let data_table = custom_three_sheet_book(
        concat!(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1*2</f><v>4</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="dataTable" ref="B2:B3" r1="A1"/><v>6</v></c><c r="C2"><f>B3+1</f><v>9</v></c></row>"#,
            r#"<row r="3"><c r="A3"><v>4</v></c><c r="B3"><v>8</v></c></row>"#,
        ),
        "",
    );
    let out_dt = edit(&data_table, &one("Sales/A1:A1", CellValue::Number(10.0)));
    let dt_xml = part(out_dt.bytes(), SALES);
    assert!(
        dt_xml.contains(r#"<c r="B1"><f>A1*2</f><v>20</v></c>"#),
        "{dt_xml}"
    );
    assert!(!dt_xml.contains("<v>6</v>"), "B2 still stale: {dt_xml}");
    assert!(
        !dt_xml.contains("<v>8</v>"),
        "B3 follower still stale: {dt_xml}"
    );
    assert!(
        !dt_xml.contains("<v>9</v>"),
        "C2 dependent still stale: {dt_xml}"
    );
    assert!(
        out_dt
            .warnings()
            .iter()
            .any(|w| w.code == crate::XLSX_FORMULA_UNCACHED_CODE && w.message.contains("B2")),
        "expected B2 warning: {:?}",
        out_dt.warnings()
    );
    assert!(
        out_dt
            .warnings()
            .iter()
            .any(|w| w.code == crate::XLSX_FORMULA_UNCACHED_CODE && w.message.contains("C2")),
        "expected C2 warning: {:?}",
        out_dt.warnings()
    );
}

#[test]
fn edit_keeps_sparse_data_table_and_array_dependents_uncached_on_save_and_reopen() {
    let sparse_dt = custom_three_sheet_book(
        concat!(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c><c r="C1"><v>4</v></c><c r="D1"><v>2</v></c><c r="E1"><v>2</v></c><c r="F1"><f>Z9+D1</f><v>2</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>5</v></c><c r="B2"><f t="dataTable" ref="B2:C4" dt2D="1" r1="D1" r2="E1"/><v>15</v></c><c r="C2"><v>20</v></c><c r="D2"><f>C4+1</f><v>33</v></c><c r="E2"><f>D2+1</f><v>34</v></c></row>"#,
            r#"<row r="3"><c r="A3"><v>6</v></c><c r="D3"><f>SUM(B3:C3)</f><v>39</v></c></row>"#,
            r#"<row r="4"><c r="A4"><v>8</v></c><c r="B4"><v>24</v></c></row>"#,
        ),
        r#"<row r="1"><c r="A1"><f>Sales!C4+1</f><v>33</v></c></row>"#,
    );
    let out = edit(&sparse_dt, &one("Sales/D1:D1", CellValue::Number(10.0)));
    let s1 = part(out.bytes(), SALES);
    let s2 = part(out.bytes(), DATA);
    assert!(
        s1.contains(r#"<c r="F1"><f>Z9+D1</f><v>10</v></c>"#),
        "ordinary absent cell Z9 should stay 0: {s1}"
    );
    assert!(s1.contains(r#"<c r="D2"><f>C4+1</f></c>"#), "{s1}");
    assert!(s1.contains(r#"<c r="E2"><f>D2+1</f></c>"#), "{s1}");
    assert!(s1.contains(r#"<c r="D3"><f>SUM(B3:C3)</f></c>"#), "{s1}");
    assert!(s2.contains(r#"<c r="A1"><f>Sales!C4+1</f></c>"#), "{s2}");
    for expected in ["B2", "D2", "E2", "D3", "A1"] {
        assert!(
            out.warnings().iter().any(
                |w| w.code == crate::XLSX_FORMULA_UNCACHED_CODE && w.message.contains(expected)
            ),
            "missing warning for {expected}: {:?}",
            out.warnings()
        );
    }

    let ctx = weavon_core::Context::pure().with_compat(weavon_core::CompatMode::Native);
    let sheets = crate::sheet_cells(out.bytes(), &ctx).unwrap();
    let sales_cells: Vec<(String, String)> = sheets[0]
        .1
        .iter()
        .map(|(c, t)| (c.to_string(), t.clone()))
        .collect();
    let data_cells: Vec<(String, String)> = sheets[1]
        .1
        .iter()
        .map(|(c, t)| (c.to_string(), t.clone()))
        .collect();
    assert!(
        sales_cells.contains(&("D2".into(), "[uncached: =C4+1]".into())),
        "{sales_cells:?}"
    );
    assert!(
        sales_cells.contains(&("E2".into(), "[uncached: =D2+1]".into())),
        "{sales_cells:?}"
    );
    assert!(
        sales_cells.contains(&("D3".into(), "[uncached: =SUM(B3:C3)]".into())),
        "{sales_cells:?}"
    );
    assert!(
        data_cells.contains(&("A1".into(), "[uncached: =Sales!C4+1]".into())),
        "{data_cells:?}"
    );

    let sparse_arr = custom_three_sheet_book(
        concat!(
            r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f t="array" ref="B1:B2">A1:A2*2</f><v>4</v></c><c r="C1"><f>B2+1</f><v>9</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>4</v></c></row>"#,
        ),
        "",
    );
    let out_arr = edit(&sparse_arr, &one("Sales/A2:A2", CellValue::Number(10.0)));
    let arr_xml = part(out_arr.bytes(), SALES);
    assert!(
        arr_xml.contains(r#"<c r="C1"><f>B2+1</f></c>"#),
        "{arr_xml}"
    );
    assert!(
        out_arr
            .warnings()
            .iter()
            .any(|w| w.code == crate::XLSX_FORMULA_UNCACHED_CODE && w.message.contains("C1")),
        "{:?}",
        out_arr.warnings()
    );
    let arr_sheets = crate::sheet_cells(out_arr.bytes(), &ctx).unwrap();
    let arr_cells: Vec<(String, String)> = arr_sheets[0]
        .1
        .iter()
        .map(|(c, t)| (c.to_string(), t.clone()))
        .collect();
    assert!(
        arr_cells.contains(&("C1".into(), "[uncached: =B2+1]".into())),
        "{arr_cells:?}"
    );
}

#[test]
fn edit_skips_invalid_explicit_cell_refs_without_shifting_omitted_coords() {
    for bad in [
        r#"<c r="XFE1"><v>99</v></c>"#,
        r#"<c r="A0"><v>99</v></c>"#,
        r#"<c r="BAD"><v>99</v></c>"#,
        r#"<c r="XFE1"><v>99</v></c><c r="A0"><v>99</v></c><c r="BAD"><v>99</v></c>"#,
    ] {
        let rows = format!(
            r#"<row r="1"><c r="A1"><v>2</v></c>{bad}<c><v>5</v></c><c r="C1"><f>A1+B1</f><v>7</v></c></row>"#
        );
        let book = custom_three_sheet_book(&rows, "");
        let out = edit(&book, &one("Sales/A1:A1", CellValue::Number(10.0)));
        let xml = part(out.bytes(), SALES);
        assert!(
            xml.contains(r#"<c r="C1"><f>A1+B1</f><v>15</v></c>"#),
            "{bad}: {xml}"
        );
    }
}

#[test]
fn edit_and_reopen_keep_absolute_mixed_and_reversed_range_formulas_uncached() {
    let ctx = weavon_core::Context::pure().with_compat(weavon_core::CompatMode::Native);
    for (kind, extra_attrs, body) in [("array", "", "A2:A3*2"), ("dataTable", r#" r1="$D$1""#, "")]
    {
        for range_ref in ["$B$2:$B$3", "B2:B$3", "$B$3:$B$2"] {
            let rows = format!(
                concat!(
                    r#"<row r="1"><c r="B1"><f>D1*2</f><v>4</v></c><c r="D1"><v>2</v></c></row>"#,
                    r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="{kind}" ref="{range_ref}"{extra_attrs}>{body}</f><v>6</v></c><c r="C2"><f>B3+1</f><v>9</v></c></row>"#,
                    r#"<row r="3"><c r="A3"><v>4</v></c><c r="B3"><v>8</v></c></row>"#,
                ),
                kind = kind,
                range_ref = range_ref,
                extra_attrs = extra_attrs,
                body = body,
            );
            let other = r#"<row r="1"><c r="A1"><f>Sales!B3+1</f><v>9</v></c></row>"#;
            let book = custom_three_sheet_book(&rows, other);
            let target = if kind == "dataTable" {
                "Sales/D1:D1"
            } else {
                "Sales/A3:A3"
            };
            let out = edit(&book, &one(target, CellValue::Number(10.0)));
            let sales_xml = part(out.bytes(), SALES);
            assert!(
                sales_xml.contains(r#"<c r="C2"><f>B3+1</f></c>"#),
                "{kind} {range_ref}: {sales_xml}"
            );
            let sheets = crate::sheet_cells(out.bytes(), &ctx).unwrap();
            let sales_cells: Vec<(String, String)> = sheets[0]
                .1
                .iter()
                .map(|(c, t)| (c.to_string(), t.clone()))
                .collect();
            let other_cells: Vec<(String, String)> = sheets[1]
                .1
                .iter()
                .map(|(c, t)| (c.to_string(), t.clone()))
                .collect();
            assert!(
                sales_cells.contains(&("C2".into(), "[uncached: =B3+1]".into())),
                "{kind} {range_ref}: {sales_cells:?}"
            );
            assert!(
                other_cells.contains(&("A1".into(), "[uncached: =Sales!B3+1]".into())),
                "{kind} {range_ref}: {other_cells:?}"
            );
        }
    }

    let dollar_cell_rows = r#"<row r="1"><c r="A1"><v>2</v></c><c r="$B$1"><v>99</v></c><c><v>5</v></c><c r="C1"><f>A1+B1</f><v>7</v></c></row>"#;
    let book = custom_three_sheet_book(dollar_cell_rows, "");
    let out = edit(&book, &one("Sales/A1:A1", CellValue::Number(10.0)));
    let xml = part(out.bytes(), SALES);
    assert!(
        xml.contains(r#"<c r="C1"><f>A1+B1</f><v>15</v></c>"#),
        "{xml}"
    );
}
