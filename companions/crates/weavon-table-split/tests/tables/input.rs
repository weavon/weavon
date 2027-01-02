use weavon_table_split::{Axis, GridLine, Options, SpanBox, extract_tables, split_cell};

use crate::support::{
    G17_SUMMARY, H8_PERCENT_CHANGE, horizontal, page, rows, tables, text, vertical,
};

fn all_rows(spans: &[SpanBox<'_>], rules: &[GridLine]) -> Vec<Vec<String>> {
    tables(spans, rules).iter().map(rows).collect()
}

#[test]
fn page_space_input_gives_the_same_tables() {
    const HEIGHT: f32 = 792.0;
    let (spans, rules) = page(G17_SUMMARY);
    let from_baseline: Vec<SpanBox<'_>> = spans
        .iter()
        .map(|span| {
            let baseline = HEIGHT - span.y1 + 0.2 * span.font_size;
            SpanBox::from_baseline(
                span.text,
                (span.x0, span.x1),
                baseline,
                span.font_size,
                HEIGHT,
            )
        })
        .collect();
    let from_page_space: Vec<GridLine> = rules
        .iter()
        .map(|rule| match rule.axis {
            Axis::Horizontal => {
                GridLine::from_page_space(rule.axis, HEIGHT - rule.at, rule.from, rule.to, HEIGHT)
            }
            Axis::Vertical => GridLine::from_page_space(
                rule.axis,
                rule.at,
                HEIGHT - rule.to,
                HEIGHT - rule.from,
                HEIGHT,
            ),
        })
        .collect();

    let converted = all_rows(&from_baseline, &from_page_space);

    assert_eq!(converted.len(), 2);
    assert_eq!(converted, all_rows(&spans, &rules));
}

#[test]
fn the_order_of_the_input_does_not_change_the_tables() {
    for fixture in [G17_SUMMARY, H8_PERCENT_CHANGE] {
        let (spans, rules) = page(fixture);
        let (mut mixed, mut mixed_rules) = (Vec::new(), rules.clone());
        for start in 0..7 {
            mixed.extend(spans.iter().skip(start).step_by(7).copied());
        }
        mixed_rules.reverse();

        assert_eq!(all_rows(&mixed, &mixed_rules), all_rows(&spans, &rules));
    }
}

#[test]
fn one_span_for_each_glyph_gives_the_same_tables() {
    let (spans, rules) = page(H8_PERCENT_CHANGE);
    let mut glyphs = Vec::new();
    for span in &spans {
        let count = span.text.chars().count() as f32;
        let width = (span.x1 - span.x0) / count;
        let mut x = span.x0;
        for (start, glyph) in span.text.char_indices() {
            glyphs.push(SpanBox {
                x0: x,
                x1: x + width,
                text: &span.text[start..start + glyph.len_utf8()],
                ..*span
            });
            x += width;
        }
    }

    assert_eq!(all_rows(&glyphs, &rules), all_rows(&spans, &rules));
}

#[test]
fn one_span_can_hold_the_numbers_of_several_columns() {
    let spans = [
        text("North     102.0   98.4", 40.0, 100.0),
        text("South      99.1  101.7", 40.0, 114.0),
    ];

    let grid = split_cell(&spans, 1_000).unwrap();

    assert_eq!(
        rows(&grid),
        ["North | 102.0 | 98.4", "South | 99.1 | 101.7"]
    );
    let piece = grid.rows[0].cells[2].pieces[0];
    assert_eq!(&spans[piece.span].text[piece.start..piece.end], "98.4");
}

#[test]
fn a_table_above_the_cell_limit_stays_text() {
    let (spans, rules) = page(H8_PERCENT_CHANGE);
    let options = Options {
        max_cells: 100,
        ..Options::default()
    };

    let page = extract_tables(&spans, &rules, &options);

    assert!(page.tables.is_empty());
    assert_eq!(page.rest.len(), spans.len());
}

#[test]
fn a_merge_must_fit_the_remaining_page_budget() {
    let mut spans = Vec::new();
    let mut rules = Vec::new();
    for (top, width) in [(0.0, 80.0), (35.0, 120.0)] {
        rules.extend([top, top + 15.0, top + 30.0].map(|y| horizontal(y, 0.0, width)));
        rules.push(vertical(40.0, top, top + 30.0));
        for y in [top + 2.0, top + 17.0] {
            spans.extend([text("1", 10.0, y), text("2", 50.0, y)]);
            if width == 120.0 {
                spans.push(text("3", 90.0, y));
            }
        }
    }
    rules.push(vertical(80.0, 35.0, 65.0));
    let sizes = |spans: &[SpanBox<'_>], max_cells| {
        let options = Options {
            max_cells,
            ..Options::default()
        };
        let page = extract_tables(spans, &rules, &options);
        assert!(page.rest.is_empty());
        page.tables
            .iter()
            .map(|grid| (grid.rows.len(), grid.columns.len()))
            .collect::<Vec<_>>()
    };
    assert_eq!(sizes(&spans, 10), [(2, 2), (2, 3)]);
    assert_eq!(sizes(&spans, 12), [(4, 3)]);
    for y in [120.0, 135.0] {
        spans.extend([text("5", 10.0, y), text("6", 50.0, y)]);
    }
    assert_eq!(sizes(&spans, 14), [(2, 2), (2, 3), (2, 2)]);
    assert_eq!(sizes(&spans, 16), [(4, 3), (2, 2)]);
}

#[test]
fn a_vertical_rule_separates_spans_with_a_one_point_gap() {
    let spans = [
        text("1", 34.5, 2.0),
        text("2", 40.5, 2.0),
        text("3", 34.5, 17.0),
        text("4", 40.5, 17.0),
    ];
    let mut rules = vec![vertical(40.0, 30.0, 0.0)];
    assert_eq!(all_rows(&spans, &rules), [["1 | 2", "3 | 4"]]);
    rules.extend([0.0, 15.0, 30.0].map(|y| horizontal(y, 0.0, 80.0)));
    assert_eq!(all_rows(&spans, &rules), [["1 | 2", "3 | 4"]]);
    assert!(tables(&spans, &[vertical(40.0, 60.0, 90.0)]).is_empty());
}

#[test]
fn coincident_text_has_a_stable_order_and_keeps_each_source_piece() {
    for (first, second, expected) in [("9", "1", "19"), ("1", "9", "19"), ("1", "1", "1")] {
        let spans = [
            text(first, 10.0, 2.0),
            text(second, 10.0, 2.0),
            text("2", 50.0, 2.0),
            text("3", 10.0, 17.0),
            text("4", 50.0, 17.0),
        ];
        let grid = split_cell(&spans, 4).unwrap();
        assert_eq!(grid.texts(), [[expected, "2"], ["3", "4"]]);
        let mut sources: Vec<_> = grid.rows[0].cells[0]
            .pieces
            .iter()
            .map(|piece| piece.span)
            .collect();
        sources.sort_unstable();
        assert_eq!(sources, [0, 1]);
    }
}

#[test]
fn large_finite_coordinates_give_finite_column_borders() {
    let spans = [2.0, 17.0].map(|y| {
        [
            SpanBox {
                x1: 2.1e38,
                ..text("1", 2.0e38, y)
            },
            SpanBox {
                x1: 2.3e38,
                ..text("2", 2.2e38, y)
            },
        ]
    });
    let grid = split_cell(spans.as_flattened(), 4).unwrap();
    assert_eq!(grid.texts(), [["1", "2"], ["1", "2"]]);
    let border = grid.columns[0].frame.hi;
    assert!((2.1e38..2.2e38).contains(&border), "{border}");
    assert_eq!(grid.columns[1].frame.lo, border);
}

#[test]
fn a_ruled_grid_with_no_text_is_not_a_table() {
    let rules = [
        horizontal(100.0, 40.0, 300.0),
        horizontal(120.0, 40.0, 300.0),
        vertical(40.0, 100.0, 120.0),
        vertical(170.0, 100.0, 120.0),
        vertical(300.0, 100.0, 120.0),
    ];

    assert_eq!(tables(&[], &rules), []);
    assert_eq!(tables(&[text("A sentence", 40.0, 300.0)], &rules), []);
}

#[test]
fn positions_that_are_not_numbers_do_not_stop_the_other_text() {
    let (mut spans, mut rules) = page(G17_SUMMARY);
    let expected = all_rows(&spans, &rules);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        spans.push(SpanBox {
            x0: bad,
            ..text("9.9", 200.0, 330.0)
        });
        spans.push(SpanBox {
            y1: bad,
            ..text("9.9", 200.0, 330.0)
        });
        spans.push(SpanBox {
            font_size: bad,
            ..text("9.9", 200.0, 330.0)
        });
        rules.push(horizontal(bad, 40.0, 300.0));
        rules.push(vertical(300.0, 100.0, bad));
    }
    spans.push(text("", 200.0, 330.0));
    spans.push(text("   ", 200.0, 330.0));

    assert_eq!(all_rows(&spans, &rules), expected);
}

