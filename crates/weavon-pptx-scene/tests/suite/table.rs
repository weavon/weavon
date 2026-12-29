//! Table grids, merged cells and table styles.

use crate::common::*;
use weavon_pptx_scene::WarningKind;
use weavon_pptx_scene::color::ColorTransform;
use weavon_pptx_scene::geometry::Emu;
use weavon_pptx_scene::scene::{Cell, Fill, Line};
use weavon_pptx_scene::source::*;

const MEDIUM_STYLE_2_ACCENT_1: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";

fn cell(text: &str) -> TableCell {
    TableCell {
        text: body(vec![paragraph(text)]),
        ..TableCell::default()
    }
}

fn spanning(text: &str, rows: u32, columns: u32) -> TableCell {
    TableCell {
        row_span: Some(rows),
        grid_span: Some(columns),
        ..cell(text)
    }
}

fn covered(h_merge: bool, v_merge: bool) -> TableCell {
    TableCell {
        h_merge,
        v_merge,
        ..TableCell::default()
    }
}

fn grid(columns: &[i64], rows: Vec<Vec<TableCell>>) -> Table {
    let rows = rows.into_iter().map(|cells| TableRow {
        height: emu(370_840),
        cells,
    });
    Table {
        columns: columns.iter().map(|width| emu(*width)).collect(),
        rows: rows.collect(),
        ..Table::default()
    }
}

fn frame(table: Table) -> Element {
    Element {
        name: "Table".to_owned(),
        xfrm: Some(at(0, 0, 900, 900)),
        kind: ElementKind::Table(table),
        ..Element::default()
    }
}

/// The place of each cell: row, column, row span, column span, text.
fn places(cells: &[Cell]) -> Vec<(u32, u32, u32, u32, String)> {
    let place = |cell: &Cell| {
        let runs = cell.paragraphs.iter().flat_map(|item| &item.runs);
        let text = runs.map(|run| match &run.kind {
            RunKind::Text(text) => text.as_str(),
            _ => "",
        });
        (
            cell.row,
            cell.column,
            cell.row_span,
            cell.column_span,
            text.collect(),
        )
    };
    cells.iter().map(place).collect()
}

fn at_place(
    row: u32,
    column: u32,
    rows: u32,
    columns: u32,
    text: &str,
) -> (u32, u32, u32, u32, String) {
    (row, column, rows, columns, text.to_owned())
}

#[test]
fn merged_cells_cover_the_cells_that_the_file_marks() {
    let source = grid(
        &[100, 200, 300],
        vec![
            vec![spanning("A", 1, 2), covered(true, false), cell("B")],
            vec![
                spanning("C", 2, 2),
                covered(true, false),
                spanning("D", 2, 1),
            ],
            vec![
                covered(false, true),
                covered(true, true),
                covered(false, true),
            ],
        ],
    );
    let slide = slide(&deck(vec![frame(source)]));
    let table = table(&slide.shapes[0]);
    assert_eq!(table.columns, [100, 200, 300].map(emu));
    assert_eq!(table.rows, [370_840; 3].map(emu));
    assert_eq!(
        places(&table.cells),
        [
            at_place(0, 0, 1, 2, "A"),
            at_place(0, 2, 1, 1, "B"),
            at_place(1, 0, 2, 2, "C"),
            at_place(1, 2, 2, 1, "D"),
        ]
    );
}

#[test]
fn a_row_with_no_cells_for_covered_places_is_read_as_in_html() {
    let source = grid(
        &[100, 100, 100],
        vec![
            vec![spanning("A", 2, 1), spanning("B", 1, 2)],
            vec![cell("C"), cell("D")],
        ],
    );
    let slide = slide(&deck(vec![frame(source)]));
    assert_eq!(
        places(&table(&slide.shapes[0]).cells),
        [
            at_place(0, 0, 2, 1, "A"),
            at_place(0, 1, 1, 2, "B"),
            at_place(1, 1, 1, 1, "C"),
            at_place(1, 2, 1, 1, "D"),
        ]
    );
}

#[test]
fn a_short_row_with_a_marked_cell_has_one_cell_for_each_column() {
    let source = grid(
        &[100, 100, 100],
        vec![vec![spanning("A", 1, 2), covered(true, false)]],
    );
    let slide = slide(&deck(vec![frame(source)]));
    assert_eq!(
        places(&table(&slide.shapes[0]).cells),
        [at_place(0, 0, 1, 2, "A")]
    );
}

