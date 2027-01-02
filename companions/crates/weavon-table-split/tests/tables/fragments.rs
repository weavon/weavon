use weavon_table_split::{
    Axis, FlowItem, GridLine, Interval, MergeOptions, SpanBox, TableGrid, merge_fragments,
};

use crate::support::{H8_PERCENT_CHANGE, between, horizontal, page, row, rows, tables, text};

const H8_LEFT: f32 = 53.9;
const H8_RIGHT: f32 = 736.4;

fn h8_rows<'a>(spans: &[SpanBox<'a>]) -> Vec<Vec<SpanBox<'a>>> {
    let mut rows: Vec<Vec<SpanBox<'a>>> = Vec::new();
    let mut body = between(spans, 157.2, 478.9);
    body.sort_by(|a, b| a.y1.total_cmp(&b.y1));
    for span in body {
        match rows.last_mut() {
            Some(row) if (row[0].y1 - span.y1).abs() < 2.0 => row.push(span),
            _ => rows.push(vec![span]),
        }
    }
    rows.retain(|row| row.len() >= 17);
    rows
}

fn single_row_fragments(count: usize) -> Vec<TableGrid> {
    let (spans, _) = page(H8_PERCENT_CHANGE);
    let mut fragments = Vec::new();
    for spans in h8_rows(&spans).iter().take(count) {
        let top = spans.iter().map(|span| span.y0).fold(f32::MAX, f32::min);
        let bottom = spans.iter().map(|span| span.y1).fold(f32::MIN, f32::max);
        let rules = [top, bottom].map(|at| horizontal(at, H8_LEFT, H8_RIGHT));
        fragments.extend(tables(spans, &rules));
    }
    fragments
}

fn merged_tables(items: Vec<FlowItem>, options: &MergeOptions) -> Vec<TableGrid> {
    let items = merge_fragments(items, options).into_iter();
    items
        .filter_map(|item| match item {
            FlowItem::Table(grid) => Some(grid),
            _ => None,
        })
        .collect()
}

fn small_table(y: f32, heading: Option<&'static str>, left: f32) -> TableGrid {
    let mut spans = vec![
        text("Loans", left, y + 14.0),
        text("8.3", left + 120.0, y + 14.0),
        text("6.7", left + 180.0, y + 14.0),
        text("Deposits", left, y + 28.0),
        text("2.1", left + 120.0, y + 28.0),
        text("4.5", left + 180.0, y + 28.0),
    ];
    if let Some(heading) = heading {
        spans.extend([
            text("Item", left, y),
            text(heading, left + 115.0, y),
            text("2025", left + 175.0, y),
        ]);
    }
    tables(&spans, &[]).remove(0)
}

#[test]
fn twenty_single_row_fragments_of_the_h8_page_become_one_table() {
    let fragments = single_row_fragments(20);
    assert_eq!(fragments.len(), 20);
    assert!(fragments.iter().all(|grid| grid.rows.len() == 1));
    let items = fragments.into_iter().map(FlowItem::Table).collect();

    let tables = merged_tables(items, &MergeOptions::default());

    let [table] = tables.as_slice() else {
        panic!("{} tables", tables.len());
    };
    assert_eq!((table.rows.len(), table.columns.len()), (20, 16));
    assert_eq!(
        row(table, 0),
        "1 Bank credit | 8.3 | 6.7 | -0.2 | 4.0 | 5.3 | 6.9 | 5.9 | 4.9 | 7.1 | 6.6 | 5.8 | 5.7 | 4.6 | 6.3 | 9.8"
    );
    let sources: Vec<usize> = table.rows.iter().map(|row| row.source).collect();
    assert_eq!(sources, (0..20).collect::<Vec<_>>());
}

#[test]
fn the_h8_page_with_a_line_between_all_rows_is_one_table() {
    let (spans, mut rules) = page(H8_PERCENT_CHANGE);
    let plain = tables(&spans, &rules);
    for row in &plain[0].rows[plain[0].header_rows..] {
        rules.push(horizontal(row.y.hi + 0.5, H8_LEFT, H8_RIGHT));
    }

    let ruled = tables(&spans, &rules);

    assert_eq!((plain.len(), ruled.len()), (1, 1));
    assert_eq!(ruled[0].columns.len(), 17);
    let data = |grid: &TableGrid| -> Vec<String> {
        rows(grid)
            .into_iter()
            .filter(|row| row.starts_with(|c: char| c.is_ascii_digit()))
            .collect()
    };
    assert_eq!(data(&ruled[0]), data(&plain[0]));
    assert_eq!(data(&plain[0]).len(), 27);
}

