use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use weavon_core::Context;
use weavon_scene::{CellRange, GridIndex, Span};

use super::track::{Band, Bands, Track};
use crate::PdfResult as Result;

/// The rows and the columns that one table of the PDF file has. Each row has
/// the same columns, as ISO 14289-1 needs.
#[derive(Default)]
pub(super) struct Table {
    pub(super) rows: Indexes,
    pub(super) cols: Indexes,
}

/// Sorted ranges that do not overlap.
#[derive(Default)]
pub(super) struct Indexes(Vec<Range<u32>>);

impl Indexes {
    fn of_bands(track: &Track, titles: Option<&Track>, bands: impl Iterator<Item = Band>) -> Self {
        let mut out = Self::default();
        for (index, band) in bands.enumerate() {
            if index == 0
                && band.titles > 0.0
                && let Some(titles) = titles
            {
                out.add(titles, titles.between(0.0, titles.total()));
            }
            out.add(track, track.between(band.from, band.to));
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

    /// Removes the sorted ranges `holes`.
    fn remove(&mut self, holes: &[Range<u32>]) {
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
    /// Removes each row that has no cell of its own, because merged cells
    /// from the rows above cover all its columns.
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
        self.rows.remove(&holes);
        self
    }

    /// The first cell of `merge` that the table has.
    pub(super) fn first_cell(&self, merge: &CellRange) -> Option<(u32, u32)> {
        Some((self.rows.first(merge.rows)?, self.cols.first(merge.cols)?))
    }
}

/// The parts of one axis: the track, its title track and its pages.
pub(super) type Axis<'a> = (&'a Track, Option<&'a Track>, &'a Bands);

/// Divides the printed pages into tables. Row bands that follow each other and
/// print the same column bands are one table. The map gives the table of each
/// row band.
pub(super) fn tables(
    context: &Context,
    places: &BTreeSet<(u64, u64)>,
    rows: Axis,
    cols: Axis,
    merges: &[CellRange],
) -> Result<(Vec<Table>, HashMap<u64, usize>)> {
    let mut pages: Vec<(u64, Vec<u64>)> = Vec::new();
    for &(row, col) in places {
        match pages.last_mut() {
            Some((last, cols)) if *last == row => cols.push(col),
            _ => pages.push((row, vec![col])),
        }
    }
    let indexes = |(track, titles, bands): Axis, at: &mut dyn Iterator<Item = u64>| {
        Indexes::of_bands(track, titles, at.filter_map(|at| bands.get(at)))
    };
    let mut table_of = HashMap::with_capacity(pages.len());
    let mut tables = Vec::new();
    for group in pages.chunk_by(|a, b| a.1 == b.1) {
        context.check_deadline()?;
        let Some((_, col_bands)) = group.first() else {
            continue;
        };
        table_of.extend(group.iter().map(|(row, _)| (*row, tables.len())));
        let table = Table {
            rows: indexes(rows, &mut group.iter().map(|(row, _)| *row)),
            cols: indexes(cols, &mut col_bands.iter().copied()),
        };
        tables.push(table.without_covered_rows(merges));
    }
    Ok((tables, table_of))
}
