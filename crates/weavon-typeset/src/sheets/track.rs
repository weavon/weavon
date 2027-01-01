use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::Context;
use weavon_scene::{Breaks, GridIndex, Span};

use crate::PdfResult as Result;

const MIN_CELLS_FRACTION: f64 = 0.1;
const SLACK: f64 = 0.01;
const SAME_EDGE: f64 = 0.001;

#[derive(Debug)]
pub(super) struct Track {
    pub(super) first: u32,
    last: u32,
    runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Run {
    first: u32,
    at: f64,
    size: f64,
}

impl Run {
    fn start(&self, index: u32) -> f64 {
        self.at + f64::from(index - self.first) * self.size
    }
}

impl Track {
    #[cfg(test)]
    pub(super) fn new<I: GridIndex>(
        span: Span<I>,
        cuts: impl IntoIterator<Item = u32>,
        size: impl Fn(u32) -> f64,
    ) -> Self {
        Self::new_raw(
            span.first().get(),
            span.last().get(),
            cuts.into_iter().collect(),
            &size,
        )
    }

    #[inline(never)]
    pub(super) fn new_raw(
        first: u32,
        last: u32,
        mut cuts: Vec<u32>,
        size: &dyn Fn(u32) -> f64,
    ) -> Self {
        cuts.retain(|cut| (first..=last).contains(cut));
        cuts.push(first);
        cuts.sort_cold();
        let mut runs: Vec<Run> = Vec::new();
        for first in cuts {
            let size = size(first);
            let at = match runs.last() {
                Some(run) if run.size == size => continue,
                Some(run) => run.start(first),
                None => 0.0,
            };
            runs.push(Run { first, at, size });
        }
        Self { first, last, runs }
    }

    fn after(&self) -> u32 {
        self.last + 1
    }

    fn run_and_end(&self, index: u32) -> (Run, u32) {
        let next = self.runs.partition_point(|run| run.first <= index).max(1);
        let run = self.runs.get(next - 1).copied().unwrap_or_default();
        (
            run,
            self.runs.get(next).map_or(self.after(), |run| run.first),
        )
    }

    pub(super) fn total(&self) -> f64 {
        self.start(self.after())
    }

    /// The start of the column or the row `index`. An index outside the range
    /// has the nearest edge.
    pub(super) fn start(&self, index: u32) -> f64 {
        let index = index.clamp(self.first, self.after());
        self.run_and_end(index).0.start(index)
    }

    pub(super) fn end(&self, index: u32) -> f64 {
        if index < self.first {
            return 0.0;
        }
        self.start(index.saturating_add(1))
    }

    #[inline(never)]
    fn after_last_edge(&self, limit: f64, inclusive: bool) -> u32 {
        let matches = |edge: f64| {
            if inclusive {
                edge <= limit
            } else {
                edge < limit
            }
        };
        let next = self.runs.partition_point(|run| matches(run.at));
        let Some(run) = next.checked_sub(1).and_then(|at| self.runs.get(at)) else {
            return self.first;
        };
        let end = self
            .runs
            .get(next)
            .map_or(self.after() + 1, |run| run.first);
        let mut start = u64::from(run.first) + 1;
        let mut hi = u64::from(end);
        while start < hi {
            let middle = start.midpoint(hi);
            if matches(run.start(middle as u32)) {
                start = middle + 1;
            } else {
                hi = middle;
            }
        }
        start as u32
    }

    pub(super) fn between(&self, from: f64, to: f64) -> Range<u32> {
        let first = self.after_last_edge(from + SAME_EDGE, true);
        let end = self
            .after_last_edge(to - SAME_EDGE, false)
            .min(self.after());
        first.saturating_sub(1).clamp(self.first, end)..end
    }

    pub(super) fn shown_runs(&self, range: Range<u32>) -> Vec<Range<u32>> {
        let from = self
            .runs
            .partition_point(|run| run.first <= range.start)
            .saturating_sub(1);
        let mut out = Vec::new();
        for (idx, run) in self.runs.iter().enumerate().skip(from) {
            if run.first >= range.end {
                break;
            }
            if run.size > 0.0 {
                let end = self
                    .runs
                    .get(idx + 1)
                    .map_or(self.after(), |next| next.first);
                let start = run.first.max(range.start);
                let end = end.min(range.end);
                if start < end {
                    out.push(start..end);
                }
            }
        }
        out
    }

    pub(super) fn shown_before(&self, index: u32) -> Option<u32> {
        let index = index.min(self.after()).checked_sub(1)?;
        let (run, _) = self.run_and_end(index);
        let index = if run.size > 0.0 {
            index
        } else {
            run.first.checked_sub(1)?
        };
        (index >= self.first).then_some(index)
    }