#[test]
fn a_wrapped_label_of_the_h8_page_is_one_cell() {
    let (spans, rules) = page(H8_PERCENT_CHANGE);

    let table = &tables(&spans, &rules)[0];

    let labels: Vec<String> = rows(table)
        .iter()
        .filter_map(|row| row.split(" | ").nth(1).map(str::to_owned))
        .collect();
    let wrapped = "LESS: Allowance for credit losses on loans and leases";
    assert!(labels.iter().any(|label| label == wrapped), "{labels:?}");
}

#[test]
fn a_paragraph_between_two_fragments_keeps_them_apart() {
    let below = |x| {
        vec![
            FlowItem::Table(small_table(100.0, None, 40.0)),
            FlowItem::Text(x),
            FlowItem::Table(small_table(130.0, None, 40.0)),
        ]
    };
    let options = MergeOptions::default();

    let across = merged_tables(below(Interval::new(40.0, 250.0)), &options);
    let beside = merged_tables(below(Interval::new(400.0, 550.0)), &options);

    assert_eq!((across.len(), beside.len()), (2, 1));
    assert_eq!(beside[0].rows.len(), 4);
}

#[test]
fn a_page_with_a_sentence_between_two_tables_has_two_tables() {
    let table = |y: f32| {
        [
            text("Loans", 40.0, y),
            text("8.3", 160.0, y),
            text("6.7", 220.0, y),
            text("Deposits", 40.0, y + 14.0),
            text("2.1", 160.0, y + 14.0),
            text("4.5", 220.0, y + 14.0),
        ]
    };
    let sentence = "The next rows show the same items for the small banks of the country.";
    let mut spans = table(100.0).to_vec();
    spans.push(text(sentence, 40.0, 130.0));
    spans.extend(table(146.0));

    let tables = tables(&spans, &[]);

    assert_eq!(
        tables
            .iter()
            .map(|grid| grid.rows.len())
            .collect::<Vec<_>>(),
        [2, 2]
    );
}

#[test]
fn a_large_gap_keeps_two_fragments_apart() {
    let items = |y| {
        vec![
            FlowItem::Table(small_table(100.0, None, 40.0)),
            FlowItem::Table(small_table(y, None, 40.0)),
        ]
    };
    let options = MergeOptions::default();

    assert_eq!(merged_tables(items(130.0), &options).len(), 1);
    assert_eq!(merged_tables(items(200.0), &options).len(), 2);
}

#[test]
fn fragments_with_columns_at_other_places_stay_apart() {
    let items = vec![
        FlowItem::Table(small_table(100.0, None, 40.0)),
        FlowItem::Table(small_table(130.0, None, 75.0)),
    ];

    assert_eq!(merged_tables(items, &MergeOptions::default()).len(), 2);
}

#[test]
fn a_table_goes_across_a_page_only_with_the_option() {
    let items = || {
        vec![
            FlowItem::Table(small_table(700.0, Some("2024"), 40.0)),
            FlowItem::PageBreak,
            FlowItem::RunningHeader,
            FlowItem::Table(small_table(60.0, Some("2024"), 40.0)),
        ]
    };
    let across = MergeOptions {
        across_running_headers: true,
        ..MergeOptions::default()
    };

    let apart = merged_tables(items(), &MergeOptions::default());
    let joined = merged_tables(items(), &across);

    assert_eq!((apart.len(), joined.len()), (2, 1));
    assert_eq!(
        rows(&joined[0]),
        [
            "Item | 2024 | 2025",
            "Loans | 8.3 | 6.7",
            "Deposits | 2.1 | 4.5",
            "Loans | 8.3 | 6.7",
            "Deposits | 2.1 | 4.5",
        ]
    );
}

#[test]
fn a_fragment_with_other_headings_is_a_new_table() {
    let items = vec![
        FlowItem::Table(small_table(100.0, Some("2024"), 40.0)),
        FlowItem::Table(small_table(145.0, Some("2019"), 40.0)),
    ];

    assert_eq!(merged_tables(items, &MergeOptions::default()).len(), 2);
}

