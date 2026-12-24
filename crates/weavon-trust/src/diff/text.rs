use weavon_core::SortCold as _;

use super::geometry::{Extent, Point, length};
use super::ink::{Light, is_dark, through};

const MOST_LEADING: f64 = 3.0;
const LEAST_LEADING: f64 = 0.5;

#[derive(Debug)]
pub(super) struct Run {
    pub(super) text: String,
    pub(super) start: Point,
    pub(super) across: Point,
    pub(super) up: Point,
    pub(super) area: Extent,
    pub(super) light: Light,
    pub(super) is_in_view: bool,
    pub(super) has_background: bool,
}

impl Run {
    fn continues(&self, other: &Run) -> bool {
        let drop = distance_along(other.start, other.up) - distance_along(self.start, other.up);
        let size = length(other.up);
        LEAST_LEADING * size < drop && drop <= MOST_LEADING * size
    }
}

fn distance_along(point: Point, way: Point) -> f64 {
    (point[0] * way[0] + point[1] * way[1]) / length(way)
}

#[derive(Debug, PartialEq)]
pub(super) struct Line {
    pub(super) text: String,
    pub(super) is_marked: bool,
}

#[derive(Debug, Default)]
pub(super) struct Text {
    runs: Vec<Run>,
    is_unknown: bool,
}

impl Text {
    pub(super) fn give_up(&mut self) {
        self.is_unknown = true;
    }

    pub(super) fn add(&mut self, run: Run) {
        self.runs.push(run);
    }

    pub(super) fn runs(&self) -> usize {
        self.runs.len()
    }

    pub(super) fn cover(&mut self, light: Light, touches: impl Fn(Extent) -> bool) {
        for run in &mut self.runs {
            if touches(run.area) {
                run.light = through(run.light, light);
            }
        }
    }

    pub(super) fn lines(&self, has_lines: bool) -> Option<Vec<Line>> {
        if self.is_unknown {
            return None;
        }
        let mut seen: Vec<&Run> = Vec::new();
        for run in self.runs.iter().filter(|run| !is_dark(run.light)) {
            let last = seen.last().filter(|_| has_lines);
            if run.is_in_view || last.is_some_and(|last| run.continues(last)) {
                seen.push(run);
            }
        }
        let Some(&&Run { across, up, .. }) = seen.first() else {
            return Some(Vec::new());
        };
        seen.sort_cold_by(|a, b| {
            distance_along(b.start, up).total_cmp(&distance_along(a.start, up))
        });
        let same_line = |a: &&Run, b: &&Run| {
            distance_along(a.start, up) - distance_along(b.start, up)
                <= LEAST_LEADING * length(a.up)
        };
        let lines = seen.chunk_by_mut(same_line).map(|line| {
            line.sort_cold_by(|a, b| {
                distance_along(a.start, across).total_cmp(&distance_along(b.start, across))
            });
            Line {
                text: line.iter().map(|run| &run.text[..]).collect(),
                is_marked: line.iter().any(|run| run.has_background),
            }
        });
        Some(lines.collect())
    }
}
