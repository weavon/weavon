use weavon_table_split::{SpanBox, TableGrid};

use crate::support::{horizontal, rows, tables, text, vertical};

fn body<'a>(y: f32) -> Vec<SpanBox<'a>> {
    let mut spans = Vec::new();
    for (label, values, y) in [
        ("North", ["102.0", "98.4", "1.2", "-.4"], y),
        ("South", ["99.1", "101.7", ".6", "2.5"], y + 14.0),
    ] {
        spans.push(text(label, 40.0, y));
        for (value, right) in values.into_iter().zip([180.0, 230.0, 280.0, 330.0]) {
            spans.push(text(value, right - 5.0 * value.len() as f32, y));
        }
    }
    spans
}

fn leaf_headings<'a>(y: f32) -> [SpanBox<'a>; 5] {
    [
        text("Region", 40.0, y),
        text("2024", 160.0, y),
        text("2025", 210.0, y),
        text("2024", 260.0, y),
        text("2025", 310.0, y),
    ]
}

fn spans_of(grid: &TableGrid, row: usize) -> Vec<(&str, usize, usize)> {
    let cells = grid.rows[row].cells.iter();
    cells
        .map(|cell| (cell.text.as_str(), cell.column, cell.col_span))
        .collect()
}

const BODY: [&str; 2] = [
    "North | 102.0 | 98.4 | 1.2 | -.4",
    "South | 99.1 | 101.7 | .6 | 2.5",
];

#[test]
fn a_line_below_a_group_heading_shows_its_columns() {
    let mut spans = body(130.0);
    spans.extend(leaf_headings(114.0));
    spans.extend([text("Index", 155.0, 100.0), text("Change", 255.0, 100.0)]);
    let rules = [
        horizontal(112.0, 155.0, 230.0),
        horizontal(112.0, 255.0, 330.0),
    ];

    let table = &tables(&spans, &rules)[0];

    assert_eq!(table.header_rows, 2);
    assert_eq!(spans_of(table, 0), [("Index", 1, 2), ("Change", 3, 2)]);
    assert_eq!(rows(table)[1], "Region | 2024 | 2025 | 2024 | 2025");
    assert_eq!(rows(table)[2..], BODY);
}

#[test]
fn a_group_heading_with_no_line_spans_the_columns_that_it_is_centred_on() {
    let mut spans = body(130.0);
    spans.extend(leaf_headings(114.0));
    spans.extend([text("Index", 182.5, 100.0), text("Change", 280.0, 100.0)]);

    let table = &tables(&spans, &[])[0];

    assert_eq!(spans_of(table, 0), [("Index", 1, 2), ("Change", 3, 2)]);
    assert_eq!(rows(table)[1], "Region | 2024 | 2025 | 2024 | 2025");
    assert_eq!(rows(table)[2..], BODY);
}

#[test]
fn a_heading_on_two_lines_is_one_cell() {
    let mut spans = body(130.0);
    spans.extend([
        text("Region", 40.0, 114.0),
        text("June", 160.0, 100.0),
        text("2024", 160.0, 114.0),
        text("June", 210.0, 100.0),
        text("2025", 210.0, 114.0),
        text("Net", 265.0, 114.0),
        text("Gross", 305.0, 114.0),
    ]);

    let table = &tables(&spans, &[])[0];

    assert_eq!(table.header_rows, 1);
    assert_eq!(
        rows(table)[0],
        "Region | June 2024 | June 2025 | Net | Gross"
    );
}

#[test]
fn a_subheading_between_the_rows_does_not_move_the_columns() {
    let mut spans = body(114.0);
    spans.extend(leaf_headings(100.0));
    spans.push(text("Revised estimates for the four regions", 40.0, 142.0));
    spans.extend(body(156.0));

    let table = &tables(&spans, &[])[0];

    assert_eq!(rows(table)[1..3], BODY);
    assert_eq!(
        rows(table)[3],
        "Revised estimates for the four regions |  |  |  | "
    );
    assert_eq!(rows(table)[4..], BODY);
}

#[test]
fn a_heading_cell_with_no_wall_below_it_spans_its_columns() {
    let mut spans = body(130.0);
    spans.extend(leaf_headings(114.0));
    spans.extend([text("Index", 155.0, 100.0), text("Change", 255.0, 100.0)]);
    let (top, middle, bottom) = (98.0, 112.0, 158.0);
    let rules = [
        horizontal(top, 35.0, 340.0),
        horizontal(middle, 145.0, 340.0),
        horizontal(127.0, 35.0, 340.0),
        horizontal(bottom, 35.0, 340.0),
        vertical(35.0, top, bottom),
        vertical(145.0, top, bottom),
        vertical(190.0, middle, bottom),
        vertical(240.0, top, bottom),
        vertical(290.0, middle, bottom),
        vertical(340.0, top, bottom),
    ];

    let table = &tables(&spans, &rules)[0];

    assert_eq!(spans_of(table, 0), [("Index", 1, 2), ("Change", 3, 2)]);
    assert_eq!(
        rows(table)[1..],
        ["Region | 2024 | 2025 | 2024 | 2025", BODY[0], BODY[1]]
    );
}

#[test]
fn a_title_above_the_headings_is_not_in_the_table() {
    let mut spans = body(130.0);
    spans.extend(leaf_headings(114.0));
    spans.push(text("Table 3. Output by region, 2024 and 2025", 40.0, 98.0));

    let table = &tables(&spans, &[])[0];

    assert_eq!(rows(table)[0], "Region | 2024 | 2025 | 2024 | 2025");
}

#[test]
fn a_label_of_many_words_on_two_lines_is_one_row() {
    let label = "Research in the physical, engineering, and life sciences except";
    let shift = 260.0;
    let mut spans: Vec<SpanBox<'_>> = Vec::new();
    for span in leaf_headings(100.0).into_iter().chain(body(140.0)) {
        let shift = if span.x0 > 100.0 { shift } else { 0.0 };
        spans.push(SpanBox {
            x0: span.x0 + shift,
            x1: span.x1 + shift,
            ..span
        });
    }
    spans.extend([
        text(label, 40.0, 114.0),
        text("nanotechnology and biotechnology", 40.0, 126.0),
        text("37.8", 420.0, 126.0),
        text("28.4", 470.0, 126.0),
        text("9.4", 525.0, 126.0),
        text("8.6", 575.0, 126.0),
    ]);

    let table = &tables(&spans, &[])[0];

    assert_eq!(rows(table)[0], "Region | 2024 | 2025 | 2024 | 2025");
    assert_eq!(
        rows(table)[1],
        format!("{label} nanotechnology and biotechnology | 37.8 | 28.4 | 9.4 | 8.6")
    );
}
