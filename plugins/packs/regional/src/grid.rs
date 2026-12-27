use weavon_ast::{Block, Caption, Cell, ColSpec, Row, Table, TableBody, TableHead};
use weavon_plugin_kit::work::abandon;
use weavon_plugin_sdk::Failure;

use crate::Budget;
use crate::rules::{Place, Ruled};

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

impl Placed {
    pub(crate) fn new(place: Place, content: Vec<Block>) -> Self {
        Placed {
            row: place.row,
            column: place.column,
            row_span: place.row_span,
            col_span: place.col_span,
            content,
        }
    }
}

impl Size {
    pub(crate) fn of(table: &Ruled) -> Self {
        Size {
            rows: table.rows.len().saturating_sub(1),
            columns: table.columns.len().saturating_sub(1),
        }
    }

    pub(crate) fn places(self) -> usize {
        self.rows.saturating_mul(self.columns)
    }
}

pub(crate) fn table(
    size: Size,
    header_rows: usize,
    caption: Vec<Block>,
    mut cells: Vec<Placed>,
    budget: &mut Budget,
) -> Result<Block, Failure> {
    if let Err(failure) = budget.spend_cells(size.places()) {
        abandon((caption, cells));
        return Err(failure);
    }
    cells.retain(|cell| cell.row < size.rows && cell.column < size.columns);
    cells.sort_by_key(|cell| (cell.row, cell.column));
    let mut covered = vec![false; size.places()];
    let mut cells = cells.into_iter().peekable();
    let mut header_rows = header_rows.min(size.rows);
    let mut rows: Vec<Row> = Vec::with_capacity(size.rows);
    for row in 0..size.rows {
        let mut out = Vec::with_capacity(size.columns);
        for column in 0..size.columns {
            let mut placed = None;
            while let Some(cell) = cells.next_if(|cell| (cell.row, cell.column) == (row, column)) {
                placed.get_or_insert(cell);
            }
            if is_covered(&covered, size, row, column) {
                continue;
            }
            let Some(placed) = placed else {
                out.push(Cell::default());
                continue;
            };
            let (row_span, col_span) = cover(&mut covered, size, &placed);
            if row < header_rows {
                header_rows = header_rows.max(row + row_span);
            }
            out.push(Cell {
                row_span: row_span as i64,
                col_span: col_span as i64,
                content: placed.content,
                ..Cell::default()
            });
        }
        rows.push(Row {
            cells: out,
            ..Row::default()
        });
    }
    let body = rows.split_off(header_rows.min(rows.len()));
    Ok(Block::Table(Box::new(Table {
        caption: Caption {
            long: caption,
            ..Caption::default()
        },
        col_specs: vec![ColSpec::default(); size.columns],
        head: TableHead {
            rows,
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body,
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

fn cover(covered: &mut [bool], size: Size, cell: &Placed) -> (usize, usize) {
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
    (row_span, col_span)
}
