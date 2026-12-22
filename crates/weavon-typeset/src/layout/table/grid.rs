//! The structure elements of a table.

use super::*;

/// The element of a cell that an earlier column band shows in full. A later
/// band repeats the cell as decoration.
pub(super) const REPEATED: usize = DOCUMENT;

impl Layout<'_, '_> {
    /// Makes the `/TR` element of each row in `flows` and the elements of its
    /// cells, and returns the cell elements of each row. PDF/UA-1 needs the
    /// same number of columns in each row, so empty cells fill the columns
    /// that no cell covers. A row in which each column belongs to a cell from
    /// an earlier row has no cell of its own and gets no element.
    pub(super) fn table_elems(
        &mut self,
        flows: &[(Vec<CellFlow>, Vec<SpannedGap>)],
        columns: usize,
    ) -> Vec<Vec<usize>> {
        let covered: Vec<bool> = flows
            .iter()
            .map(|(cells, gaps)| {
                let width: usize = gaps.iter().map(|gap| gap.col_span).sum();
                cells.is_empty() && width == columns
            })
            .collect();
        let mut rows = Vec::with_capacity(flows.len());
        for (index, (cells, gaps)) in flows.iter().enumerate() {
            if covered.get(index) == Some(&true) {
                rows.push(Vec::new());
                continue;
            }
            let row = self.tags.create("TR", self.tags.top());
            let mut taken: Vec<(usize, usize, Option<&CellFlow>)> = cells
                .iter()
                .map(|cell| (cell.col, cell.col_span, Some(cell)))
                .chain(gaps.iter().map(|gap| (gap.col, gap.col_span, None)))
                .collect();
            taken.sort_cold_by_key(|(col, ..)| *col);
            let mut elems = Vec::with_capacity(cells.len());
            let mut next = 0;
            for (col, span, cell) in taken {
                self.empty_cell(row, col.saturating_sub(next));
                next = next.max(col + span);
                if let Some(cell) = cell {
                    let tag = if cell.header.is_some() { "TH" } else { "TD" };
                    let below = covered.iter().skip(index + 1).take(cell.row_span - 1);
                    let rows = cell.row_span - below.filter(|covered| **covered).count();
                    elems.push(self.cell_elem(row, tag, cell.header, span, rows));
                }
            }
            self.empty_cell(row, columns.saturating_sub(next));
            rows.push(elems);
        }
        rows
    }

    fn empty_cell(&mut self, row: usize, columns: usize) {
        if columns > 0 {
            self.cell_elem(row, "TD", None, columns, 1);
        }
    }

    fn cell_elem(
        &mut self,
        row: usize,
        tag: &'static str,
        scope: Option<HeaderScope>,
        columns: usize,
        rows: usize,
    ) -> usize {
        let elem = self.tags.create(tag, row);
        if scope.is_some() || columns > 1 || rows > 1 {
            let place = Attributes::Cell {
                scope,
                columns,
                rows,
            };
            self.tags.set_attributes(elem, place);
        }
        elem
    }
}
