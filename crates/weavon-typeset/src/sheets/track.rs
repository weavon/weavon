//! The columns or the rows of a printed range, and how they go on pages.

use std::ops::Range;

use weavon_scene::{Breaks, GridIndex, Span};

/// The smallest part of a page that repeated titles leave for the cells.
const MIN_BODY: f64 = 0.1;
/// The tolerance of a size, in points.
const SLACK: f64 = 0.01;

/// The columns or the rows of a range with their positions.
#[derive(Debug)]
pub(super) struct Track {
    /// The index of the first column or row.
    pub(super) first: u32,
    /// The start of each one and the end of the last one, in points at full
    /// scale.
    edges: Vec<f64>,
}

impl Track {
    pub(super) fn new<I: GridIndex>(span: Span<I>, size: impl FnMut(u32) -> f64) -> Self {
        let (first, last) = (span.first().get(), span.last().get());
        let mut at = 0.0;
        let mut edges = Vec::with_capacity((last - first) as usize + 2);
        edges.push(at);
        edges.extend((first..=last).map(size).map(|size| {
            at += size;
            at
        }));
        Self { first, edges }
    }

    fn last(&self) -> u32 {
        self.first + (self.edges.len() as u32).saturating_sub(2)
    }

    pub(super) fn total(&self) -> f64 {
        self.edges.last().copied().unwrap_or_default()
    }

    /// The start of the column or the row `index`. An index outside the range
    /// has the nearest edge.
    pub(super) fn start(&self, index: u32) -> f64 {
        let at = (index.saturating_sub(self.first) as usize).min(self.edges.len() - 1);
        self.edges.get(at).copied().unwrap_or_default()
    }

    pub(super) fn end(&self, index: u32) -> f64 {
        if index < self.first {
            return 0.0;
        }
        self.start(index.saturating_add(1))
    }

    /// The columns or the rows with a part between two positions.
    pub(super) fn between(&self, from: f64, to: f64) -> Range<u32> {
        let first = self.edges.partition_point(|edge| *edge <= from + 1e-9);
        let last = self.edges.partition_point(|edge| *edge < to - 1e-9);
        let index = |at: usize| self.first + (at.saturating_sub(1)) as u32;
        let end = (index(last) + 1).min(self.last() + 1);
        index(first).min(end)..end
    }

    /// The places in `bands` that show a part of `span`.
    pub(super) fn bands_of<I: GridIndex>(&self, bands: &[Band], span: Span<I>) -> Range<usize> {
        let (from, to) = (self.start(span.first().get()), self.end(span.last().get()));
        if to <= from + SLACK {
            return 0..0;
        }
        bands.partition_point(|band| band.to <= from + SLACK)
            ..bands.partition_point(|band| band.from < to - SLACK)
    }

    /// Divides the range into the parts of the pages. `room` is the size of a
    /// page and `titles` are the columns or the rows that repeat.
    pub(super) fn bands<I: GridIndex>(
        &self,
        room: f64,
        titles: Option<&Track>,
        breaks: Option<&Breaks<I>>,
    ) -> Vec<Band> {
        let breaks: Vec<u32> = breaks.map_or_else(Vec::new, |breaks| {
            breaks.get().iter().map(|at| at.get()).collect()
        });
        let end = self.total();
        let mut out = Vec::new();
        let mut from = 0.0;
        while from < end - SLACK {
            let first = self.between(from, end).start;
            // The titles repeat after the page that has them as cells.
            let titles_size = titles
                .filter(|titles| titles.last() < first)
                .map_or(0.0, Track::total);
            let with_titles = titles_size > 0.0 && room - titles_size >= room * MIN_BODY;
            let body = if with_titles {
                room - titles_size
            } else {
                room
            };
            let fits = self
                .edges
                .partition_point(|edge| *edge <= from + body + SLACK);
            let mut to = self
                .edges
                .get(fits.saturating_sub(1))
                .copied()
                .unwrap_or(end);
            if to <= from + SLACK {
                // One column or row is larger than the page.
                to = (from + body).min(end);
            }
            let next_break = breaks.partition_point(|at| *at <= first);
            if let Some(&at) = breaks.get(next_break) {
                let at = self.start(at);
                if at > from + SLACK {
                    to = to.min(at);
                }
            }
            out.push(Band {
                from,
                to,
                titles: if with_titles { titles_size } else { 0.0 },
            });
            from = to;
        }
        out
    }
}

/// The part of the columns or the rows on one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    /// The first position.
    pub(super) from: f64,
    /// The position after the last one.
    pub(super) to: f64,
    /// The size of the repeated titles, or 0 without titles.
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

    fn track(first: u32, sizes: &[f64]) -> Track {
        let row = |index| RowIx::new(index).unwrap();
        let last = first + sizes.len() as u32 - 1;
        Track::new(Span::new(row(first), row(last)), |index| {
            sizes[(index - first) as usize]
        })
    }

    fn cuts(bands: &[Band]) -> Vec<(f64, f64, f64)> {
        bands.iter().map(|b| (b.from, b.to, b.titles)).collect()
    }

    #[test]
    fn a_page_holds_whole_rows_and_repeats_the_titles() {
        let rows = track(0, &[10.0; 8]);
        let titles = track(0, &[10.0]);
        let bands = rows.bands::<RowIx>(35.0, Some(&titles), None);
        assert_eq!(
            cuts(&bands),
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
        let breaks = Breaks::from_source(vec![RowIx::new(5).unwrap()]);
        let bands = rows.bands(30.0, None, Some(&breaks));
        assert_eq!(
            cuts(&bands),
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
        assert_eq!(rows.bands::<RowIx>(50.0, None, None).len(), 1);
        assert!(track(0, &[0.0]).bands::<RowIx>(50.0, None, None).is_empty());
    }
}