#[test]
fn a_span_stops_before_a_cell_that_the_file_does_not_mark() {
    let source = grid(
        &[100, 100],
        vec![
            vec![spanning("A", u32::MAX, u32::MAX), cell("B")],
            vec![
                TableCell {
                    h_merge: true,
                    ..cell("C")
                },
                covered(true, false),
            ],
            vec![spanning("D", 0, 0), cell("E")],
        ],
    );
    let deck = deck(vec![frame(source)]);
    assert_eq!(warnings(&deck), [WarningKind::TableMerge]);
    let scene = lowered(&deck).scene;
    let cells = &table(&scene.slides[0].shapes[0]).cells;
    assert_eq!(
        places(cells),
        [
            at_place(0, 0, 2, 1, "A"),
            at_place(0, 1, 1, 1, "B"),
            at_place(2, 0, 1, 1, "D"),
            at_place(2, 1, 1, 1, "E"),
        ]
    );
}

#[test]
fn a_span_that_leaves_the_grid_is_cut_with_a_warning() {
    let source = grid(&[100, 100], vec![vec![cell("A"), spanning("B", 1, 5)]]);
    let deck = deck(vec![frame(source)]);
    assert_eq!(warnings(&deck), [WarningKind::TableMerge]);
    let scene = lowered(&deck).scene;
    assert_eq!(
        places(&table(&scene.slides[0].shapes[0]).cells),
        [at_place(0, 0, 1, 1, "A"), at_place(0, 1, 1, 1, "B")]
    );
}

#[test]
fn a_covered_cell_with_no_merged_cell_over_it_keeps_its_text() {
    let orphan = TableCell {
        h_merge: true,
        ..cell("B")
    };
    let source = grid(
        &[100, 100],
        vec![
            vec![cell("A"), orphan],
            vec![covered(false, true), cell("C")],
        ],
    );
    let deck = deck(vec![frame(source)]);
    assert_eq!(warnings(&deck), [WarningKind::TableMerge]);
    let scene = lowered(&deck).scene;
    assert_eq!(
        places(&table(&scene.slides[0].shapes[0]).cells),
        [
            at_place(0, 0, 1, 1, "A"),
            at_place(0, 1, 1, 1, "B"),
            at_place(1, 1, 1, 1, "C"),
        ]
    );
}

#[test]
fn each_small_table_has_cells_in_the_grid_with_no_overlap() {
    let forms = [
        cell("x"),
        spanning("x", 2, 1),
        spanning("x", 1, 2),
        spanning("x", 2, 3),
        covered(true, true),
    ];
    for number in 0..forms.len().pow(6) {
        let pick = |place: u32| forms[number / forms.len().pow(place) % forms.len()].clone();
        let rows = vec![
            vec![pick(0), pick(1), pick(2)],
            vec![pick(3), pick(4), pick(5)],
        ];
        let texts = rows
            .iter()
            .flatten()
            .filter(|cell| !cell.text.paragraphs.is_empty());
        let texts = texts.count();
        let scene = lowered(&deck(vec![frame(grid(&[1, 1, 1], rows))])).scene;
        let cells = &table(&scene.slides[0].shapes[0]).cells;
        assert_eq!(cells.len(), texts, "table {number}");
        let mut taken = [[false; 3]; 2];
        for cell in cells {
            for row in cell.row..cell.row + cell.row_span {
                for column in cell.column..cell.column + cell.column_span {
                    let slot = &mut taken[row as usize][column as usize];
                    assert!(!*slot, "table {number}");
                    *slot = true;
                }
            }
        }
    }
}

#[test]
fn columns_with_no_width_share_the_rest_of_the_frame() {
    let row = || vec![cell("A"), cell("B"), cell("C"), cell("D")];
    let widths = |columns: &[i64]| {
        let slide = slide(&deck(vec![frame(grid(columns, vec![row()]))]));
        table(&slide.shapes[0])
            .columns
            .iter()
            .map(|width| width.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&[100, 200, 300, 300]), [100, 200, 300, 300]);
    assert_eq!(widths(&[100, 0, 300]), [100, 250, 300, 250]);
    assert_eq!(widths(&[]), [225; 4]);
    assert_eq!(widths(&[-5, 900, 900, 900]), [0, 900, 900, 900]);
    assert_eq!(widths(&[898]), [898, 1, 0, 1]);
}