    fn shown_from(&self, index: u32) -> Option<u32> {
        let from = self
            .runs
            .partition_point(|run| run.first <= index)
            .saturating_sub(1);
        for (idx, run) in self.runs.iter().enumerate().skip(from) {
            if run.first >= self.after() {
                break;
            }
            if run.size > 0.0 {
                let end = self
                    .runs
                    .get(idx + 1)
                    .map_or(self.after(), |next| next.first);
                let start = run.first.max(index);
                if start < end {
                    return Some(start);
                }
            }
        }
        None
    }

    fn contains(&self, index: u32) -> bool {
        (self.first..=self.last).contains(&index)
    }

    /// Where a merged range from `first` starts to show. An index outside the
    /// track stays, because the track does not know if it is shown.
    pub(super) fn first_shown(&self, first: u32) -> Option<u32> {
        if self.contains(first) {
            self.shown_from(first)
        } else {
            Some(first)
        }
    }

    pub(super) fn last_shown(&self, last: u32) -> Option<u32> {
        if self.contains(last) {
            self.shown_before(last + 1)
        } else {
            Some(last)
        }
    }

    pub(super) fn run_count(&self) -> usize {
        self.runs.len()
    }

    pub(super) fn next_shown(&self, index: u32) -> u32 {
        let next = index + 1;
        self.shown_from(next).unwrap_or(next.max(self.after()))
    }

    pub(super) fn bands_of<I: GridIndex>(&self, bands: &Bands, span: Span<I>) -> Range<u64> {
        self.bands_of_raw(bands, span.first().get(), span.last().get())
    }

    #[inline(never)]
    fn bands_of_raw(&self, bands: &Bands, first: u32, last: u32) -> Range<u64> {
        let (from, to) = (self.start(first), self.end(last));
        if to <= from + SLACK {
            return 0..0;
        }
        bands.after_bands(from + SLACK, true)..bands.after_bands(to - SLACK, false)
    }

    pub(super) fn bands<I: GridIndex>(
        &self,
        context: &Context,
        room: f64,
        titles: Option<&Track>,
        breaks: Option<&Breaks<I>>,
    ) -> Result<Bands> {
        let breaks: Vec<u32> = breaks
            .map(|b| b.get().iter().map(|at| at.get()).collect())
            .unwrap_or_default();
        self.bands_raw(context, room, titles, &breaks)
    }

    #[inline(never)]
    fn bands_raw(
        &self,
        context: &Context,
        room: f64,
        titles: Option<&Track>,
        breaks: &[u32],
    ) -> Result<Bands> {
        let end = self.total();
        let mut out = Bands::default();
        let mut from = 0.0;
        while from < end - SLACK {
            context.check_deadline()?;
            let first = self.between(from, end).start;
            // The titles repeat after the page that has them as cells.
            let repeats = |titles: &&Track| titles.last < first;
            let titles_size = titles.filter(repeats).map_or(0.0, Track::total);
            let with_titles = titles_size > 0.0 && room - titles_size >= room * MIN_CELLS_FRACTION;
            let titles_size = if with_titles { titles_size } else { 0.0 };
            let body = room - titles_size;
            let next_break = breaks.partition_point(|&at| at <= first);
            let next_break = breaks.get(next_break).copied();

            let (run, run_end) = self.run_and_end(first);
            if (from - run.start(first)).abs() < SAME_EDGE {
                let title_end = titles.filter(|titles| !repeats(titles));
                let title_end = title_end.map(|titles| titles.after());
                let stops = [next_break, title_end].into_iter().flatten();
                let before_stop = stops.min().unwrap_or(u32::MAX) - first;
                let rows_before_last = run_end - first - 1;
                let on_page = ((body + SLACK) / run.size) as u32;
                let (full, rest, on_page) = if on_page > 0 {
                    (0, f64::from(on_page) * run.size, on_page)
                } else {
                    let full = ((run.size - SLACK) / body).ceil() - 1.0;
                    (full as u64, run.size - full * body, 1)
                };
                let repeat = u64::from(rows_before_last.min(before_stop) / on_page);
                let group = Group {
                    first: out.len(),
                    from,
                    full_pages: full,
                    full_size: body,
                    last_size: rest,
                    repeat,
                    titles: titles_size,
                };
                if repeat > 0 {
                    out.groups.push(group);
                    from = self.start(first + repeat as u32 * on_page);
                    continue;
                }
                if full > 0 {
                    out.groups.push(Group {
                        full_pages: full - 1,
                        last_size: body,
                        repeat: 1,
                        ..group
                    });
                    from += full as f64 * body;
                    continue;
                }
            }

            let fits = self.after_last_edge(from + body + SLACK, true);
            let mut to = self.start(fits.saturating_sub(1));
            if to <= from + SLACK {
                to = (from + body).min(end);
            }
            if let Some(at) = next_break.map(|at| self.start(at))
                && at > from + SLACK
            {
                to = to.min(at);
            }
            out.groups.push(Group {
                first: out.len(),
                from,
                full_pages: 0,
                full_size: body,
                last_size: to - from,
                repeat: 1,
                titles: titles_size,
            });
            from = to;
        }
        Ok(out)
    }
}

#[derive(Debug, Default)]
pub(super) struct Bands {
    groups: Vec<Group>,
}

#[derive(Clone, Copy, Debug)]
struct Group {
    first: u64,
    from: f64,
    full_pages: u64,
    full_size: f64,
    last_size: f64,
    repeat: u64,
    titles: f64,
}

impl Group {
    fn after(&self) -> u64 {
        let pages = self
            .repeat
            .saturating_mul(self.full_pages.saturating_add(1));
        self.first.saturating_add(pages)
    }

