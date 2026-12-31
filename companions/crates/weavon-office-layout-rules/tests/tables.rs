//! Column widths, table edges and cell frames.

use weavon_office_layout_rules::CompatMode;
use weavon_office_layout_rules::table_layout::{
    CellSpec, ContentWidth, FloatingPlace, PreferredWidth, RowSpec, Sides, TableAlignment,
    TableLayout, TableSpec,
};
use weavon_office_layout_rules::units::Twips;

const OLD: CompatMode = CompatMode::WORD_2010;
const NEW: CompatMode = CompatMode::WORD_2013;
const AUTO: PreferredWidth = PreferredWidth::Auto;

fn dxa(width: i64) -> PreferredWidth {
    PreferredWidth::Fixed(Twips(width))
}

/// A cell with the usual margins of 108 twips.
fn cell(width: PreferredWidth, min: i64, max: i64) -> CellSpec {
    CellSpec {
        span: 1,
        width,
        margins: Sides {
            left: Some(Twips(108)),
            right: Some(Twips(108)),
        },
        content: ContentWidth {
            min: Twips(min),
            max: Twips(max),
        },
        ..CellSpec::default()
    }
}

fn lined(cell: CellSpec, left: i64, right: i64) -> CellSpec {
    CellSpec {
        borders: Sides { left, right },
        ..cell
    }
}

fn spanning(cell: CellSpec, span: usize) -> CellSpec {
    CellSpec { span, ..cell }
}

fn row(cells: &[CellSpec]) -> RowSpec<'_> {
    RowSpec {
        cells,
        ..RowSpec::default()
    }
}

fn twips(widths: &[i64]) -> Vec<Twips> {
    widths.iter().copied().map(Twips).collect()
}

fn fixed<'a>(mode: CompatMode, grid: &'a [Twips], rows: &'a [RowSpec<'a>]) -> TableSpec<'a> {
    TableSpec {
        mode,
        layout: TableLayout::Fixed,
        grid,
        rows,
        ..TableSpec::default()
    }
}

