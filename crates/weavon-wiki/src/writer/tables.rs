//! The table grid of the dialects that write one line per table row.

use crate::gather::Put as _;
use weavon_ast::{Cell, Row, Table};

use super::Writer;
use crate::CrateResult as Result;
use crate::cell_error;

/// Returns the rows that Pandoc writes, and tells whether the first one is a
/// heading. Pandoc writes no row for a first head row without blocks, and
/// writes the head rows after the first one as body rows.
pub(super) fn table_rows(table: &Table) -> (bool, Vec<&Row>) {
    let heading = (table.head.rows.first())
        .filter(|_| !table.col_specs.is_empty())
        .is_some_and(|row| row.cells.iter().any(|cell| !cell.content.is_empty()));
    let head = table.head.rows.get(usize::from(!heading)..);
    let mut rows = Vec::new();
    rows.extend(head.unwrap_or_default());
    for body in &table.bodies {
        rows.extend(&body.head);
        rows.extend(&body.body);
    }
    rows.extend(&table.foot.rows);
    (heading, rows)
}

/// Renders the cells of `rows` and puts them in a grid of `width` columns.
/// The other places of a span and the places without a cell get the default.
#[inline(never)]
pub(super) fn expand<'w, T: Default>(
    writer: &mut Writer<'w>,
    rows: &[&Row],
    width: usize,
    render: &mut dyn FnMut(&mut Writer<'w>, &Cell) -> Result<T>,
) -> Result<Vec<Vec<T>>> {
    for row in rows {
        writer.charge_spans(row)?;
    }
    let mut next_free_row = vec![0; width];
    let mut grid = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let mut cells = Vec::new();
        for cell in &row.cells {
            while next_free_row
                .get(cells.len())
                .is_some_and(|&end| end > index)
            {
                cells.push(T::default());
            }
            let column = cells.len();
            if column >= width {
                break;
            }
            cells.push(render(writer, cell)?);
            let end = column.saturating_add(span(cell.col_span)).min(width);
            next_free_row
                .get_mut(column..end)
                .unwrap_or_default()
                .fill(index.saturating_add(span(cell.row_span)));
            cells.resize_with(end, T::default);
        }
        writer.charge(width.saturating_sub(cells.len()))?;
        cells.resize_with(width, T::default);
        grid.put(cells);
    }
    Ok(grid)
}

pub(super) fn span(count: i64) -> usize {
    usize::try_from(count.max(1)).unwrap_or(usize::MAX)
}

impl Writer<'_> {
    pub(super) fn charge(&mut self, cells: usize) -> Result<()> {
        self.cells_left = self.cells_left.checked_sub(cells).ok_or_else(cell_error)?;
        Ok(())
    }

    /// Takes the extra cells of spans from the cells that the document can have.
    pub(super) fn charge_spans(&mut self, row: &Row) -> Result<()> {
        for cell in &row.cells {
            let cells = span(cell.col_span).checked_mul(span(cell.row_span));
            self.charge(cells.ok_or_else(cell_error)? - 1)?;
        }
        Ok(())
    }
}
