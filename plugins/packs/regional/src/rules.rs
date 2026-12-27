use weavon_plugin_kit::work::{Work, can_hold, check_fuel, sort_by};
use weavon_plugin_sdk::{Failure, proceed};

const UNITS_PER_SEGMENT: u64 = 900;
/// The measured fuel to compare two segments or two positions.
const UNITS_PER_COMPARISON: u64 = 40;
/// The measured fuel to find the position of a segment, for each time that the number of
/// segments doubles.
const UNITS_PER_SEARCH: u64 = 25;
/// The measured fuel to find whether a line is in a table.
const UNITS_PER_MEMBER: u64 = 115;
const UNITS_PER_PAIR: u64 = 210;
const UNITS_PER_PLACE_AND_LINE: u64 = 23;

const MAX_SEGMENTS: usize = 512;
const MAX_PLACES: usize = 1 << 14;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Segment {
    pub(crate) at: f32,
    pub(crate) from: f32,
    pub(crate) to: f32,
}

impl Segment {
    fn covers(&self, position: f32, tolerance: f32) -> bool {
        self.from - tolerance <= position && position <= self.to + tolerance
    }
}

#[derive(Debug, Default)]
pub(crate) struct Rules {
    pub(crate) horizontal: Vec<Segment>,
    pub(crate) vertical: Vec<Segment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) row: usize,
    pub(crate) column: usize,
    pub(crate) row_span: usize,
    pub(crate) col_span: usize,
}

#[derive(Debug)]
pub(crate) struct Ruled {
    pub(crate) rows: Vec<f32>,
    pub(crate) columns: Vec<f32>,
    pub(crate) places: Vec<Place>,
    owners: Vec<Option<usize>>,
}

impl Ruled {
    pub(crate) fn locate(&self, x: f32, y: f32) -> Option<usize> {
        let (row, column) = (track(&self.rows, y)?, track(&self.columns, x)?);
        *self.owners.get(row * (self.columns.len() - 1) + column)?
    }
}

fn track(edges: &[f32], position: f32) -> Option<usize> {
    let after = edges.partition_point(|&edge| edge <= position);
    (after < edges.len())
        .then(|| after.checked_sub(1))
        .flatten()
}

impl Rules {
    pub(crate) fn tables(self, tolerance: f32, work: &Work) -> Result<Vec<Ruled>, Failure> {
        let segments = self.horizontal.len() + self.vertical.len();
        work.spend(segments, UNITS_PER_SEGMENT)?;
        let doubles = u64::from(segments.max(1).ilog2());
        check_fuel(segments as u64 * doubles * UNITS_PER_SEARCH)?;
        let horizontal = join(self.horizontal, tolerance);
        let vertical = join(self.vertical, tolerance);
        if horizontal.len() > MAX_SEGMENTS || vertical.len() > MAX_SEGMENTS {
            return Ok(Vec::new());
        }
        work.spend(horizontal.len() * vertical.len(), UNITS_PER_PAIR)?;
        let mut group: Vec<usize> = (0..horizontal.len() + vertical.len()).collect();
        for (h, line) in horizontal.iter().enumerate() {
            for (v, post) in vertical.iter().enumerate() {
                if line.covers(post.at, tolerance) && post.covers(line.at, tolerance) {
                    let line = root(&mut group, h);
                    let post = root(&mut group, horizontal.len() + v);
                    if let Some(parent) = group.get_mut(line.max(post)) {
                        *parent = line.min(post);
                    }
                }
            }
        }
        // The first line of a group is before its other lines.
        for at in 0..group.len() {
            let first = root(&mut group, at);
            if let Some(parent) = group.get_mut(at) {
                *parent = first;
            }
        }
        (0..horizontal.len())
            .filter(|&at| group.get(at) == Some(&at))
            .filter_map(|at| {
                if let Err(failure) = work.spend(group.len(), UNITS_PER_MEMBER) {
                    return Some(Err(failure));
                }
                let members = |lines: &[Segment], first: usize| -> Vec<Segment> {
                    let lines = lines.iter().zip(first..);
                    lines
                        .filter(|&(_, index)| group.get(index) == Some(&at))
                        .map(|(line, _)| *line)
                        .collect()
                };
                ruled(
                    &members(&horizontal, 0),
                    &members(&vertical, horizontal.len()),
                    tolerance,
                    work,
                )
            })
            .collect()
    }
}

/// Finds the first line of a group, and makes the way to it shorter for the next search.
fn root(group: &mut [usize], mut at: usize) -> usize {
    while let Some(&parent) = group.get(at)
        && parent != at
    {
        let next = group.get(parent).copied().unwrap_or(parent);
        if let Some(parent) = group.get_mut(at) {
            *parent = next;
        }
        at = next;
    }
    at
}