    fn band(&self, index: u64) -> Band {
        let (index, pages) = (index - self.first, self.full_pages.saturating_add(1));
        let (round, page) = (index / pages, index % pages);
        let round_size = self.full_pages as f64 * self.full_size + self.last_size;
        let from = self.from + round as f64 * round_size + page as f64 * self.full_size;
        let size = if page < self.full_pages {
            self.full_size
        } else {
            self.last_size
        };
        Band {
            from,
            to: from + size,
            titles: self.titles,
        }
    }
}

impl Bands {
    pub(super) fn len(&self) -> u64 {
        self.groups.last().map_or(0, Group::after)
    }

    pub(super) fn get(&self, index: u64) -> Option<Band> {
        let next = self.groups.partition_point(|group| group.first <= index);
        let group = self.groups.get(next.checked_sub(1)?)?;
        (index < group.after()).then(|| group.band(index))
    }

    #[inline(never)]
    fn after_bands(&self, limit: f64, by_to_le: bool) -> u64 {
        let matches = |band: Band| {
            if by_to_le {
                band.to <= limit
            } else {
                band.from < limit
            }
        };
        let next = self
            .groups
            .partition_point(|group| matches(group.band(group.first)));
        let Some(group) = next.checked_sub(1).and_then(|at| self.groups.get(at)) else {
            return 0;
        };
        let mut start = group.first + 1;
        let mut hi = group.after();
        while start < hi {
            let middle = start.midpoint(hi);
            if matches(group.band(middle)) {
                start = middle + 1;
            } else {
                hi = middle;
            }
        }
        start
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) titles: f64,
}

impl Band {
    pub(super) fn size(&self) -> f64 {
        self.titles + self.to - self.from
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_scene::RowIx;

    fn row(index: u32) -> RowIx {
        RowIx::new(index).unwrap()
    }

    fn track(first: u32, sizes: &[f64]) -> Track {
        let last = first + sizes.len() as u32 - 1;
        Track::new(Span::new(row(first), row(last)), first..=last, |index| {
            sizes[(index - first) as usize]
        })
    }

    fn bands(
        track: &Track,
        room: f64,
        titles: Option<&Track>,
        breaks: &[u32],
    ) -> Vec<(f64, f64, f64)> {
        let breaks = Breaks::from_source(breaks.iter().copied().map(row).collect());
        let bands = track.bands(&Context::pure(), room, titles, Some(&breaks));
        let bands = bands.unwrap();
        (0..bands.len())
            .map(|index| bands.get(index).unwrap())
            .map(|band| (band.from, band.to, band.titles))
            .collect()
    }

    #[test]
    fn a_page_holds_whole_rows_and_repeats_the_titles() {
        let rows = track(0, &[10.0; 8]);
        let titles = track(0, &[10.0]);
        assert_eq!(
            bands(&rows, 35.0, Some(&titles), &[]),
            [
                (0.0, 30.0, 0.0),
                (30.0, 50.0, 10.0),
                (50.0, 70.0, 10.0),
                (70.0, 80.0, 10.0)
            ]
        );
        assert_eq!(rows.between(30.0, 50.0), 3..5);
    }

    #[test]
    fn a_manual_break_ends_a_page_and_a_large_row_takes_more_pages() {
        let rows = track(4, &[10.0, 10.0, 70.0, 10.0]);
        assert_eq!(
            bands(&rows, 30.0, None, &[5]),
            [
                (0.0, 10.0, 0.0),
                (10.0, 20.0, 0.0),
                (20.0, 50.0, 0.0),
                (50.0, 80.0, 0.0),
                (80.0, 100.0, 0.0),
            ]
        );
    }

    #[test]
    fn hidden_rows_have_no_place() {
        let rows = track(0, &[0.0, 10.0, 0.0, 0.0, 10.0]);
        assert_eq!(rows.between(0.0, 20.0), 1..5);
        assert_eq!(
            rows.shown_runs(0..5)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            [1, 4]
        );
        assert_eq!(rows.shown_from(2), Some(4));
        assert_eq!(rows.shown_before(4), Some(1));
        assert_eq!(rows.shown_before(1), None);
        assert_eq!(bands(&rows, 50.0, None, &[]).len(), 1);
        assert!(bands(&track(0, &[0.0]), 50.0, None, &[]).is_empty());
    }

    fn plain_bands(
        first: u32,
        sizes: &[f64],
        room: f64,
        titles: Option<(u32, f64)>,
        breaks: &[u32],
    ) -> Vec<(f64, f64, f64)> {
        let mut edges = vec![0.0];
        for size in sizes {
            edges.push(edges.last().unwrap() + size);
        }
        let end = *edges.last().unwrap();
        let mut out = Vec::new();
        let mut from = 0.0;
        while from < end - SLACK {
            let at = edges
                .iter()
                .rposition(|edge| *edge <= from + SAME_EDGE)
                .unwrap();
            let titles = titles.filter(|(last, _)| *last < first + at as u32);
            let titles = titles.map_or(0.0, |(_, size)| size);
            let titles = if room - titles >= 0.1 * room {
                titles
            } else {
                0.0
            };
            let limit = from + room - titles + SLACK;
            let mut to = *edges.iter().rfind(|edge| **edge <= limit).unwrap();
            if to <= from + SLACK {
                to = (from + room - titles).min(end);
            }
            let next = breaks.iter().find(|row| **row > first + at as u32);
            if let Some(&edge) = next.and_then(|row| edges.get((row - first) as usize))
                && edge > from + SLACK
            {
                to = to.min(edge);
            }
            out.push((from, to, titles));
            from = to;
        }
        out
    }

    #[test]
    fn the_pages_are_the_same_as_the_pages_from_each_row() {
        let mut state = 1_u32;
        let mut pick = |values: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) % values
        };
        for case in 0..4_000 {
            let first = pick(3) * 5;
            let mut sizes = Vec::new();
            for _ in 0..=pick(5) {
                let size = [0.0, 0.05, 14.4, 15.0, 15.0, 20.25, 99.0, 409.5][pick(8) as usize];
                sizes.extend(std::iter::repeat_n(size, 1 + pick(40) as usize));
            }
            let room = [18.0, 45.0, 60.0, 131.7, 700.0][pick(5) as usize];
            let end = first + sizes.len() as u32;
            let titles = (pick(3) == 0).then(|| {
                let last = pick(end);
                (last, track(last, &[[12.0, 17.0, 30.0][pick(3) as usize]]))
            });
            let mut breaks: Vec<u32> = (0..pick(4))
                .map(|_| first + pick(end - first + 1))
                .collect();
            breaks.sort_cold();
            let rows = track(first, &sizes);
            let found = bands(
                &rows,
                room,
                titles.as_ref().map(|(_, track)| track),
                &breaks,
            );
            let title = titles.as_ref().map(|(last, track)| (*last, track.total()));
            let wanted = plain_bands(first, &sizes, room, title, &breaks);
            let same = |(a, b): (&(f64, f64, f64), &(f64, f64, f64))| {
                (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6 && a.2 == b.2
            };
            assert!(
                found.len() == wanted.len() && found.iter().zip(&wanted).all(same),
                "case {case}: {first} {sizes:?} {room} {title:?} {breaks:?}\n{found:?}\n{wanted:?}"
            );
        }
    }

    #[test]
    fn a_track_of_the_full_grid_is_small() {
        let last_row = row(1_048_575);
        let all = Span::new(row(0), last_row);
        let height = |index| if index == 7 { 40.0 } else { 15.0 };
        let rows = Track::new(all, [7, 8], height);
        assert_eq!(rows.runs.len(), 3);
        let bands = rows.bands::<RowIx>(&Context::pure(), 648.0, None, None);
        let bands = bands.unwrap();
        assert!(bands.groups.len() < 10, "{bands:?}");
        let last = rows.bands_of(&bands, Span::new(last_row, last_row));
        assert_eq!(last, bands.len() - 1..bands.len());
        let page = bands.get(last.start).unwrap();
        assert_eq!(rows.between(page.from, page.to).end, 1_048_576);
    }
}
