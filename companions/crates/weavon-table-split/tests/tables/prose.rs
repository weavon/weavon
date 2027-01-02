use weavon_table_split::{SpanBox, split_cell};

use crate::support::{G17_NOTE, G17_SUMMARY, horizontal, page, row, tables, text, vertical};

fn paragraph<'a>(lines: &[&'a str], gaps: &[f32]) -> Vec<SpanBox<'a>> {
    let mut spans = Vec::new();
    let mut gaps = gaps.iter().cycle();
    for (line, y) in lines.iter().zip(0_u8..) {
        let mut x = 40.0;
        for word in line.split(' ') {
            let span = text(word, x, 100.0 + 14.0 * f32::from(y));
            x = span.x1 + gaps.next().unwrap();
            spans.push(span);
        }
    }
    spans
}

const WRAPPED: [&str; 5] = [
    "The long-term rate went from 4.25 to 3.75 per-",
    "cent between 1990 and 2024, and the short-",
    "term rate did not change. In 2025 the com-",
    "mittee kept both rates for 6 months, but the",
    "index of 102.4 was more than 1.8 higher.",
];

#[test]
fn the_note_of_the_g17_page_is_one_cell() {
    let (note, _) = page(G17_NOTE);

    assert_eq!(split_cell(&note, 100_000), None);
}

#[test]
fn a_wrapped_note_in_a_ruled_box_is_one_cell_with_all_its_words() {
    let (note, _) = page(G17_NOTE);
    let top = note[0].y0 - 20.0;
    let mut spans = vec![
        text("Term", 5.0, top + 3.0),
        text("Meaning", 45.0, top + 3.0),
        text("Scope", 5.0, note[0].y0),
    ];
    spans.extend(&note);
    let bottom = note.iter().map(|span| span.y1).fold(0.0, f32::max) + 3.0;
    let rules = [
        horizontal(top, 2.0, 600.0),
        horizontal(top + 17.0, 2.0, 600.0),
        horizontal(bottom, 2.0, 600.0),
        vertical(2.0, top, bottom),
        vertical(35.0, top, bottom),
        vertical(600.0, top, bottom),
    ];

    let tables = tables(&spans, &rules);

    let [table] = tables.as_slice() else {
        panic!("{} tables", tables.len());
    };
    assert_eq!((table.rows.len(), table.columns.len()), (2, 2));
    let words: Vec<&str> = note.iter().map(|span| span.text).collect();
    let cell: Vec<&str> = table.rows[1].cells[1].text.split_whitespace().collect();
    assert_eq!(cell.concat(), words.concat());
}

#[test]
fn hyphenated_lines_with_numbers_are_one_cell() {
    assert_eq!(split_cell(&paragraph(&WRAPPED, &[2.5]), 1_000), None);
}

#[test]
fn wide_spaces_of_justified_text_are_not_columns() {
    let gaps = [2.5, 4.0, 11.0, 3.0, 2.5, 12.0, 3.5];

    assert_eq!(split_cell(&paragraph(&WRAPPED, &gaps), 1_000), None);
}

#[test]
fn a_numbered_list_is_one_cell() {
    let mut spans = Vec::new();
    let items = [
        ("1.", "Read the release"),
        ("2.", "Find the table"),
        ("3.", "Compare both rows"),
        ("4.", "Send the result"),
    ];
    for ((mark, item), y) in items.into_iter().zip([100.0, 114.0, 128.0, 142.0]) {
        spans.extend([text(mark, 40.0, y), text(item, 65.0, y)]);
    }

    assert_eq!(split_cell(&spans, 1_000), None);
}

#[test]
fn one_number_or_one_word_is_one_cell() {
    assert_eq!(split_cell(&[text("102.4", 40.0, 100.0)], 1_000), None);
    assert_eq!(split_cell(&[text("Total", 40.0, 100.0)], 1_000), None);
}

#[test]
fn a_prose_cell_beside_numbers_is_in_the_row_of_the_numbers() {
    let (top, middle, bottom) = (95.0, 145.0, 165.0);
    let mut spans = vec![
        text("The survey covers all plants that", 45.0, 100.0),
        text("have more than ten workers and", 45.0, 114.0),
        text("that report each month", 45.0, 128.0),
        text("Other plants", 45.0, 150.0),
    ];
    spans.extend([text("412", 260.0, 100.0), text("97", 265.0, 150.0)]);
    let rules = [
        horizontal(top, 40.0, 300.0),
        horizontal(middle, 40.0, 300.0),
        horizontal(bottom, 40.0, 300.0),
        vertical(40.0, top, bottom),
        vertical(240.0, top, bottom),
        vertical(300.0, top, bottom),
    ];

    let table = &tables(&spans, &rules)[0];

    assert_eq!(
        [row(table, 0), row(table, 1)],
        [
            "The survey covers all plants that have more than ten workers and that report each month | 412",
            "Other plants | 97",
        ]
    );
}

#[test]
fn the_text_outside_the_tables_is_in_the_rest() {
    let (mut spans, rules) = page(G17_SUMMARY);
    let in_tables = spans.len();
    let (note, _) = page(G17_NOTE);
    spans.extend(&note);

    let page =
        weavon_table_split::extract_tables(&spans, &rules, &weavon_table_split::Options::default());

    let cells = page
        .tables
        .iter()
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells);
    let placed: usize = cells.map(|cell| cell.pieces.len()).sum();
    assert_eq!(placed + page.rest.len(), spans.len());
    assert!(note.iter().enumerate().all(|(index, _)| {
        page.rest
            .iter()
            .any(|piece| piece.span == in_tables + index)
    }));
}
