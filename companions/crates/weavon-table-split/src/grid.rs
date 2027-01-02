//! The table that the crate returns.

use crate::geometry::Interval;

/// A byte range of the text of one input span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Piece {
    /// The index of the span in the input slice.
    pub span: usize,
    /// The first byte of the range.
    pub start: usize,
    /// The byte after the range.
    pub end: usize,
}

/// A cell that holds text. A grid position with no cell is empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// The index of the first column of the cell.
    pub column: usize,
    /// The number of columns that the cell covers, at least 1.
    pub col_span: usize,
    /// The words with one space between them, and a newline between lines.
    pub text: String,
    /// The input text of the cell, line by line and from left to right.
    pub pieces: Vec<Piece>,
}

/// One row of a [`TableGrid`].
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The vertical range of the text of the row.
    pub y: Interval,
    /// The position in the input of [`merge_fragments`] of the fragment that
    /// had the row. The spans of the pieces are relative to that fragment.
    ///
    /// [`merge_fragments`]: crate::merge_fragments::merge_fragments
    pub source: usize,
    /// The cells in increasing column order. Their spans must not overlap.
    pub cells: Vec<Cell>,
}

/// One column of a [`TableGrid`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// The column from border to border. A border is a drawn line, or the
    /// middle of the white space between two columns.
    pub frame: Interval,
    /// The range that the text covers, or `None` when the column is empty.
    /// Text that spans several columns does not count.
    pub ink: Option<Interval>,
}

/// A table with its rows, its columns and their positions on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct TableGrid {
    /// The horizontal range of the table.
    pub x: Interval,
    /// The vertical range of the table.
    pub y: Interval,
    /// The usual font size of the table.
    pub em: f32,
    /// The columns from left to right.
    pub columns: Vec<Column>,
    /// The rows from top to bottom.
    pub rows: Vec<Row>,
    /// The number of rows at the top that are column headings.
    pub header_rows: usize,
}

impl TableGrid {
    pub(crate) fn is_consistent(&self) -> bool {
        self.header_rows <= self.rows.len()
            && self.rows.iter().all(|row| {
                let mut next = 0;
                for cell in &row.cells {
                    if cell.column < next || cell.col_span == 0 {
                        return false;
                    }
                    let Some(end) = cell.column.checked_add(cell.col_span) else {
                        return false;
                    };
                    next = end;
                }
                next <= self.columns.len()
            })
    }

    /// The text of each grid position. A cell that spans several columns has
    /// its text in its first column.
    pub fn texts(&self) -> Vec<Vec<&str>> {
        let mut grid = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let mut texts = vec![""; self.columns.len()];
            for cell in &row.cells {
                if let Some(slot) = texts.get_mut(cell.column) {
                    *slot = &cell.text;
                }
            }
            grid.push(texts);
        }
        grid
    }
}
