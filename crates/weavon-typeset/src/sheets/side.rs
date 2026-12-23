use std::ops::Range;

use weavon_scene::GridIndex;

use super::table::Indexes;
use super::track::Track;

pub(super) struct Side<'a> {
    pub(super) track: &'a Track,
    pub(super) shown: Indexes,
}

impl<'a> Side<'a> {
    pub(super) fn new(track: &'a Track, from: f64, to: f64) -> Self {
        let mut shown = Indexes::default();
        shown.add(track, track.between(from, to));
        Self { track, shown }
    }

    pub(super) fn with_neighbors<I: GridIndex>(&self) -> Indexes {
        let Range { start, end } = self.shown.bounds();
        if start == end {
            return Indexes::default();
        }
        let before = self.track.shown_before(start);
        let before = before.or_else(|| self.track.first.checked_sub(1));
        let after = self.track.next_shown(end - 1);
        let mut out = Indexes::default();
        out.0.extend(before.map(|index| index..index + 1));
        out.0.extend_from_slice(&self.shown.0);
        if I::new(after).is_some() {
            out.0.push(after..after + 1);
        }
        out
    }

    pub(super) fn edges(&self, range: &Range<u32>) -> (f64, f64) {
        let last = range.end.saturating_sub(1);
        (self.track.start(range.start), self.track.end(last))
    }
}
