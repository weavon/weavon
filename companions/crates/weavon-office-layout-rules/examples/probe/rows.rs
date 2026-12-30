//! The `rows` request, with one `row` line for each row and one `cell` line for each cell, up to
//! an `end` line.

use weavon_office_layout_rules::table_layout::rows::{
    CellHeight, MergedCell, RowFlow, RowHeight, VerticalAlignment, grow_for_merged_cells, paginate,
    top_line,
};
use weavon_office_layout_rules::units::Twips;

use super::args::{compat_mode, int};

struct Row {
    rule: RowHeight,
    top_line: Twips,
    header: bool,
    cant_split: bool,
    cells: Vec<Cell>,
}

struct Cell {
    height: CellHeight,
    align: VerticalAlignment,
    breaks: Vec<Twips>,
    extra_top: Twips,
    covers: usize,
}

/// `rows id mode first-room page-room`. The answer has the height of each row, the pieces as
/// `row/page/top/height/cuts`, and the distance from the top of each cell's content area to its
/// content.
pub(crate) fn rows<'a>(fields: &[&str], lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mode = compat_mode(fields.get(2));
    let mut rows: Vec<Row> = Vec::new();
    for line in lines.take_while(|line| *line != "end") {
        let f: Vec<&str> = line.split('\t').collect();
        if f.first() == Some(&"row") {
            let height = Twips(int(f.get(2)));
            rows.push(Row {
                rule: match f.get(1) {
                    Some(&"exact") => RowHeight::Exact(height),
                    Some(&"atLeast") => RowHeight::AtLeast(height),
                    _ => RowHeight::Auto,
                },
                top_line: top_line(mode, int(f.get(3)), int(f.get(4))),
                header: int(f.get(5)) == 1,
                cant_split: int(f.get(6)) == 1,
                cells: Vec::new(),
            });
        } else if let Some(row) = rows.last_mut() {
            let margin_top = Twips(int(f.get(1)));
            let mut breaks = list(f.get(4));
            let content = breaks.last().copied().unwrap_or_default();
            for place in &mut breaks {
                *place += row.top_line + margin_top;
            }
            if content == Twips::ZERO {
                breaks.clear();
            }
            row.cells.push(Cell {
                height: CellHeight {
                    content,
                    margin_top,
                    margin_bottom: Twips(int(f.get(2))),
                },
                align: match f.get(3) {
                    Some(&"center") => VerticalAlignment::Center,
                    Some(&"bottom") => VerticalAlignment::Bottom,
                    _ => VerticalAlignment::Top,
                },
                breaks,
                extra_top: Twips::ZERO,
                covers: usize::try_from(int(f.get(5))).unwrap_or(1),
            });
        }
    }
    let cells: Vec<Vec<CellHeight>> = rows
        .iter()
        .map(|row| {
            let one_row = |cell: &Cell| CellHeight {
                content: if cell.covers > 1 {
                    Twips::ZERO
                } else {
                    cell.height.content
                },
                ..cell.height
            };
            row.cells.iter().map(one_row).collect()
        })
        .collect();
    for (row, heights) in rows.iter_mut().zip(&cells) {
        let top = row.rule.shared_top(heights);
        for cell in &mut row.cells {
            cell.extra_top = (top - cell.height.margin_top).at_least_zero();
            cell.height.margin_top += cell.extra_top;
            for place in &mut cell.breaks {
                *place += cell.extra_top;
            }
        }
    }
    let mut heights: Vec<Twips> = rows
        .iter()
        .zip(&cells)
        .map(|(row, cells)| row.rule.resolve(row.top_line, cells))
        .collect();
    let rules: Vec<RowHeight> = rows.iter().map(|row| row.rule).collect();
    let merged: Vec<MergedCell> = rows
        .iter()
        .enumerate()
        .flat_map(|(first, row)| {
            let long = row.cells.iter().filter(|cell| cell.covers > 1);
            long.map(move |cell| MergedCell {
                first,
                rows: cell.covers,
                needed: row.top_line + used(&cell.height),
            })
        })
        .collect();
    grow_for_merged_cells(&mut heights, &rules, &merged);
    let breaks: Vec<Vec<&[Twips]>> = rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| cell.breaks.as_slice())
                .collect()
        })
        .collect();
    let flows: Vec<RowFlow> = rows
        .iter()
        .zip(&cells)
        .zip(&breaks)
        .zip(&heights)
        .map(|(((row, cells), breaks), height)| RowFlow {
            height: *height,
            least: row.rule.least(row.top_line, cells),
            lead: row.top_line
                + cells
                    .iter()
                    .map(|cell| cell.margin_top)
                    .max()
                    .unwrap_or_default(),
            trail: cells
                .iter()
                .map(|cell| cell.margin_bottom)
                .max()
                .unwrap_or_default(),
            header: row.header,
            cant_split: row.cant_split || matches!(row.rule, RowHeight::Exact(_)),
            breaks,
        })
        .collect();
    let pieces = paginate(&flows, Twips(int(fields.get(3))), Twips(int(fields.get(4))));
    let heights = join(flows.iter().map(|row| row.height.0), ",");
    let pieces: Vec<String> = pieces
        .iter()
        .map(|piece| {
            let cuts = join(piece.cuts.iter().map(|cut| cut.0), ":");
            format!(
                "{}/{}/{}/{}/{cuts}",
                piece.row, piece.page, piece.top.0, piece.height.0
            )
        })
        .collect();
    let offsets = rows.iter().zip(&flows).flat_map(|(row, flow)| {
        row.cells.iter().map(|cell| {
            let free = flow.height - row.top_line - used(&cell.height);
            (cell.extra_top + cell.align.offset(free)).0
        })
    });
    let id = fields.get(1).unwrap_or(&"");
    format!(
        "{id}\t{heights}\t{}\t{}",
        pieces.join(","),
        join(offsets, ",")
    )
}

fn used(cell: &CellHeight) -> Twips {
    cell.margin_top + cell.content + cell.margin_bottom
}

fn list(field: Option<&&str>) -> Vec<Twips> {
    field
        .into_iter()
        .flat_map(|text| text.split(','))
        .filter_map(|text| text.parse().ok().map(Twips))
        .collect()
}

fn join(values: impl Iterator<Item = i64>, separator: &str) -> String {
    let values: Vec<String> = values.map(|value| value.to_string()).collect();
    values.join(separator)
}
