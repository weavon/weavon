use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::Context;
use weavon_scene::{CellPos, CellRange, GridIndex as _};

use super::contents::{Contents, by_row, indexes_of};
use super::track::{Bands, Track};
use super::work::Work;
use crate::PdfResult as Result;

/// The rows and the columns that one table of the PDF file has. Each row has
/// the same columns, as ISO 14289-1 needs.
#[derive(Default)]
pub(super) struct Table {
    pub(super) rows: Indexes,
    pub(super) cols: Indexes,
}

#[derive(Default)]
pub(super) struct Indexes(pub(super) Vec<Range<u32>>);

impl Indexes {
    fn of_pages(axis: &Axis, pages: &[(u64, Range<u32>)]) -> Self {
        let mut out = Self::default();
        let mut first = true;
        for (page, used) in pages {
            let Some(band) = axis.pages.get(*page) else {
                continue;
            };
            if first
                && band.titles > 0.0
                && let Some(titles) = axis.titles
            {
                out.add(titles, titles.between(0.0, titles.total()));
            }
            first = false;
            let range = axis.track.between(band.from, band.to);
            let range = range.start.max(used.start)..range.end.min(used.end);
            if !range.is_empty() {
                out.add(axis.track, range);
            }
        }
        out
    }

    pub(super) fn add(&mut self, track: &Track, range: Range<u32>) {
        for shown in track.shown_runs(range) {
            let after = self.0.last().map_or(0, |last| last.end);
            if shown.end > after {
                self.0.push(shown.start.max(after)..shown.end);
            }
        }
    }

    pub(super) fn bounds(&self) -> Range<u32> {
        let first = self.0.first().map_or(0, |range| range.start);
        first..self.0.last().map_or(0, |range| range.end)
    }

    fn within(&self, all: &Range<u32>) -> impl Iterator<Item = Range<u32>> {
        let (first, end) = (all.start, all.end);
        let from = self.0.partition_point(|range| range.end <= first);
        let ranges = self.0.iter().skip(from);
        ranges
            .take_while(move |range| range.start < end)
            .map(move |range| range.start.max(first)..range.end.min(end))
    }

    pub(super) fn each(&self, all: &Range<u32>) -> impl Iterator<Item = u32> {
        self.within(all).flatten()
    }

    pub(super) fn count(&self, all: &Range<u32>) -> u32 {
        self.within(all).map(|range| range.end - range.start).sum()
    }

    pub(super) fn first(&self, all: &Range<u32>) -> Option<u32> {
        Some(self.within(all).next()?.start)
    }

    pub(super) fn trim(&self, all: &Range<u32>) -> Option<Range<u32>> {
        let first = self.first(all)?;
        let next = self.0.partition_point(|range| range.start < all.end);
        let last = self.0.get(next.checked_sub(1)?)?;
        Some(first..last.end.min(all.end))
    }

    pub(super) fn contains(&self, index: u32) -> bool {
        let next = self.0.partition_point(|range| range.end <= index);
        self.0.get(next).is_some_and(|range| range.start <= index)
    }

    pub(super) fn len(&self) -> u32 {
        self.0.iter().map(|range| range.end - range.start).sum()
    }

    fn of_sorted(indexes: impl IntoIterator<Item = u32>) -> Self {
        let mut out: Vec<Range<u32>> = Vec::new();
        for index in indexes {
            match out.last_mut() {
                Some(last) if last.end >= index => last.end = index + 1,
                _ => out.push(index..index + 1),
            }
        }
        Self(out)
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
    fn without_blank_rows(mut self, contents: &Contents) -> Self {
        let mut rows = Vec::new();
        for span in &self.rows.0 {
            for (row, cells) in by_row(&contents.texts, span.clone()) {
                if cells
                    .iter()
                    .any(|cell| self.cols.contains(cell.pos.col.get()))
                {
                    rows.push(row);
                }
            }
        }
        for merge in contents.merges_in(self.rows.bounds()) {
            if contents.has_text(merge.first())
                && self.cols.first(&indexes_of(merge.cols)).is_some()
                && let Some(first) = self.rows.first(&indexes_of(merge.rows))
            {
                rows.push(first);
            }
        }
        rows.sort_cold();
        self.rows = Indexes::of_sorted(rows);
        self
    }

    fn without_covered_rows(mut self, contents: &Contents) -> Self {
        let mut changes: Vec<(u32, i64)> = Vec::new();
        for merge in contents.merges_in(self.rows.bounds()) {
            let Some(first) = self.rows.first(&indexes_of(merge.rows)) else {
                continue;
            };
            let columns = i64::from(self.cols.count(&indexes_of(merge.cols)));
            let last = merge.rows.last().get();
            if columns > 0 && first < last {
                changes.extend([(first + 1, columns), (last + 1, -columns)]);
            }
        }
        changes.sort_cold();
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

    pub(super) fn columns_and_rows(&self, merge: &CellRange) -> (u32, u32) {
        let cols = self.cols.count(&indexes_of(merge.cols));
        (cols, self.rows.count(&indexes_of(merge.rows)))
    }

    pub(super) fn first_cell(&self, merge: &CellRange) -> Option<(u32, u32)> {
        let row = self.rows.first(&indexes_of(merge.rows))?;
        Some((row, self.cols.first(&indexes_of(merge.cols))?))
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
    fn used_by_other(&self, used: Range<u32>) -> Range<u32> {
        match self.titles {
            Some(_) => 0..u32::MAX,
            None => used,
        }
    }
}

/// The pages side by side that show the same rows.
struct PageRow {
    row: u64,
    cols: Vec<u64>,
    used: CellRange,
}

pub(super) type SheetTables = (Vec<Table>, Vec<(u64, usize)>);

pub(super) fn tables_of_equal_columns(
    context: &Context,
    places: &[((u64, u64), CellRange)],
    rows: &Axis,
    cols: &Axis,
    contents: &Contents,
    work: &mut Work,
) -> Result<SheetTables> {
    let mut pages: Vec<PageRow> = Vec::new();
    for &((row, col), used) in places {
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
    let mut table_of = Vec::with_capacity(pages.len());
    let mut tables = Vec::new();
    for group in pages.chunk_by(|a, b| a.cols == b.cols) {
        let Some(first) = group.first() else {
            continue;
        };
        table_of.extend(group.iter().map(|page| (page.row, tables.len())));
        let used = group
            .iter()
            .fold(first.used, |all, page| joined(all, page.used));
        let row_pages: Vec<_> = group
            .iter()
            .map(|page| (page.row, cols.used_by_other(indexes_of(page.used.rows))))
            .collect();
        let used_cols = rows.used_by_other(indexes_of(used.cols));
        let col_pages: Vec<_> = first
            .cols
            .iter()
            .map(|page| (*page, used_cols.clone()))
            .collect();
        let table = Table {
            rows: Indexes::of_pages(rows, &row_pages),
            cols: Indexes::of_pages(cols, &col_pages),
        };
        let all = table.rows.bounds();
        let texts = table.rows.0.iter().map(|rows| {
            let before = |row: u32| {
                let texts = &contents.texts;
                texts.partition_point(|cell| cell.pos.row.get() < row)
            };
            before(rows.end) - before(rows.start)
        });
        let units = group.len() + texts.sum::<usize>() + contents.merge_work(&all);
        work.charge(context, units)?;
        let table = table.without_blank_rows(contents);
        tables.push(table.without_covered_rows(contents));
    }
    Ok((tables, table_of))
}
