use weavon_ast::{Block, Cell, ColSpec, Row, Table, TableBody, TableHead};
use weavon_plugin_kit::work::{Kept, abandon, can_sort, check_fuel, push, sort_by};
use weavon_plugin_sdk::{Failure, fueled, has_room};

use crate::Budget;

#[derive(Debug, Default)]
pub(crate) struct Placed {
    pub(crate) row: usize,
    pub(crate) column: usize,
    pub(crate) row_span: usize,
    pub(crate) col_span: usize,
    pub(crate) content: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Size {
    pub(crate) rows: usize,
    pub(crate) columns: usize,
}

impl Size {
    pub(crate) fn places(self) -> usize {
        self.rows.saturating_mul(self.columns)
    }
}

#[derive(Debug)]
pub(crate) struct Edges(Vec<i32>);

impl Edges {
    pub(crate) fn new(
        positions: impl Iterator<Item = i32>,
        tolerance: i32,
    ) -> Result<Self, Failure> {
        const UNITS_PER_COMPARISON: u64 = 10;
        let mut sorted = Vec::new();
        for position in fueled(positions) {
            push(&mut sorted, position)?;
        }
        if !can_sort(&sorted, UNITS_PER_COMPARISON) {
            return Err(Failure::Limit);
        }
        sorted.sort_unstable();
        sorted.dedup_by(|next, edge| next.saturating_sub(*edge) <= tolerance);
        Ok(Edges(sorted))
    }

    pub(crate) fn tracks(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    pub(crate) fn index(&self, position: i32) -> usize {
        let after = self.0.partition_point(|&edge| edge <= position);
        after.saturating_sub(1)
    }
}

pub(crate) fn table(
    size: Size,
    header_rows: usize,
    mut cells: Kept<Vec<Placed>>,
    budget: &mut Budget,
) -> Result<Block, Failure> {
    const ASKED_COLUMNS: usize = 16;
    const UNITS_PER_COMPARISON: u64 = 25;
    budget.spend_cells(size.places())?;
    sort_by(&mut cells, UNITS_PER_COMPARISON, |a, b| {
        (a.row, a.column).cmp(&(b.row, b.column))
    });
    let mut covered = vec![false; size.places()];
    let cells = Kept::into_inner(cells).into_iter();
    let mut cells = Kept::new(cells.peekable());
    let mut header_rows = header_rows.min(size.rows);
    let (mut head, mut body) = (Kept::new(Vec::new()), Kept::new(Vec::new()));
    for row in 0..size.rows {
        check_fuel(0)?;
        let mut out = Kept::new(Vec::new());
        if !has_room(out.try_reserve_exact(size.columns)) {
            return Err(Failure::Limit);
        }
        for column in 0..size.columns {
            if column % ASKED_COLUMNS == ASKED_COLUMNS - 1 {
                check_fuel(0)?;
            }
            let mut placed: Kept<Option<Placed>> = Kept::default();
            while let Some(cell) = cells.next_if(|cell| (cell.row, cell.column) <= (row, column)) {
                if placed.is_some() {
                    abandon(cell);
                    check_fuel(0)?;
                } else {
                    *placed = Some(cell);
                }
            }
            if is_covered(&covered, size, row, column) {
                continue;
            }
            let Some(placed) = placed.as_mut() else {
                out.push(Cell::default());
                continue;
            };
            let (row_span, col_span) = cover(&mut covered, size, placed)?;
            if row < header_rows {
                header_rows = header_rows.max(row + row_span);
            }
            out.push(Cell {
                row_span: row_span as i64,
                col_span: col_span as i64,
                content: std::mem::take(&mut placed.content),
                ..Cell::default()
            });
        }
        let part = if row < header_rows {
            &mut head
        } else {
            &mut body
        };
        let row = Row {
            cells: Kept::into_inner(out),
            ..Row::default()
        };
        push(part, row)?;
    }
    Ok(Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default(); size.columns].into(),
        head: TableHead {
            rows: Kept::into_inner(head),
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: Kept::into_inner(body),
            ..TableBody::default()
        }],
        ..Table::default()
    })))
}

fn is_covered(covered: &[bool], size: Size, row: usize, column: usize) -> bool {
    covered
        .get(row * size.columns + column)
        .is_none_or(|&covered| covered)
}

fn cover(covered: &mut [bool], size: Size, cell: &Placed) -> Result<(usize, usize), Failure> {
    const UNITS_PER_PLACE: u64 = 40;
    let area = Size {
        rows: cell.row_span.clamp(1, size.rows),
        columns: cell.col_span.clamp(1, size.columns),
    };
    if area.places() > 1 {
        check_fuel(area.places() as u64 * UNITS_PER_PLACE)?;
    }
    let columns = cell.column
        ..size
            .columns
            .min(cell.column.saturating_add(cell.col_span.max(1)));
    let col_span = columns
        .take_while(|&column| !is_covered(covered, size, cell.row, column))
        .count();
    let rows = cell.row..size.rows.min(cell.row.saturating_add(cell.row_span.max(1)));
    let row_span = rows
        .take_while(|&row| {
            (cell.column..cell.column + col_span)
                .all(|column| !is_covered(covered, size, row, column))
        })
        .count();
    for row in cell.row..cell.row + row_span {
        let start = row * size.columns + cell.column;
        if let Some(places) = covered.get_mut(start..start + col_span) {
            places.fill(true);
        }
    }
    Ok((row_span, col_span))
}
