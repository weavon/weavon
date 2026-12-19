use weavon_core::Limits;

use super::xlsx::{
    REPORT, SALES, code, edit, fill_values, insert, one, options, string, text, values,
};
use super::{SML, TRANSITIONAL, changed_entries, inline, part, patched, workbook};
use crate::edit::{CellTarget, CellValue, EditOptions, FillMode, XlsxEdit, fill_xlsx};

const BOOK: &str = "xl/workbook.xml";
const BOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const CHAIN: &str = "xl/calcChain.xml";
const TYPES: &str = "[Content_Types].xml";

fn changed(input: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let text = part(input, name);
    assert_eq!(text.matches(from).count(), 1, "{from}");
    patched(input, &[(name, Some(&text.replace(from, to)))])
}

fn with_names(input: &[u8], names: &str) -> Vec<u8> {
    let book = part(input, BOOK);
    let start = book.find("<definedNames>").unwrap();
    let end = book.find("</definedNames>").unwrap() + "</definedNames>".len();
    let book = format!(
        "{}<definedNames>{names}</definedNames>{}",
        &book[..start],
        &book[end..]
    );
    patched(input, &[(BOOK, Some(&book))])
}

#[test]
fn a_row_edit_that_moves_nothing_keeps_every_entry() {
    let input = workbook(TRANSITIONAL, false);
    let outcome = edit(&input, &insert("Report", 10, 2));
    assert!(changed_entries(&input, outcome.bytes()).is_empty());
    assert!(outcome.touched_parts().is_empty());
}