fn autofit<'a>(mode: CompatMode, rows: &'a [RowSpec<'a>]) -> TableSpec<'a> {
    TableSpec {
        mode,
        rows,
        ..TableSpec::default()
    }
}

#[test]
fn a_fixed_table_without_widths_keeps_its_grid() {
    let cells = [cell(AUTO, 0, 0); 2];
    let (rows, grid) = ([row(&cells)], twips(&[1000, 2000]));
    assert_eq!(fixed(NEW, &grid, &rows).column_widths(Twips(9000)), grid);
}

#[test]
fn cell_widths_of_a_fixed_table_beat_the_grid() {
    let cells = [cell(dxa(1500), 0, 0), cell(dxa(2500), 0, 0)];
    let (rows, grid) = ([row(&cells)], twips(&[1000, 2000]));
    assert_eq!(
        fixed(NEW, &grid, &rows).column_widths(Twips(9000)),
        twips(&[1500, 2500])
    );
}

#[test]
fn a_spanning_cell_of_a_fixed_table_widens_its_last_column() {
    let narrow = [cell(dxa(1000), 0, 0); 2];
    let wide = [spanning(cell(dxa(2500), 0, 0), 2)];
    let rows = [row(&narrow), row(&wide)];
    assert_eq!(
        fixed(NEW, &[], &rows).column_widths(Twips(9000)),
        twips(&[1000, 1500])
    );
}

#[test]
fn the_width_of_a_cell_that_continues_a_merge_does_not_count() {
    let first = [cell(dxa(1000), 0, 0)];
    let below = [CellSpec {
        continues_merge: true,
        ..cell(dxa(4000), 0, 0)
    }];
    let rows = [row(&first), row(&below)];
    assert_eq!(
        fixed(NEW, &[], &rows).column_widths(Twips(9000)),
        twips(&[1000])
    );
}

#[test]
fn skipped_grid_columns_have_their_own_widths() {
    let cells = [cell(dxa(1000), 0, 0)];
    let rows = [RowSpec {
        skipped_before: 1,
        width_before: dxa(500),
        skipped_after: 1,
        width_after: dxa(700),
        cells: &cells,
    }];
    let table = fixed(NEW, &[], &rows);
    assert_eq!(table.column_count(), 3);
    assert_eq!(table.column_widths(Twips(9000)), twips(&[500, 1000, 700]));
}

#[test]
fn a_full_width_table_depends_on_the_mode_and_the_alignment() {
    let cells = [lined(cell(AUTO, 0, 0), 4, 4)];
    let (rows, grid) = ([row(&cells)], twips(&[1000]));
    let table = |mode, alignment| TableSpec {
        width: PreferredWidth::Percent(5000),
        alignment,
        ..fixed(mode, &grid, &rows)
    };
    let width = |mode, alignment| table(mode, alignment).column_widths(Twips(9000));
    assert_eq!(width(OLD, TableAlignment::Start), twips(&[9216]));
    assert_eq!(width(NEW, TableAlignment::Start), twips(&[8990]));
    assert_eq!(width(NEW, TableAlignment::Center), twips(&[9000]));
}

#[test]
fn shares_above_the_whole_keep_the_saved_grid() {
    let table = |cells: &[CellSpec]| {
        let (rows, grid) = ([row(cells)], twips(&[1000, 3000]));
        TableSpec {
            width: dxa(8000),
            ..fixed(NEW, &grid, &rows)
        }
        .column_widths(Twips(9000))
    };
    let share = |share| cell(PreferredWidth::Percent(share), 0, 0);
    assert_eq!(table(&[share(3000), share(3000)]), twips(&[2000, 6000]));
    assert_eq!(table(&[share(2500), share(2500)]), twips(&[4000, 4000]));
}

#[test]
fn an_autofit_table_is_as_wide_as_its_lines() {
    let cells = [cell(AUTO, 500, 1000), cell(AUTO, 500, 3000)];
    let rows = [row(&cells)];
    assert_eq!(
        autofit(NEW, &rows).column_widths(Twips(9000)),
        twips(&[1216, 3216])
    );
}

#[test]
fn an_autofit_table_without_room_narrows_by_the_slack_of_its_columns() {
    let cells = [cell(AUTO, 500, 1000), cell(AUTO, 500, 3000)];
    let rows = [row(&cells)];
    let table = autofit(NEW, &rows);
    assert_eq!(table.column_widths(Twips(3000)), twips(&[977, 2023]));
    assert_eq!(table.column_widths(Twips(1000)), twips(&[716, 716]));
}

#[test]
fn an_autofit_table_with_a_width_shares_it_by_the_content() {
    let cells = [cell(AUTO, 500, 1000), cell(AUTO, 500, 3000)];
    let rows = [row(&cells)];
    let table = TableSpec {
        width: PreferredWidth::Percent(5000),
        ..autofit(NEW, &rows)
    };
    assert_eq!(table.column_widths(Twips(6000)), twips(&[1646, 4354]));
}

#[test]
fn a_cell_width_replaces_the_widest_line_but_not_the_widest_word() {
    let widths = |min| {
        let cells = [cell(dxa(2000), min, 5000), cell(AUTO, 500, 1000)];
        autofit(NEW, &[row(&cells)]).column_widths(Twips(9000))
    };
    assert_eq!(widths(500), twips(&[2000, 1216]));
    assert_eq!(widths(3000), twips(&[3216, 1216]));
}

#[test]
fn cell_shares_divide_the_width_of_the_table() {
    let share = |share| cell(PreferredWidth::Percent(share), 500, 1000);
    let cells = [share(1250), share(3750)];
    let table = TableSpec {
        width: dxa(8000),
        ..autofit(NEW, &[row(&cells)])
    }
    .column_widths(Twips(9000));
    assert_eq!(table, twips(&[2000, 6000]));
}

#[test]
fn text_that_cannot_wrap_makes_its_column_as_wide_as_the_line() {
    let cells = [CellSpec {
        no_wrap: true,
        ..cell(AUTO, 500, 3000)
    }];
    assert_eq!(
        autofit(NEW, &[row(&cells)]).column_widths(Twips(1000)),
        twips(&[3216])
    );
}

#[test]
fn a_spanning_cell_shares_what_its_columns_lack() {
    let narrow = [cell(AUTO, 100, 100); 2];
    let wide = [spanning(cell(AUTO, 1000, 1000), 2)];
    let rows = [row(&narrow), row(&wide)];
    assert_eq!(
        autofit(NEW, &rows).column_widths(Twips(9000)),
        twips(&[608, 608])
    );
}

#[test]
fn an_empty_cell_without_margins_keeps_a_little_room() {
    let cells = [CellSpec::default()];
    assert_eq!(
        autofit(NEW, &[row(&cells)]).column_widths(Twips(9000)),
        twips(&[26])
    );
}

#[test]
fn text_insets_hold_the_margin_or_half_the_line() {
    let insets = |margin, line| {
        let cell = CellSpec {
            margins: Sides {
                left: margin,
                right: margin,
            },
            ..lined(CellSpec::default(), line, line)
        };
        (cell.text_insets().left.0, cell.text_insets().right.0)
    };
    assert_eq!(insets(Some(Twips(108)), 24), (108, 108));
    assert_eq!(insets(Some(Twips(0)), 24), (30, 30));
    assert_eq!(insets(None, 0), (10, 10));
}

#[test]
fn the_left_edge_follows_the_lines_from_word_2013_on_and_the_text_before() {
    let cells = [lined(cell(AUTO, 0, 0), 8, 16)];
    let rows = [row(&cells)];
    let edge = |mode, indent: Option<i64>, alignment| {
        TableSpec {
            indent: indent.map(Twips),
            alignment,
            ..autofit(mode, &rows)
        }
        .left_edge(Twips(9000), Twips(4001))
        .0
    };
    assert_eq!(edge(NEW, Some(100), TableAlignment::Start), 110);
    assert_eq!(edge(NEW, None, TableAlignment::Start), 10);
    assert_eq!(edge(OLD, Some(100), TableAlignment::Start), -8);
    assert_eq!(edge(OLD, None, TableAlignment::Start), 0);
    assert_eq!(edge(NEW, Some(100), TableAlignment::Center), 2499);
    assert_eq!(edge(OLD, Some(100), TableAlignment::Center), 2499);
    assert_eq!(edge(NEW, Some(100), TableAlignment::End), 4999 - 20);
    assert_eq!(edge(OLD, Some(100), TableAlignment::End), 4999 + 108);
}

#[test]
fn a_centered_table_that_is_too_wide_hangs_over_both_edges() {
    let cells = [cell(AUTO, 0, 0)];
    let rows = [row(&cells)];
    let table = TableSpec {
        alignment: TableAlignment::Center,
        ..autofit(NEW, &rows)
    };
    assert_eq!(table.left_edge(Twips(9000), Twips(9201)), Twips(-101));
}

#[test]
fn cell_spacing_turns_off_the_old_shift_to_the_left() {
    let cells = [cell(AUTO, 0, 0)];
    let rows = [row(&cells)];
    let edge = |spacing| {
        TableSpec {
            indent: Some(Twips(100)),
            cell_spacing: Twips(spacing),
            ..autofit(OLD, &rows)
        }
        .left_edge(Twips(9000), Twips(4000))
    };
    assert_eq!(edge(15), Twips(100));
    assert_eq!(edge(-15), Twips(-8));
}

#[test]
fn a_right_to_left_table_starts_at_the_right() {
    let cells = [
        lined(cell(AUTO, 0, 0), 0, 8),
        lined(cell(AUTO, 0, 0), 16, 0),
    ];
    let rows = [row(&cells)];
    let table = TableSpec {
        right_to_left: true,
        ..autofit(NEW, &rows)
    };
    let widths = twips(&[1000, 3000]);
    let left = table.left_edge(Twips(9000), Twips(4000));
    assert_eq!(left, Twips(4990));
    let [row] = &rows;
    let frames: Vec<(i64, i64)> = table
        .cell_frames(row, &widths, left)
        .map(|frame| (frame.left.0, frame.right.0))
        .collect();
    assert_eq!(frames, [(7990, 8990), (4990, 7990)]);
}

#[test]
fn a_floating_table_counts_from_its_anchor_area() {
    let cells = [lined(cell(AUTO, 0, 0), 8, 8)];
    let rows = [row(&cells)];
    let edge = |mode, place| {
        autofit(mode, &rows)
            .floating_edge(Twips(9000), Twips(4000), place)
            .0
    };
    assert_eq!(edge(NEW, FloatingPlace::Offset(Twips(300))), 310);
    assert_eq!(edge(OLD, FloatingPlace::Offset(Twips(300))), 300);
    assert_eq!(edge(NEW, FloatingPlace::Align(TableAlignment::End)), 4990);
    assert_eq!(
        edge(NEW, FloatingPlace::Align(TableAlignment::Center)),
        2500
    );
}

#[test]
fn cell_frames_hold_the_margins_and_the_spacing() {
    let cells = [cell(AUTO, 0, 0), cell(AUTO, 0, 0)];
    let row = row(&cells);
    let rows = [row];
    let frames = |spacing| -> Vec<[i64; 4]> {
        TableSpec {
            cell_spacing: Twips(spacing),
            ..autofit(NEW, &rows)
        }
        .cell_frames(&row, &twips(&[1000, 2000]), Twips(50))
        .map(|f| [f.left, f.right, f.text_left, f.text_right].map(|edge| edge.0))
        .collect()
    };
    assert_eq!(frames(0), [[50, 1050, 158, 942], [1050, 3050, 1158, 2942]]);
    assert_eq!(frames(20), [[50, 1050, 198, 922], [1050, 3050, 1178, 2902]]);
}

#[test]
fn a_nested_table_needs_room_for_its_lines_from_word_2013_on() {
    let cells = [cell(AUTO, 0, 0); 2].map(|cell| lined(cell, 8, 8));
    let (rows, grid) = ([row(&cells)], twips(&[1000, 1000]));
    let width = |mode| fixed(mode, &grid, &rows).content_width();
    assert_eq!((width(NEW).min, width(NEW).max), (Twips(2020), Twips(2020)));
    assert_eq!((width(OLD).min, width(OLD).max), (Twips(2000), Twips(2000)));
}

#[test]
fn a_one_twip_table_assigns_the_rounding_remainder() {
    let table = TableSpec {
        width: dxa(1),
        ..fixed(NEW, &[Twips(0); 3], &[])
    };
    assert_eq!(table.column_widths(Twips(100)), twips(&[1, 0, 0]));
}

#[test]
fn very_large_weights_keep_their_proportions() {
    let table = TableSpec {
        width: dxa(100),
        ..fixed(NEW, &[Twips(i64::MAX), Twips(i64::MAX / 3)], &[])
    };
    assert_eq!(table.column_widths(Twips(100)), twips(&[75, 25]));
}

#[test]
fn excessive_cell_shares_do_not_wrap_the_total() {
    let pair = [cell(PreferredWidth::Percent(i64::MAX), 0, 0); 2];
    let wide = [spanning(cell(PreferredWidth::Percent(5000), 0, 0), 2)];
    let rows = [row(&pair), row(&wide)];
    let grid = twips(&[500, 700]);
    assert_eq!(fixed(NEW, &grid, &rows).column_widths(Twips(1000)), grid);
    assert_eq!(autofit(NEW, &rows).column_widths(Twips(1000)).len(), 2);
}

#[test]
fn invalid_spans_do_not_allocate_a_grid_or_wrap_the_next_cell() {
    let cells = [
        spanning(CellSpec::default(), usize::MAX),
        CellSpec::default(),
    ];
    let rows = [row(&cells)];
    for table in [fixed(NEW, &[], &rows), autofit(NEW, &rows)] {
        assert!(table.column_widths(Twips(1000)).is_empty());
        let frames: Vec<_> = table.cell_frames(&rows[0], &[], Twips(0)).collect();
        assert!(frames.iter().all(|frame| frame.left == frame.right));
    }
}

#[test]
fn the_text_area_of_a_collapsed_cell_is_empty() {
    let cells = [cell(AUTO, 0, 0); 2];
    let rows = [row(&cells)];
    let grid = twips(&[-200, 0]);
    let table = fixed(NEW, &grid, &rows);
    assert_eq!(table.column_widths(Twips(1000)), twips(&[0, 0]));
    for frame in table.cell_frames(&rows[0], &grid, Twips(100)) {
        assert_eq!(
            (frame.text_left, frame.text_right),
            (Twips(100), Twips(100))
        );
    }
}

#[test]
fn a_nested_fixed_table_uses_its_grid_before_the_parent_width_is_known() {
    let cells = [cell(PreferredWidth::Percent(2500), 0, 0); 2];
    let rows = [row(&cells)];
    let grid = twips(&[1000, 1200]);
    let table = TableSpec {
        width: PreferredWidth::Percent(5000),
        ..fixed(NEW, &grid, &rows)
    };
    assert_eq!(table.content_width().min, Twips(2200));
    assert_eq!(table.column_widths(Twips(3000)), twips(&[1500, 1500]));
}

#[test]
fn rounding_an_expansion_keeps_each_columns_minimum_width() {
    let cells = [6, 7, 7, 7].map(|width| CellSpec {
        content: ContentWidth {
            min: Twips(width),
            max: Twips(width),
        },
        ..CellSpec::default()
    });
    let rows = [row(&cells)];
    let table = TableSpec {
        width: dxa(109),
        ..autofit(NEW, &rows)
    };
    let widths = table.column_widths(Twips(109));
    assert_eq!(widths.iter().copied().sum::<Twips>(), Twips(109));
    for (width, minimum) in widths.iter().zip([26, 27, 27, 27]) {
        assert!(*width >= Twips(minimum), "{width:?} < {minimum}");
    }
}

#[test]
fn a_spanning_minimum_keeps_an_expanded_grid_that_already_fits() {
    let cells = [cell(dxa(600), 0, 0), cell(dxa(1400), 800, 1100)];
    let span = [spanning(cell(AUTO, 2184, 2184), 2)];
    let rows = [row(&cells), row(&span)];
    let widths = |grid: &[Twips]| {
        TableSpec {
            width: dxa(2000),
            grid,
            ..autofit(NEW, &rows)
        }
        .column_widths(Twips(2000))
    };
    let grid = twips(&[800, 1600]);
    assert_eq!(widths(&grid), grid);
    assert_eq!(widths(&twips(&[400, 2000])), widths(&[]));
    assert_eq!(widths(&twips(&[800, 1700])), widths(&[]));
}
