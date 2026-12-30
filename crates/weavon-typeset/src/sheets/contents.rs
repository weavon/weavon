use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::iter::Peekable;
use std::ops::Range;

use weavon_scene::{CellPos, CellRange, GridIndex, SheetCell, SheetSection, Span};

use super::cells;
use super::work::{LINE, TEXT};

pub(super) struct Contents<'a> {
    pub(super) sheet: &'a SheetSection,
    pub(super) texts: Vec<&'a SheetCell>,
    max_last_rows: Vec<u32>,
}

impl<'a> Contents<'a> {
    pub(super) fn new(sheet: &'a SheetSection) -> Self {
        let mut texts = Vec::new();
        for cell in sheet.grid.cells() {
            if cells::has_text(cell) {
                texts.push(cell);
            }
        }
        let merges = sheet.grid.merges();
        let mut max_last_rows = Vec::with_capacity(merges.len());
        let mut last = 0u32;
        for merge in merges {
            last = merge.rows.last().get().max(last);
            max_last_rows.push(last);
        }
        Self {
            sheet,
            texts,
            max_last_rows,
        }
    }

    pub(super) fn work(&self) -> usize {
        let sheet = self.sheet;
        let blank = sheet.grid.cells().len() - self.texts.len();
        let bands = sheet.rows.get().len() + sheet.columns.get().len();
        let texts = self.texts.iter().map(|cell| cells::text_work(cell));
        (TEXT * blank + LINE * bands).saturating_add(texts.sum())
    }

    pub(super) fn has_text(&self, pos: CellPos) -> bool {
        self.sheet.grid.cell(pos).is_some_and(cells::has_text)
    }

    fn near_merges(&self, rows: &Range<u32>) -> &'a [CellRange] {
        let merges = self.sheet.grid.merges();
        let from = self
            .max_last_rows
            .partition_point(|last| *last < rows.start);
        let to = merges.partition_point(|merge| merge.rows.first().get() < rows.end);
        merges.get(from..to).unwrap_or_default()
    }

    pub(super) fn merge_work(&self, rows: &Range<u32>) -> usize {
        self.near_merges(rows).len() / 16
    }

    pub(super) fn merges_in(&self, rows: Range<u32>) -> impl Iterator<Item = &'a CellRange> {
        let merges = self.near_merges(&rows).iter();
        merges.filter(move |merge| merge.rows.last().get() >= rows.start)
    }

    pub(super) fn merges_by_row(&self, rows: Range<u32>) -> MergesByRow<'a> {
        let waiting: Vec<_> = self.merges_in(rows).collect();
        MergesByRow {
            waiting: waiting.into_iter().peekable(),
            by_first_col: Vec::new(),
            by_last_row: BinaryHeap::new(),
        }
    }
}

pub(super) struct MergesByRow<'a> {
    waiting: Peekable<std::vec::IntoIter<&'a CellRange>>,
    /// The merges of the row, in the order of their first columns.
    by_first_col: Vec<&'a CellRange>,
    by_last_row: BinaryHeap<Reverse<(u32, u32)>>,
}

impl<'a> MergesByRow<'a> {
    pub(super) fn go_to(&mut self, row: u32) {
        while let Some(&Reverse((last, col))) = self.by_last_row.peek()
            && last < row
        {
            self.by_last_row.pop();
            if let Ok(at) = self.find(col) {
                self.by_first_col.remove(at);
            }
        }
        let starts = |merge: &&CellRange| merge.rows.first().get() <= row;
        while let Some(merge) = self.waiting.next_if(starts) {
            let (last, col) = (merge.rows.last().get(), merge.cols.first().get());
            if last >= row {
                self.by_last_row.push(Reverse((last, col)));
                let at = self.find(col);
                let old = at.map_or_else(|at| at..at, |at| at..at + 1);
                self.by_first_col.splice(old, [merge]);
            }
        }
    }

    fn find(&self, col: u32) -> Result<usize, usize> {
        self.by_first_col
            .binary_search_by_key(&col, |merge| merge.cols.first().get())
    }

    fn from(&self, col: u32) -> usize {
        self.find(col).unwrap_or_else(|at| at)
    }

    fn at(&self, col: u32) -> Option<&'a CellRange> {
        let (before, _) = self.by_first_col.split_at(self.from(col.saturating_add(1)));
        let merge = before.last()?;
        (merge.cols.last().get() >= col).then_some(*merge)
    }

    pub(super) fn covers(&self, col: u32) -> bool {
        self.at(col).is_some()
    }

    pub(super) fn in_cols(&self, cols: Range<u32>) -> Vec<(Range<u32>, &'a CellRange)> {
        let next = cols.start.saturating_add(1);
        let after = self.from(next)..self.from(cols.end.max(next));
        let after = self.by_first_col.get(after).unwrap_or_default();
        let mut out = Vec::with_capacity(after.len() + 1);
        let mut push = |merge: &'a CellRange| {
            let own = indexes_of(merge.cols);
            out.push((own.start.max(cols.start)..own.end.min(cols.end), merge));
        };
        if let Some(merge) = self.at(cols.start) {
            push(merge);
        }
        for &merge in after {
            push(merge);
        }
        out
    }
}

pub(super) fn indexes_of<I: GridIndex>(span: Span<I>) -> Range<u32> {
    span.first().get()..span.last().get() + 1
}

/// The cells of each row in `rows` that has cells. `cells` must have row order.
pub(super) fn by_row<C: Borrow<SheetCell>>(
    cells: &[C],
    rows: Range<u32>,
) -> impl Iterator<Item = (u32, &[C])> {
    let row_of = |cell: &C| cell.borrow().pos.row.get();
    let from = cells.partition_point(|cell| row_of(cell) < rows.start);
    let mut rest = cells.get(from..).unwrap_or_default();
    std::iter::from_fn(move || {
        let row = rest.first().map(row_of).filter(|row| *row < rows.end)?;
        let (cells, after) = rest.split_at(rest.partition_point(|cell| row_of(cell) <= row));
        rest = after;
        Some((row, cells))
    })
}

pub(super) fn in_cols<'c, C: Borrow<SheetCell>>(row: &'c [C], cols: &Range<u32>) -> &'c [C] {
    let before = |end: u32| row.partition_point(|cell| cell.borrow().pos.col.get() < end);
    row.get(before(cols.start)..before(cols.end))
        .unwrap_or_default()
}