#[test]
fn text_at_one_point_gives_a_result() {
    let spans = vec![
        SpanBox {
            x1: 40.0,
            y1: 100.0,
            ..text("9", 40.0, 100.0)
        };
        2_000
    ];
    let rules = vec![horizontal(100.0, 40.0, 40.0); 2_000];

    let page = extract_tables(&spans, &rules, &Options::default());

    let cells = page
        .tables
        .iter()
        .flat_map(|table| &table.rows)
        .flat_map(|row| &row.cells);
    let placed: usize = cells.map(|cell| cell.pieces.len()).sum();
    assert_eq!(placed + page.rest.len(), spans.len());
}

fn mirrored_page<'a>(labels: [&'a str; 4]) -> (Vec<SpanBox<'a>>, Vec<GridLine>) {
    let (mut spans, mut rules) = (Vec::new(), vec![horizontal(98.0, 30.0, 280.0)]);
    for (label, y) in labels.into_iter().zip([100.0, 114.0, 128.0, 142.0]) {
        spans.extend([text(label, 40.0, y), text(label, 220.0, y)]);
        rules.push(horizontal(y + 12.0, 30.0, 280.0));
    }
    rules.extend([30.0, 155.0, 280.0].map(|x| vertical(x, 98.0, 154.0)));
    (spans, rules)
}

#[test]
fn equal_values_are_a_table_and_axis_labels_are_not() {
    let (zeros, rules) = mirrored_page(["0"; 4]);
    let (axis, _) = mirrored_page(["175", "150", "125", "100"]);

    assert_eq!(all_rows(&zeros, &rules), [["0 | 0"; 4]]);
    assert_eq!(tables(&axis, &rules), []);
}
