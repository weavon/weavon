use crate::coerce::to_bool;
use crate::eval::{Eval, Stop};
use crate::grid::Grid;
use crate::operand::{Args, Operand, View};
use crate::value::{ExcelError, Value};

fn fails<T>(error: ExcelError) -> Eval<T> {
    Err(Stop::Error(error))
}

/// An array as lines to select from. A line is a row, or a column when the
/// function works by column.
struct Lines<'v> {
    view: &'v View<'v>,
    by_row: bool,
}

impl Lines<'_> {
    fn count(&self) -> u32 {
        if self.by_row {
            self.view.rows()
        } else {
            self.view.cols()
        }
    }

    fn width(&self) -> u32 {
        if self.by_row {
            self.view.cols()
        } else {
            self.view.rows()
        }
    }

    fn at(&self, line: u32, offset: u32) -> Eval<&Value> {
        if self.by_row {
            self.view.at(line, offset)
        } else {
            self.view.at(offset, line)
        }
    }

    /// Makes an array from the lines with these numbers.
    fn select(&self, args: &Args<'_, '_>, chosen: &[u32]) -> Eval<Operand> {
        if chosen.is_empty() {
            return fails(ExcelError::Calc);
        }
        let count = chosen.len() as u32;
        let (rows, cols) = if self.by_row {
            (count, self.width())
        } else {
            (self.width(), count)
        };
        let cells = args.env.collect_cells(rows, cols, |row, col| {
            let (line, offset) = if self.by_row { (row, col) } else { (col, row) };
            Ok(self.at(chosen[line as usize], offset)?.clone())
        })?;
        Ok(Grid::new(rows, cols, cells, Vec::new()).into())
    }
}

pub(crate) fn filter(args: &Args<'_, '_>) -> Eval<Operand> {
    let (view, include) = (args.view(0)?, args.view(1)?);
    let by_row = include.cols() == 1 && include.rows() == view.rows();
    if !by_row && (include.rows() != 1 || include.cols() != view.cols()) {
        return fails(ExcelError::Value);
    }
    let lines = Lines {
        view: &view,
        by_row,
    };
    let mark = |line: u32| -> Eval<bool> {
        let value = if by_row {
            include.at(line, 0)
        } else {
            include.at(0, line)
        };
        Ok(to_bool(value?)?)
    };
    let stored = if by_row {
        include.stored_rows()
    } else {
        include.cols()
    };
    args.env.spend(u64::from(stored))?;
    let mut chosen = Vec::new();
    for line in 0..stored {
        if mark(line)? {
            chosen.push(line);
        }
    }
    if stored < lines.count() && mark(stored)? {
        args.env.reserve(lines.count(), 1)?;
        chosen.extend(stored..lines.count());
    }
    if chosen.is_empty() && args.given(2) {
        return Ok(args.operand(2).clone());
    }
    lines.select(args, &chosen)
}