#[test]
fn a_value_edit_asks_for_a_full_calculation_when_formulas_can_read_it() {
    let input = workbook(TRANSITIONAL, true);
    let outcome = edit(&input, &one("Sales/B2:B2", CellValue::Number(7.0)));
    let output = outcome.bytes();
    assert!(part(output, BOOK).contains(r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#));
    assert_eq!(part(output, CHAIN), part(&input, CHAIN));
    assert_eq!(
        changed_entries(&input, output),
        [BOOK, SALES, "xl/worksheets/sheet2.xml"]
    );

    let filled = fill_values(&[("name", text("Ada")), ("amount", CellValue::Number(4.0))]);
    let outcome = fill_xlsx(&input, &filled, FillMode::Strict, &options()).unwrap();
    assert!(part(outcome.bytes(), BOOK).contains(r#"fullCalcOnLoad="1""#));
    assert_eq!(part(outcome.bytes(), CHAIN), part(&input, CHAIN));

    let no_chain = patched(
        &changed(
            &changed(
                &input,
                BOOK_RELS,
                r#"<Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/>"#,
                "",
            ),
            "[Content_Types].xml",
            r#"<Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/>"#,
            "",
        ),
        &[(CHAIN, None)],
    );
    let outcome = edit(&no_chain, &one("Sales/B2:B2", CellValue::Number(7.0)));
    assert!(part(outcome.bytes(), BOOK).contains(r#"fullCalcOnLoad="1""#));

    let plain = workbook(TRANSITIONAL, false);
    let outcome = edit(&plain, &one("Sales/B2:B2", CellValue::Number(7.0)));
    assert_eq!(changed_entries(&plain, outcome.bytes()), [SALES]);
}

#[test]
fn a_row_edit_is_refused_when_a_name_spans_the_sheet() {
    let input = changed(
        &workbook(TRANSITIONAL, false),
        BOOK,
        r#"<sheet name="Sales" sheetId="1" r:id="rId1"/><sheet name="Data Sheet" sheetId="2" r:id="rId2"/><sheet name="Report" sheetId="3" r:id="rId3"/>"#,
        r#"<sheet name="Q1 Data" sheetId="1" r:id="rId1"/><sheet name="Q2 Data" sheetId="3" r:id="rId3"/><sheet name="Q3 Data" sheetId="2" r:id="rId2"/>"#,
    );
    let span = with_names(
        &input,
        r#"<definedName name="Span">'Q1 Data:Q3 Data'!$A$1:$B$10</definedName>"#,
    );
    assert_eq!(code(&span, &insert("Q2 Data", 2, 1)), "E_UNSUPPORTED_EDIT");
    let outside = with_names(
        &input,
        r#"<definedName name="Span">'Q1 Data:Q1 Data'!$A$1:$B$10</definedName>"#,
    );
    let outcome = edit(&outside, &insert("Q2 Data", 2, 1));
    assert_eq!(values(outcome.bytes(), "Q2 Data")[0][0], string("Title"));
}

#[test]
fn a_row_edit_is_refused_when_a_chart_can_name_cells() {
    let input = workbook(TRANSITIONAL, false);
    for chart in ["xl/Charts/chart1.xml", "charts/chart1.xml"] {
        let found = patched(&input, &[(chart, Some("<c:chartSpace/>"))]);
        assert_eq!(
            code(&found, &insert("Report", 2, 1)),
            "E_UNSUPPORTED_EDIT",
            "{chart}"
        );
    }
    let chart = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
    let types = part(&input, TYPES);
    for (name, declaration) in [
        (
            "xl/custom/c1.xml",
            format!(r#"<Override PartName="/xl/custom/c1.xml" ContentType="{chart}"/>"#),
        ),
        (
            "xl/custom/c1.xml",
            r#"<Override PartName="/xl/custom/c1.xml" ContentType="application/vnd.ms-office.chartex+xml"/>"#.to_owned(),
        ),
        (
            "xl/custom/c1.xml",
            format!(r#"<Override PartName="/xl/custom/c1.xml" ContentType="{SML}.chartsheet+xml"/>"#),
        ),
        (
            "xl/custom/c1.chart",
            format!(r#"<Default Extension="chart" ContentType="{chart}"/>"#),
        ),
    ] {
        let declared = types.replace("</Types>", &format!("{declaration}</Types>"));
        let typed = patched(
            &input,
            &[(name, Some("<c:chartSpace/>")), (TYPES, Some(&declared))],
        );
        assert_eq!(
            code(&typed, &insert("Report", 2, 1)),
            "E_UNSUPPORTED_EDIT",
            "{declaration}"
        );
    }
    for (owner, kind) in [
        ("xl/drawings/_rels/drawing1.xml.rels", "chart"),
        ("xl/drawings/_rels/drawing1.xml.RELS", "chart"),
        ("xl/drawings/_RELS/drawing1.xml.rels", "chart"),
        (BOOK_RELS, "chartsheet"),
    ] {
        let rel = format!(
            r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="../graphs/graph1.xml"/>"#
        );
        let rels = if owner == BOOK_RELS {
            part(&input, BOOK_RELS).replace("</Relationships>", &format!("{rel}</Relationships>"))
        } else {
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel}</Relationships>"#
            )
        };
        let linked = patched(&input, &[(owner, Some(&rels))]);
        assert_eq!(
            code(&linked, &insert("Report", 2, 1)),
            "E_UNSUPPORTED_EDIT",
            "{owner}"
        );
    }
}

#[test]
fn a_row_insert_keeps_ranges_on_the_sheet() {
    let input = workbook(TRANSITIONAL, false);
    let tall = changed(
        &input,
        REPORT,
        r#"<mergeCell ref="A6:C6"/>"#,
        r#"<mergeCell ref="A6:C6"/><mergeCell ref="D1:D1048576"/>"#,
    );
    let tall = changed(
        &tall,
        REPORT,
        r#"<mergeCells count="2">"#,
        r#"<mergeCells count="3">"#,
    );
    assert_eq!(code(&tall, &insert("Report", 2, 1)), "E_INVALID_VALUE");

    let full = changed(
        &input,
        REPORT,
        r#"<dimension ref="A1:C6"/>"#,
        r#"<dimension ref="A1:C1048576"/>"#,
    );
    let outcome = edit(&full, &insert("Report", 2, 1));
    assert!(part(outcome.bytes(), REPORT).contains(r#"<dimension ref="A1:C1048576"/>"#));
}

#[test]
fn a_new_cell_goes_before_the_extensions_of_its_row() {
    let input = changed(
        &workbook(TRANSITIONAL, false),
        REPORT,
        "<t>Title</t></is></c></row>",
        r#"<t>Title</t></is></c><extLst><ext uri="{X}"/></extLst></row>"#,
    );
    let outcome = edit(&input, &one("Report/B1:B1", text("New")));
    assert!(part(outcome.bytes(), REPORT).contains(
        r#"<t>Title</t></is></c><c r="B1" t="inlineStr"><is><t>New</t></is></c><extLst>"#
    ));
    assert_eq!(values(outcome.bytes(), "Report")[0][1], string("New"));
}

#[test]
fn a_name_for_cells_on_many_sheets_is_refused() {
    let input = with_names(
        &workbook(TRANSITIONAL, false),
        r#"<definedName name="Cube">Sales:Report!$A$1:$B$2</definedName>"#,
    );
    let cube = XlsxEdit::SetCells {
        target: CellTarget::Name("Cube".to_owned()),
        values: vec![vec![CellValue::Empty; 2]; 2],
    };
    assert_eq!(code(&input, &cube), "E_UNSUPPORTED_EDIT");
}

#[test]
fn a_fill_that_grows_past_the_limits_is_refused_before_it_is_built() {
    let input = workbook(TRANSITIONAL, false);
    let many = changed(
        &input,
        SALES,
        "Note: {{ name }} owes {{amount}}",
        &"{{name}}".repeat(2 << 10),
    );
    let huge = fill_values(&[("name", text(&"x".repeat(1 << 20)))]);
    let error = fill_xlsx(&many, &huge, FillMode::BestEffort, &options()).unwrap_err();
    assert_eq!(error.code(), "E_INVALID_VALUE");

    let small = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        options().with_limits(limits)
    };
    let wide = fill_values(&[
        ("name", text(&"x".repeat(15_000))),
        ("amount", text(&"y".repeat(15_000))),
    ]);
    let budget = small(|limits| limits.max_resource_size = 40_000);
    let error = fill_xlsx(&input, &wide, FillMode::Strict, &budget).unwrap_err();
    assert_eq!(error.code(), "E_LIMIT");

    let filled = fill_values(&[("name", text("Ada")), ("amount", CellValue::Number(4.0))]);
    let cells = small(|limits| limits.max_table_cells = 2);
    let error = fill_xlsx(&input, &filled, FillMode::Strict, &cells).unwrap_err();
    assert_eq!(error.code(), "E_LIMIT");
    assert!(
        error.message().contains("more than 2 cells"),
        "{}",
        error.message()
    );
}

#[test]
fn a_whole_cell_fill_value_is_checked_before_it_is_copied() {
    let cells: String = ["A", "B", "C", "D", "E", "F", "G", "H"]
        .iter()
        .map(|col| inline(&format!("{col}5"), "{{value}}"))
        .collect();
    let input = changed(
        &workbook(TRANSITIONAL, false),
        SALES,
        &inline("A5", "Note: {{ name }} owes {{amount}}"),
        &cells,
    );
    let small = options().with_limits(Limits {
        max_output_size: 40_000,
        ..Limits::default()
    });
    let fill = |value: CellValue, options: &EditOptions| {
        fill_xlsx(
            &input,
            &fill_values(&[("value", value)]),
            FillMode::BestEffort,
            options,
        )
        .unwrap_err()
        .code()
    };
    let sum: String = (1..1_500).map(|number| format!("{number}+")).collect();
    let formula = CellValue::Formula(format!("={sum}0"));
    assert_eq!(fill(formula, &small), "E_LIMIT");
    let long_formula = CellValue::Formula(format!("={}", "1".repeat(9_000)));
    assert_eq!(fill(long_formula, &options()), "E_INVALID_VALUE");
    assert_eq!(fill(text(&"x".repeat(33_000)), &small), "E_INVALID_VALUE");
}