fn join(mut lines: Vec<Segment>, tolerance: f32) -> Vec<Segment> {
    lines.retain(|line| line.at.is_finite() && line.from.is_finite() && line.to.is_finite());
    if !can_hold(lines.len() * size_of::<f32>()) {
        return Vec::new();
    }
    let positions = edges(lines.iter().map(|line| line.at), tolerance);
    if !proceed(0) {
        return Vec::new();
    }
    for line in &mut lines {
        line.at = nearest(&positions, line.at).unwrap_or(line.at);
    }
    sort_by(&mut lines, UNITS_PER_COMPARISON, |a, b| {
        a.at.total_cmp(&b.at).then(a.from.total_cmp(&b.from))
    });
    lines.dedup_by(|line, last| {
        let continues = last.at == line.at && line.from <= last.to + tolerance;
        if continues {
            last.to = last.to.max(line.to);
        }
        continues
    });
    lines
}

fn edges(positions: impl Iterator<Item = f32>, tolerance: f32) -> Vec<f32> {
    let mut positions: Vec<f32> = positions.collect();
    sort_by(&mut positions, UNITS_PER_COMPARISON, f32::total_cmp);
    positions.dedup_by(|next, edge| *next - *edge <= tolerance);
    positions
}

fn nearest(edges: &[f32], position: f32) -> Option<f32> {
    let after = edges.partition_point(|&edge| edge <= position);
    edges.get(after.saturating_sub(1)).copied()
}

fn ruled(
    horizontal: &[Segment],
    vertical: &[Segment],
    tolerance: f32,
    work: &Work,
) -> Option<Result<Ruled, Failure>> {
    let from = |lines: &[Segment]| lines.iter().map(|line| line.from).reduce(f32::min);
    let to = |lines: &[Segment]| lines.iter().map(|line| line.to).reduce(f32::max);
    let rows = edges(
        [from(vertical), to(vertical)]
            .into_iter()
            .flatten()
            .chain(horizontal.iter().map(|line| line.at)),
        tolerance,
    );
    let columns = edges(
        [from(horizontal), to(horizontal)]
            .into_iter()
            .flatten()
            .chain(vertical.iter().map(|line| line.at)),
        tolerance,
    );
    let (height, width) = (rows.len().checked_sub(1)?, columns.len().checked_sub(1)?);
    if !(2..=MAX_PLACES).contains(&(height * width)) || horizontal.len() + vertical.len() < 3 {
        return None;
    }
    let lines = horizontal.len() + vertical.len();
    if let Err(failure) = work.spend(height * width * lines, UNITS_PER_PLACE_AND_LINE) {
        return Some(Err(failure));
    }
    let is_ruled = |lines: &[Segment], at: f32, tracks: &[f32], track: usize| {
        let middle = match tracks.get(track..track + 2) {
            Some([start, end]) => (start + end) / 2.0,
            _ => return true,
        };
        lines
            .iter()
            .any(|line| (line.at - at).abs() <= tolerance && line.covers(middle, 0.0))
    };
    let mut below = Vec::with_capacity(height * width);
    let mut after = Vec::with_capacity(height * width);
    for row in 0..height {
        for column in 0..width {
            let (bottom, right) = (rows.get(row + 1)?, columns.get(column + 1)?);
            below.push(is_ruled(horizontal, *bottom, &columns, column));
            after.push(is_ruled(vertical, *right, &rows, row));
        }
    }
    let is_open = |sides: &[bool], row: usize, column: usize| {
        sides
            .get(row * width + column)
            .is_some_and(|&is_ruled| !is_ruled)
    };
    let mut owners = vec![None; height * width];
    let mut places = Vec::new();
    for row in 0..height {
        for column in 0..width {
            let is_free =
                |row: usize, column: usize| owners.get(row * width + column) == Some(&None);
            if !is_free(row, column) {
                continue;
            }
            let mut col_span = 1;
            while column + col_span < width
                && is_open(&after, row, column + col_span - 1)
                && is_free(row, column + col_span)
            {
                col_span += 1;
            }
            let mut row_span = 1;
            while row + row_span < height
                && (column..column + col_span).all(|column| {
                    is_open(&below, row + row_span - 1, column) && is_free(row + row_span, column)
                })
            {
                row_span += 1;
            }
            for row in row..row + row_span {
                let start = row * width + column;
                if let Some(owners) = owners.get_mut(start..start + col_span) {
                    owners.fill(Some(places.len()));
                }
            }
            places.push(Place {
                row,
                column,
                row_span,
                col_span,
            });
        }
    }
    Some(Ok(Ruled {
        rows,
        columns,
        places,
        owners,
    }))
}
