//! The merged ranges of a sheet that share no cell.

use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

use super::{CellRange, ColIx, GridIndex as _};

const COLUMNS: usize = u128::BITS as usize;

/// Sorts the ranges by their first cell. Drops each range that covers a cell
/// of a range before it, and returns the number of these ranges.
pub(super) fn separate(mut merges: Vec<CellRange>) -> (Vec<CellRange>, usize) {
    merges.retain(|range| !range.is_one_cell());
    let all = merges.len();
    merges.sort_cold_by_key(|range| range.first());
    if let Some(&any) = merges.first() {
        let columns = merges.iter().map(|range| place(range.cols.last) + 1).max();
        let columns = columns.unwrap_or(0);
        let mut open = OpenRanges {
            ranges: vec![any; columns],
            starts: vec![0; columns.div_ceil(COLUMNS)],
        };
        merges.retain(|range| open.keep(*range));
    }
    let dropped = all - merges.len();
    (merges, dropped)
}

fn place(col: ColIx) -> usize {
    col.get() as usize
}

/// The kept ranges that can still cover a cell of a later range.
struct OpenRanges {
    /// The range that starts in each column that has a bit in `starts`.
    ranges: Vec<CellRange>,
    starts: Vec<u128>,
}

impl OpenRanges {
    /// Adds `range` and returns `true`, unless it covers a cell of an open
    /// range. The first row must not be above the first row of a range before.
    fn keep(&mut self, range: CellRange) -> bool {
        let last = place(range.cols.last);
        let mut mask = u128::MAX >> (COLUMNS - 1 - last % COLUMNS);
        'words: for word in (0..=last / COLUMNS).rev() {
            let starts = self.starts.at_mut(word);
            while let Some(bit) = (*starts & mask).checked_ilog2() {
                let open = self.ranges.at(word * COLUMNS + bit as usize);
                if open.cols.last < range.cols.first {
                    break 'words;
                }
                if open.rows.last >= range.rows.first {
                    return false;
                }
                *starts &= !(1 << bit);
            }
            mask = u128::MAX;
        }
        let first = place(range.cols.first);
        *self.ranges.at_mut(first) = range;
        *self.starts.at_mut(first / COLUMNS) |= 1 << (first % COLUMNS);
        true
    }
}
