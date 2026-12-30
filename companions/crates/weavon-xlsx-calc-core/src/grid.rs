use crate::value::{ExcelError, Value};

/// A rectangular array. Each row after the stored ones equals the `tail` row, so
/// an operation on a whole column costs only its used part and stays exact.
#[derive(Clone, Debug)]
pub(crate) struct Grid {
    rows: u32,
    cols: u32,
    stored: u32,
    cells: Vec<Value>,
    tail: Vec<Value>,
}

impl Grid {
    /// Makes an array from its stored cells in row order, and the row that all
    /// later rows repeat. `tail` is empty when each row is stored.
    pub(crate) fn new(rows: u32, cols: u32, cells: Vec<Value>, tail: Vec<Value>) -> Self {
        let stored = (cells.len() / cols.max(1) as usize) as u32;
        Self {
            rows,
            cols,
            stored,
            cells,
            tail,
        }
    }

    /// Returns `None` when the rows are empty or do not have the same length.
    pub(crate) fn from_rows(rows: Vec<Vec<Value>>) -> Option<Self> {
        let cols = rows.first()?.len();
        if cols == 0 || rows.iter().any(|row| row.len() != cols) {
            return None;
        }
        let height = rows.len() as u32;
        let cells = rows.into_iter().flatten().collect();
        Some(Self::new(height, cols as u32, cells, Vec::new()))
    }

    pub(crate) fn column(values: Vec<Value>) -> Self {
        Self::new(values.len() as u32, 1, values, Vec::new())
    }

    pub(crate) fn rows(&self) -> u32 {
        self.rows
    }

    pub(crate) fn cols(&self) -> u32 {
        self.cols
    }

    /// The number of rows before the repeated ones.
    pub(crate) fn stored_rows(&self) -> u32 {
        self.stored
    }

    pub(crate) fn at(&self, row: u32, col: u32) -> &Value {
        const OUTSIDE: Value = Value::Error(ExcelError::Na);
        if row >= self.rows || col >= self.cols {
            return &OUTSIDE;
        }
        if row >= self.stored {
            return self.tail.get(col as usize).unwrap_or(&Value::Empty);
        }
        let index = row as usize * self.cols as usize + col as usize;
        self.cells.get(index).unwrap_or(&OUTSIDE)
    }

    /// Reads an element with the Excel rule for arrays of different sizes. One
    /// row or one column serves each row or column of the other array.
    pub(crate) fn broadcast(&self, row: u32, col: u32) -> &Value {
        let row = if self.rows == 1 { 0 } else { row };
        let col = if self.cols == 1 { 0 } else { col };
        self.at(row, col)
    }
}
