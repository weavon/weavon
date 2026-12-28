//! The rows of a table. The end mark of each row has the borders of the
//! cells of the row.

use weavon_ast::Block;
use weavon_plugin_kit::work::{Kept, append, check_fuel, for_each, push};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::Budget;
use crate::bytes::u16_at;
use crate::grid::{self, Edges, Placed, Size};

use super::sprm::{Sprm, code};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum VerticalMerge {
    #[default]
    None,
    First,
    Continued,
}

#[derive(Debug, Clone, Copy, Default)]
struct CellFormat {
    is_merged_into_previous: bool,
    vertical: VerticalMerge,
}

impl VerticalMerge {
    fn new(value: u16) -> Self {
        match value {
            1 => VerticalMerge::Continued,
            3 => VerticalMerge::First,
            _ => VerticalMerge::None,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct RowFormat {
    is_header: bool,
    has_first_row: bool,
    edges: Vec<i32>,
    cells: Vec<CellFormat>,
}

impl RowFormat {
    pub(super) fn apply(&mut self, sprm: Sprm<'_>) {
        const FIRST_ROW: u16 = 1 << 5;
        match sprm.code {
            code::HEADER_ROW => self.is_header = sprm.u8() != 0,
            code::TABLE_LOOK => {
                let look = u16_at(sprm.operand, 2).unwrap_or_default();
                self.has_first_row = look & FIRST_ROW != 0;
            }
            code::TABLE_DEFINITION if proceed(0) => self.define(sprm.operand),
            code::MERGE_CELLS | code::SPLIT_CELLS if proceed(0) => {
                let [first, end] = sprm.u16().to_le_bytes();
                let cells = self.cells.get_mut(first.into()..end.into());
                for (number, cell) in cells.unwrap_or_default().iter_mut().enumerate() {
                    cell.is_merged_into_previous = sprm.code == code::MERGE_CELLS && number > 0;
                }
            }
            code::VERTICAL_MERGE => {
                if let &[cell, merge] = sprm.operand
                    && let Some(cell) = self.cells.get_mut(usize::from(cell))
                {
                    cell.vertical = VerticalMerge::new(merge.into());
                }
            }
            _ => {}
        }
    }

    /// Reads a `TDefTableOperand`.
    fn define(&mut self, operand: &[u8]) {
        const CELL: usize = 20;
        const HORIZONTAL_CONTINUED: u16 = 1;
        let Some((&count, rest)) = operand.split_first() else {
            return;
        };
        let count = usize::from(count);
        let (edges, cells) = rest
            .split_at_checked((count + 1) * 2)
            .unwrap_or((rest, &[]));
        let edges = edges.as_chunks().0.iter();
        self.edges = edges.map(|&edge| i16::from_le_bytes(edge).into()).collect();
        let formats = cells.chunks(CELL).map(|cell| {
            let flags = u16_at(cell, 0).unwrap_or_default();
            CellFormat {
                is_merged_into_previous: flags & 0b11 == HORIZONTAL_CONTINUED,
                vertical: VerticalMerge::new(flags >> 5 & 0b11),
            }
        });
        self.cells = formats.take(count).collect();
        self.cells.resize(count, CellFormat::default());
    }

    pub(super) fn len(&self) -> usize {
        self.cells.len()
    }
}

#[derive(Debug)]
pub(super) struct Row {
    pub(super) format: RowFormat,
    pub(super) cells: Kept<Vec<Vec<Block>>>,
}

struct BorderedCell {
    row: usize,
    left: i32,
    right: i32,
    vertical: VerticalMerge,
    content: Vec<Block>,
}

pub(super) fn table(rows: Kept<Vec<Row>>, budget: &mut Budget) -> Result<Block, Failure> {
    /// One point, in units of 1/1440 inch.
    const EDGE_TOLERANCE: i32 = 20;
    let row_count = rows.len();
    let header_rows = header_rows(&rows);
    let mut cells = Kept::<Vec<_>>::default();
    let rows = Kept::into_inner(rows).into_iter().enumerate();
    for_each(rows, |(number, row)| {
        bordered_cells(number, row, &mut cells)
    })?;
    let edges = cells.iter().flat_map(|cell| [cell.left, cell.right]);
    let edges = Edges::new(edges, EDGE_TOLERANCE)?;
    let size = Size {
        rows: row_count,
        columns: edges.tracks(),
    };
    let mut placed: Kept<Vec<Placed>> = Kept::default();
    let mut merge_starts: Vec<Option<usize>> = vec![None; size.columns];
    for_each(Kept::into_inner(cells), |cell| {
        check_fuel(0)?;
        let column = edges.index(cell.left);
        let Some(above) = merge_starts.get_mut(column) else {
            return Ok(());
        };
        if cell.vertical == VerticalMerge::Continued
            && let Some(first) = above.and_then(|above| placed.get_mut(above))
            && first.row + first.row_span == cell.row
        {
            first.row_span += 1;
            return Ok(());
        }
        *above = (cell.vertical != VerticalMerge::None).then_some(placed.len());
        let cell = Placed {
            row: cell.row,
            column,
            row_span: 1,
            col_span: edges.index(cell.right).saturating_sub(column),
            content: cell.content,
        };
        push(&mut placed, cell)
    })?;
    grid::table(size, header_rows, placed, budget)
}

fn header_rows(rows: &[Row]) -> usize {
    let repeated = fueled(rows).take_while(|row| row.format.is_header).count();
    let has_first_row = rows.first().is_some_and(|row| row.format.has_first_row);
    repeated.max(usize::from(has_first_row))
}

fn bordered_cells(number: usize, row: Row, cells: &mut Vec<BorderedCell>) -> Result<(), Failure> {
    const DEFAULT_WIDTH: i32 = 1440;
    let row_start = cells.len();
    let mut left = row.format.edges.first().copied().unwrap_or_default();
    let contents = Kept::into_inner(row.cells).into_iter().enumerate();
    for_each(contents, |(index, content)| {
        check_fuel(0)?;
        let right = row.format.edges.get(index + 1).copied();
        let right = right.unwrap_or(left + DEFAULT_WIDTH).max(left);
        let format = row.format.cells.get(index).copied().unwrap_or_default();
        let previous = cells.get_mut(row_start..).and_then(<[_]>::last_mut);
        match previous {
            Some(previous) if format.is_merged_into_previous => {
                previous.right = right;
                append(&mut previous.content, content)?;
            }
            _ => {
                let cell = BorderedCell {
                    row: number,
                    left,
                    right,
                    vertical: format.vertical,
                    content,
                };
                push(cells, cell)?;
            }
        }
        left = right;
        Ok(())
    })
}