#[test]
fn a_grid_with_a_cell_outside_its_columns_is_not_merged() {
    let mut broken = small_table(130.0, None, 40.0);
    broken.rows[0].cells[0].column = 9;
    let mut empty_span = small_table(130.0, None, 40.0);
    empty_span.rows[0].cells[0].col_span = 0;

    for grid in [broken, empty_span] {
        let above = FlowItem::Table(small_table(100.0, None, 40.0));
        let items = vec![above, FlowItem::Table(grid)];
        assert_eq!(merged_tables(items, &MergeOptions::default()).len(), 2);
    }
}

fn two_columns(y: f32) -> TableGrid {
    let spans = [
        text("1", 10.0, y),
        text("2", 50.0, y),
        text("3", 10.0, y + 14.0),
        text("4", 50.0, y + 14.0),
    ];
    tables(&spans, &[]).remove(0)
}

#[test]
fn reversed_or_overlapping_cells_keep_fragments_apart() {
    let mut reversed = two_columns(40.0);
    reversed.rows[0].cells.reverse();
    let mut overlap = two_columns(40.0);
    overlap.rows[0].cells[0].col_span = 2;
    for below in [reversed, overlap] {
        let items = vec![FlowItem::Table(two_columns(10.0)), FlowItem::Table(below)];
        let grids = merged_tables(items, &MergeOptions::default());
        assert_eq!(grids.len(), 2);
        assert_eq!(grids[1].texts(), [["1", "2"], ["3", "4"]]);
    }
}

#[test]
fn the_gap_after_a_page_break_starts_at_the_last_fragment() {
    let options = MergeOptions {
        across_running_headers: true,
        ..MergeOptions::default()
    };
    let sources = |y| {
        let items = vec![
            FlowItem::Table(two_columns(700.0)),
            FlowItem::PageBreak,
            FlowItem::Table(two_columns(10.0)),
            FlowItem::Table(two_columns(y)),
        ];
        let grids = merged_tables(items, &options);
        grids
            .iter()
            .map(|grid| grid.rows.iter().map(|row| row.source).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(500.0), [vec![0, 0, 2, 2], vec![3, 3]]);
    assert_eq!(sources(40.0), [vec![0, 0, 2, 2, 3, 3]]);
}

#[test]
fn a_repeated_header_alone_still_sets_the_gap_on_the_new_page() {
    let mut first = two_columns(700.0);
    first.header_rows = 1;
    let mut header = two_columns(10.0);
    header.header_rows = 1;
    header.rows.truncate(1);
    header.y = header.rows[0].y;
    let items = vec![
        FlowItem::Table(first),
        FlowItem::PageBreak,
        FlowItem::Table(header),
        FlowItem::Table(two_columns(500.0)),
    ];
    let options = MergeOptions {
        across_running_headers: true,
        ..MergeOptions::default()
    };
    let grids = merged_tables(items, &options);
    assert_eq!(grids.len(), 2);
    assert_eq!(grids[1].rows[0].source, 3);
}

#[test]
fn a_repeated_heading_must_cover_the_same_columns() {
    let header = |y, column, span| {
        let mut grid = two_columns(y);
        grid.header_rows = 1;
        grid.rows[0].cells.truncate(1);
        grid.rows[0].cells[0].column = column;
        grid.rows[0].cells[0].col_span = span;
        FlowItem::Table(grid)
    };
    for (column, span) in [(1, 1), (0, 2)] {
        let items = vec![header(10.0, 0, 1), header(40.0, column, span)];
        let grids = merged_tables(items, &MergeOptions::default());
        assert_eq!(grids.len(), 2);
        let cell = &grids[1].rows[0].cells[0];
        assert_eq!((cell.column, cell.col_span), (column, span));
    }
}

#[test]
fn items_that_are_not_tables_keep_their_order() {
    let items = vec![
        FlowItem::RunningHeader,
        FlowItem::Text(Interval::new(40.0, 90.0)),
        FlowItem::PageBreak,
    ];

    assert_eq!(
        merge_fragments(items.clone(), &MergeOptions::default()),
        items
    );
    let line = GridLine {
        axis: Axis::Horizontal,
        at: 100.0,
        from: 40.0,
        to: 300.0,
    };
    assert_eq!(tables(&[], &[line]), []);
}
