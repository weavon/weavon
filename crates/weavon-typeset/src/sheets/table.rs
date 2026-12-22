use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use weavon_core::Context;
use weavon_scene::{CellPos, CellRange, GridIndex, Span};

use super::track::{Bands, Track};
use crate::PdfResult as Result;

/// The rows and the columns that one table of the PDF file has. Each row has
/// the same columns, as ISO 14289-1 needs.
#[derive(Default)]
pub(super) struct Table {
    pub(super) rows: Indexes,
    pub(super) cols: Indexes,
}

#[derive(Default)]
pub(super) struct Indexes(Vec<Range<u32>>);

impl Indexes {
    fn of_pages(axis: &Axis, pages: impl Iterator<Item = (u64, Range<u32>)>) -> Self {
        let mut out = Self::default();
        let bands = pages.filter_map(|(page, used)| Some((axis.pages.get(page)?, used)));
        for (index, (band, used)) in bands.enumerate() {
            if index == 0
                && band.titles > 0.0
                && let Some(titles) = axis.titles
            {
                out.add(titles, titles.between(0.0, titles.total()));
            }
            let range = axis.track.between(band.from, band.to);
            let range = range.start.max(used.start)..range.end.min(used.end);
            if !range.is_empty() {
                out.add(axis.track, range);
            }
        }
        out
    }

    fn add(&mut self, track: &Track, range: Range<u32>) {
        for shown in track.shown_runs(range) {
            let after = self.0.last().map_or(0, |last| last.end);
            if shown.end > after {
                self.0.push(shown.start.max(after)..shown.end);
            }
        }
    }

    fn within<I: GridIndex>(&self, span: Span<I>) -> impl Iterator<Item = Range<u32>> {
        let (first, end) = (span.first().get(), span.last().get() + 1);
        let from = self.0.partition_point(|range| range.end <= first);
        let ranges = self.0.iter().skip(from);
        ranges
            .take_while(move |range| range.start < end)
            .map(move |range| range.start.max(first)..range.end.min(end))
    }

    pub(super) fn count<I: GridIndex>(&self, span: Span<I>) -> u32 {
        self.within(span).map(|range| range.end - range.start).sum()
    }

    pub(super) fn first<I: GridIndex>(&self, span: Span<I>) -> Option<u32> {
        Some(self.within(span).next()?.start)
    }

    pub(super) fn contains(&self, index: u32) -> bool {
        let next = self.0.partition_point(|range| range.end <= index);
        self.0.get(next).is_some_and(|range| range.start <= index)
    }

    fn len(&self) -> u32 {
        self.0.iter().map(|range| range.end - range.start).sum()
    }

    fn remove_sorted(&mut self, holes: &[Range<u32>]) {
        let mut out = Vec::with_capacity(self.0.len() + holes.len());
        for range in &self.0 {
            let mut start = range.start;
            let from = holes.partition_point(|hole| hole.end <= start);
            for hole in holes.iter().skip(from) {
                if hole.start >= range.end {
                    break;
                }
                if hole.start > start {
                    out.push(start..hole.start);
                }
                start = hole.end;
            }
            if start < range.end {
                out.push(start..range.end);
            }
        }
        self.0 = out;
    }
}

impl Table {
    fn without_covered_rows(mut self, merges: &[CellRange]) -> Self {
        let mut changes: Vec<(u32, i64)> = Vec::new();
        for merge in merges {
            let Some(first) = self.rows.first(merge.rows) else {
                continue;
            };
            let columns = i64::from(self.cols.count(merge.cols));
            let last = merge.rows.last().get();
            if columns > 0 && first < last {
                changes.extend([(first + 1, columns), (last + 1, -columns)]);
            }
        }
        changes.sort_unstable();
        let all = i64::from(self.cols.len());
        let mut holes: Vec<Range<u32>> = Vec::new();
        let (mut covered, mut start) = (0, 0);
        for (row, columns) in changes {
            if covered == all && row > start {
                holes.push(start..row);
            }
            covered += columns;
            start = row;
        }
        self.rows.remove_sorted(&holes);
        self
    }

    pub(super) fn first_cell(&self, merge: &CellRange) -> Option<(u32, u32)> {
        Some((self.rows.first(merge.rows)?, self.cols.first(merge.cols)?))
    }
}

/// The smallest range that holds both ranges.
pub(super) fn joined(a: CellRange, b: CellRange) -> CellRange {
    let first = CellPos::new(
        a.rows.first().min(b.rows.first()),
        a.cols.first().min(b.cols.first()),
    );
    let last = CellPos::new(
        a.rows.last().max(b.rows.last()),
        a.cols.last().max(b.cols.last()),
    );
    CellRange::new(first, last)
}

pub(super) struct Axis<'a> {
    pub(super) track: &'a Track,
    pub(super) titles: Option<&'a Track>,
    pub(super) pages: &'a Bands,
}

impl Axis<'_> {
    /// The part of `used`, a range of the other axis, that a table needs. A
    /// title row can have a cell in each column, and a title column in each row.
    fn used_by_other<I: GridIndex>(&self, used: Span<I>) -> Range<u32> {
        match self.titles {
            Some(_) => 0..u32::MAX,
            None => used.first().get()..used.last().get() + 1,
        }
    }
}

/// The pages side by side that show the same rows.
struct PageRow {
    row: u64,
    cols: Vec<u64>,
    used: CellRange,
}

pub(super) fn tables_of_equal_columns(
    context: &Context,
    places: &BTreeMap<(u64, u64), CellRange>,
    rows: &Axis,
    cols: &Axis,
    merges: &[CellRange],
) -> Result<(Vec<Table>, HashMap<u64, usize>)> {
    let mut pages: Vec<PageRow> = Vec::new();
    for (&(row, col), &used) in places {
        match pages.last_mut() {
            Some(page) if page.row == row => {
                page.cols.push(col);
                page.used = joined(page.used, used);
            }
            _ => pages.push(PageRow {
                row,
                cols: vec![col],
                used,
            }),
        }
    }
    let mut table_of = HashMap::with_capacity(pages.len());
    let mut tables = Vec::new();
    for group in pages.chunk_by(|a, b| a.cols == b.cols) {
        context.check_deadline()?;
        let Some(first) = group.first() else {
            continue;
        };
        table_of.extend(group.iter().map(|page| (page.row, tables.len())));
        let used = group
            .iter()
            .fold(first.used, |all, page| joined(all, page.used));
        let row_pages = group
            .iter()
            .map(|page| (page.row, cols.used_by_other(page.used.rows)));
        let used_cols = rows.used_by_other(used.cols);
        let col_pages = first.cols.iter();
        let table = Table {
            rows: Indexes::of_pages(rows, row_pages),
            cols: Indexes::of_pages(cols, col_pages.map(|page| (*page, used_cols.clone()))),
        };
        tables.push(table.without_covered_rows(merges));
    }
    Ok((tables, table_of))
}