#[test]
fn an_empty_table_has_no_cells() {
    for source in [
        grid(&[], vec![]),
        grid(&[], vec![vec![]]),
        grid(&[5], vec![vec![]]),
    ] {
        let slide = slide(&deck(vec![frame(source)]));
        assert!(table(&slide.shapes[0]).cells.is_empty());
    }
}

fn look(cell: &Cell) -> (Option<String>, String, bool) {
    let fill = match &cell.fill {
        Some(Fill::Solid(paint)) => Some(paint.color.rgb().to_string()),
        None => None,
        other => panic!("not a solid fill: {other:?}"),
    };
    let format = &cell.paragraphs[0].runs[0].format;
    (fill, format.paint.color.rgb().to_string(), format.bold)
}

fn width(line: Option<Line>) -> Option<i64> {
    line.map(|line| line.width.get())
}

#[test]
fn the_default_table_style_of_powerpoint_needs_no_definition() {
    let row = || vec![cell("a"), cell("b")];
    let mut source = grid(&[450, 450], vec![row(), row(), row(), row()]);
    source.style = Some(MEDIUM_STYLE_2_ACCENT_1.to_lowercase());
    source.parts = TableParts {
        first_row: true,
        band_rows: true,
        ..TableParts::default()
    };
    let slide = slide(&deck(vec![frame(source)]));
    let table = table(&slide.shapes[0]);
    assert!(table.has_header);
    let head = (Some("4472C4".to_owned()), "FFFFFF".to_owned(), true);
    let odd = (Some("CFD5EA".to_owned()), "000000".to_owned(), false);
    let even = (Some("E9EBF5".to_owned()), "000000".to_owned(), false);
    let looks: Vec<_> = table.cells.iter().step_by(2).map(look).collect();
    assert_eq!(looks, [head, odd.clone(), even, odd]);
    let lines = table.cells[0].lines;
    assert_eq!(width(lines.top), Some(12_700));
    assert_eq!(width(lines.bottom), Some(38_100));
    assert_eq!(lines.top.unwrap().paint.color.rgb(), hex("FFFFFF"));
}

#[test]
fn a_later_part_of_a_table_style_counts_before_an_earlier_part() {
    let part = |color: &str| TablePartStyle {
        fill: Some(FillSource::Solid(scheme(color))),
        ..TablePartStyle::default()
    };
    let style = TableStyle {
        id: "{OWN}".to_owned(),
        whole: part("lt1"),
        band1_columns: part("lt2"),
        band2_columns: part("dk2"),
        band1_rows: part("dk1"),
        first_row: part("accent1"),
        last_row: part("accent2"),
        first_column: part("accent3"),
        last_column: part("accent4"),
        ..TableStyle::default()
    };
    let row = || vec![cell("a"), cell("b"), cell("c"), cell("d")];
    let fills = |parts| {
        let mut source = grid(&[1; 4], vec![row(), row(), row(), row()]);
        source.style = Some("{own}".to_owned());
        source.parts = parts;
        source.rows[2].cells[2].fill = Some(FillSource::Solid(scheme("accent6")));
        source.rows[2].cells[1].fill = Some(FillSource::None);
        let mut deck = deck(vec![frame(source)]);
        deck.table_styles = vec![style.clone()];
        let slide = slide(&deck);
        let looks = table(&slide.shapes[0]).cells.iter().map(look);
        let names = looks.map(|(fill, ..)| match fill.as_deref() {
            Some("FFFFFF") => 'w',
            Some("E7E6E6") => 'o',
            Some("44546A") => 'e',
            Some("000000") => 'r',
            Some("4472C4") => '1',
            Some("ED7D31") => '2',
            Some("A5A5A5") => '3',
            Some("FFC000") => '4',
            Some("70AD47") => '6',
            None => '-',
            other => panic!("unknown fill: {other:?}"),
        });
        names.collect::<String>()
    };
    let all = TableParts {
        first_row: true,
        last_row: true,
        first_column: true,
        last_column: true,
        band_rows: true,
        band_columns: true,
    };
    assert_eq!(fills(TableParts::default()), "wwwwwwwww-6wwwww");
    assert_eq!(fills(all), concat!("3114", "3rr4", "3-64", "3224"));
    let columns = TableParts {
        band_columns: true,
        ..TableParts::default()
    };
    assert_eq!(fills(columns), concat!("oeoe", "oeoe", "o-6e", "oeoe"));
}

#[test]
fn outer_and_inner_lines_of_a_table_style() {
    let line = |width| {
        Some(LineSource {
            width: Some(emu(width)),
            fill: Some(FillSource::Solid(scheme("tx1"))),
            ..LineSource::default()
        })
    };
    let style = TableStyle {
        id: "{OWN}".to_owned(),
        whole: TablePartStyle {
            lines: Sides {
                left: line(1),
                top: line(2),
                right: line(3),
                bottom: line(4),
            },
            inside_h: line(5),
            inside_v: line(6),
            ..TablePartStyle::default()
        },
        ..TableStyle::default()
    };
    let mut source = grid(
        &[1, 1, 1],
        vec![
            vec![spanning("a", 1, 2), covered(true, false), cell("b")],
            vec![cell("c"), cell("d"), cell("e")],
        ],
    );
    source.style = Some("{OWN}".to_owned());
    source.rows[1].cells[1].lines.left = Some(LineSource {
        fill: Some(FillSource::None),
        ..LineSource::default()
    });
    let mut deck = deck(vec![frame(source)]);
    deck.table_styles = vec![style];
    let slide = slide(&deck);
    let found: Vec<_> = table(&slide.shapes[0])
        .cells
        .iter()
        .map(|cell| {
            let lines = cell.lines;
            [lines.left, lines.top, lines.right, lines.bottom].map(|line| width(line).unwrap_or(0))
        })
        .collect();
    let expected = [
        [1, 2, 6, 5],
        [6, 2, 3, 5],
        [1, 5, 6, 4],
        [0, 5, 6, 4],
        [6, 5, 3, 4],
    ];
    assert_eq!(found, expected);
}

#[test]
fn a_table_style_with_no_definition_gives_a_warning() {
    let mut source = grid(&[1], vec![vec![cell("a")]]);
    source.style = Some("{00000000-0000-0000-0000-000000000000}".to_owned());
    let lowered = lowered(&deck(vec![frame(source)]));
    assert_eq!(lowered.warnings[0].kind, WarningKind::TableStyle);
    let detail = "{00000000-0000-0000-0000-000000000000}";
    assert_eq!(lowered.warnings[0].detail, detail);
}

#[test]
fn a_cell_has_its_own_margins_and_its_own_text_formats() {
    let mut own = cell("a");
    own.insets.left = Some(Emu::ZERO);
    own.anchor = Some(Anchor::Center);
    own.fill = Some(FillSource::Solid(
        scheme("accent1").with(ColorTransform::Alpha(pct(50_000))),
    ));
    own.text.list_style = TextStyle::default().with_level(0, sized(1100));
    let mut deck = deck(vec![frame(grid(&[1], vec![vec![own]]))]);
    deck.masters[0].other_style = TextStyle::default().with_level(0, sized(1800));
    let slide = slide(&deck);
    let found = &table(&slide.shapes[0]).cells[0];
    let insets = Sides {
        left: Emu::ZERO,
        top: emu(45_720),
        right: emu(91_440),
        bottom: emu(45_720),
    };
    assert_eq!((found.insets, found.anchor), (insets, Anchor::Center));
    assert!(matches!(found.fill, Some(Fill::Solid(paint)) if paint.opacity == pct(50_000)));
    assert_eq!(found.paragraphs[0].runs[0].format.size.get(), 1100);
}

#[test]
fn a_short_row_reserves_space_for_the_cells_after_an_oversized_span() {
    let source = grid(
        &[100, 100, 100],
        vec![vec![spanning("A", 1, u32::MAX), cell("B")]],
    );
    let result = lowered(&deck(vec![frame(source)]));
    let cells = &table(&result.scene.slides[0].shapes[0]).cells;
    assert_eq!(
        places(cells),
        [at_place(0, 0, 1, 2, "A"), at_place(0, 2, 1, 1, "B")]
    );
    assert_eq!(result.warnings[0].kind, WarningKind::TableMerge);
}

#[test]
fn a_vertical_span_reserves_room_in_compact_rows() {
    let source = grid(
        &[100, 100, 100],
        vec![
            vec![spanning("A", u32::MAX, 2), covered(true, false), cell("B")],
            vec![cell("C"), cell("D")],
        ],
    );
    let result = lowered(&deck(vec![frame(source)]));
    let cells = &table(&result.scene.slides[0].shapes[0]).cells;
    assert_eq!(
        places(cells),
        [
            at_place(0, 0, 1, 2, "A"),
            at_place(0, 2, 1, 1, "B"),
            at_place(1, 0, 1, 1, "C"),
            at_place(1, 1, 1, 1, "D"),
        ]
    );
    assert_eq!(result.warnings[0].kind, WarningKind::TableMerge);
}
