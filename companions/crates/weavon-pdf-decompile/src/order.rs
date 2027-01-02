//! Put the blocks of a page into reading order.

use super::*;
use crate::direction::Direction;
use crate::lines::Gutter;
use crate::roles::finished;
use crate::unicode::unspaced;
use alloc::vec;

fn transition(a: &Block, b: &Block, em: i32) -> i64 {
    let dx = i64::from(a.bounds.x.abs_diff(b.bounds.x));
    let dy = i64::from(b.bounds.y - a.bounds.bottom());
    dx * 3
        + dy.abs()
        + if dy < -i64::from(em) / 2 {
            8 * i64::from(em)
        } else {
            0
        }
}

#[derive(Clone, Copy)]
struct Path {
    cost: i64,
    previous: usize,
    tied: bool,
}
impl Path {
    const EMPTY: Self = Self {
        cost: i64::MAX,
        previous: 0,
        tied: false,
    };
    fn relax(&mut self, prior: Self, from: usize, edge: i64) {
        let cost = prior.cost + edge;
        if cost < self.cost {
            *self = Self {
                cost,
                previous: from,
                tied: prior.tied,
            }
        } else if cost == self.cost {
            self.tied = true
        }
    }
}
struct Band {
    start: usize,
    len: usize,
    paths: Vec<Path>,
}
impl Band {
    fn end(&self, i: usize) -> Path {
        self.paths[self.paths.len() - self.len + i]
    }
}

pub(crate) fn minimize(blocks: &mut [Block], em: i32, f: &mut Fuel) -> Result<bool> {
    if blocks.is_empty() {
        return Ok(false);
    }
    charge(f, blocks.len(), 128, 24)?;
    let mut bands = Vec::<Band>::new();
    let mut start = 0;
    while start < blocks.len() {
        let mut stop = start + 1;
        while stop < blocks.len()
            && blocks[stop].column == blocks[start].column
            && blocks[stop].bounds.y.abs_diff(blocks[start].bounds.y) < (em / 2) as u32
        {
            stop += 1
        }
        let n = stop - start;
        if n > 10 {
            return Ok(true);
        }
        let states = 1usize << n;
        charge(f, states * n, 32, n * 2 + 10)?;
        let mut paths = vec![Path::EMPTY; states * n];
        let band = &blocks[start..stop];
        for (i, b) in band.iter().enumerate() {
            let first = &mut paths[(1 << i) * n + i];
            if let Some(prev) = bands.last() {
                for j in 0..prev.len {
                    first.relax(prev.end(j), j, transition(&blocks[prev.start + j], b, em))
                }
            } else {
                first.cost = i64::from(b.bounds.y) * 3 + i64::from(b.bounds.x);
            }
        }
        for mask in 1..states {
            for i in 0..n {
                let state = paths[mask * n + i];
                if state.cost == i64::MAX {
                    continue;
                }
                for j in 0..n {
                    if mask & (1 << j) == 0 {
                        paths[(mask | (1 << j)) * n + j].relax(
                            state,
                            i,
                            transition(&band[i], &band[j], em),
                        );
                    }
                }
            }
        }
        bands.push(Band {
            start,
            len: n,
            paths,
        });
        start = stop;
    }
    let final_band = bands.last().ok_or(Error::Coverage)?;
    let mut best = Path::EMPTY;
    for i in 0..final_band.len {
        best.relax(final_band.end(i), i, 0)
    }
    let mut last = best.previous;
    let mut keys = vec![0; blocks.len()];
    for band in bands.iter().rev() {
        let mut mask = (1usize << band.len) - 1;
        for rank in (0..band.len).rev() {
            keys[band.start + last] = band.start + rank;
            let prior = band.paths[mask * band.len + last].previous;
            mask ^= 1 << last;
            last = prior;
        }
    }
    for i in 0..blocks.len() {
        while keys[i] != i {
            let j = keys[i];
            blocks.swap(i, j);
            keys.swap(i, j)
        }
    }
    Ok(best.tied)
}
fn extent(blocks: &[Block]) -> (i32, i32) {
    blocks
        .iter()
        .fold((i32::MAX, i32::MIN), |(top, bottom), b| {
            (top.min(b.bounds.y), bottom.max(b.bounds.bottom()))
        })
}
/// Whether line `b` goes on with the sentence of the line above it.
fn wraps(a: &Block, b: &Block, em: i32) -> bool {
    let gap = b.bounds.y - a.bounds.bottom();
    let low = b
        .text
        .chars()
        .find(|c| c.is_alphanumeric())
        .is_some_and(|c| c.is_lowercase() || unspaced(c));
    a.size == b.size
        && (-em / 3..=em * 13 / 10).contains(&gap)
        && (a.bounds.x - b.bounds.x).abs() <= em * 5
        && (a.text.ends_with(['-', '\u{ad}', '\u{2010}']) || !finished(&a.text) && low)
}
/// Lines that stand side by side can be columns of prose or rows of a table.
/// Prose shows sentences that go on below their own line.
fn prose(left: &[Block], right: &[Block], em: i32, f: &mut Fuel) -> Result<bool> {
    fn side(blocks: &[Block]) -> Vec<&Block> {
        let mut lines = blocks
            .iter()
            .filter(|b| b.kind == Kind::Paragraph)
            .collect::<Vec<_>>();
        lines.sort_unstable_by_key(|b| (b.bounds.y, b.bounds.x));
        lines
    }
    charge(f, left.len() + right.len(), 32, 128)?;
    let (left, right) = (side(left), side(right));
    let runs = |lines: &[&Block]| {
        let mut flows = vec![false; lines.len()];
        for i in 1..lines.len() {
            if wraps(lines[i - 1], lines[i], em) {
                flows[i - 1] = true;
                flows[i] = true;
            }
        }
        flows
    };
    let (flow_left, flow_right) = (runs(&left), runs(&right));
    let (mut rows, mut flowing, mut at) = (0, 0, 0);
    for (i, a) in left.iter().enumerate() {
        while at < right.len() && right[at].bounds.bottom() < a.bounds.bottom() - em / 3 {
            at += 1
        }
        if at < right.len() && (right[at].bounds.bottom() - a.bounds.bottom()).abs() <= em / 3 {
            rows += 1;
            flowing += usize::from(flow_left[i] || flow_right[at]);
        }
    }
    let alive = |flows: &[bool]| flows.len() < 2 || flows.contains(&true);
    Ok(rows == 0 || flowing * 2 >= rows && alive(&flow_left) && alive(&flow_right))
}

pub(crate) struct Order<'a> {
    pub em: i32,
    pub gutters: &'a [Gutter],
    pub out: Vec<Block>,
    /// The paint supports another order equally well.
    pub ambiguous: bool,
}
impl Order<'_> {
    /// Find the widest empty strip that no block crosses.
    fn split(&self, blocks: &[Block]) -> Option<usize> {
        let mut edge = blocks[0].bounds.right();
        let mut best = None;
        let mut widest = 0;
        for (i, b) in blocks.iter().enumerate().skip(1) {
            let gap = b.bounds.x - edge;
            let known = || {
                self.gutters
                    .iter()
                    .any(|g| edge <= g.right && b.bounds.x >= g.right - self.em / 4)
            };
            if gap > widest && (gap > self.em * 3 / 2 || gap * 2 >= self.em && known()) {
                let (left, right) = (extent(&blocks[..i]), extent(&blocks[i..]));
                if left.0 < right.1 && right.0 < left.1 {
                    widest = gap;
                    best = Some(i)
                }
            }
            edge = edge.max(b.bounds.right());
        }
        best
    }
    /// Find where a block that spans the columns meets them. Returns the first
    /// index of the lower part. The blocks are sorted from top to bottom. A line
    /// beside the end of one column belongs to the nearer section.
    fn section(&mut self, blocks: &[Block]) -> Option<usize> {
        let mut strips: Vec<(usize, i32, i32)> = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            match strips.last_mut() {
                Some(s) if b.bounds.y < s.2 - self.em / 3 => s.2 = s.2.max(b.bounds.bottom()),
                _ => strips.push((i, b.bounds.y, b.bounds.bottom())),
            }
        }
        let area = |k: usize| {
            let end = strips.get(k + 1).map_or(blocks.len(), |s| s.0);
            &blocks[strips[k].0..end]
        };
        let (mut best, mut tallest) = (None, 0);
        for g in self.gutters {
            let crossed = |k: usize| area(k).iter().any(|b| g.crossed(b.bounds));
            let active = |k: usize| strips[k].1 < g.bottom && strips[k].2 > g.top;
            let mut k = 0;
            while k < strips.len() {
                if crossed(k) || !active(k) {
                    k += 1;
                    continue;
                }
                let first = k;
                while k < strips.len() && active(k) && !crossed(k) {
                    k += 1
                }
                let sides = |left: bool| {
                    (first..k)
                        .flat_map(area)
                        .any(|b| (b.bounds.right() <= g.right) == left)
                };
                let height = strips[k - 1].2 - strips[first].1;
                if height > tallest && sides(true) && sides(false) {
                    tallest = height;
                    best = Some((first, k, *g));
                }
            }
        }
        let (mut first, mut last, g) = best?;
        let crossed = |k: usize| area(k).iter().any(|b| g.crossed(b.bounds));
        let gap = |k: usize| strips[k].1 - strips[k - 1].2;
        let mut doubtful = false;
        while last < strips.len() && !crossed(last) {
            let below = strips.len() > last + 1;
            if below && gap(last + 1) < gap(last) {
                break;
            }
            doubtful |= gap(last) > self.em * 3 / 4 && below;
            last += 1;
        }
        while first > 0 && !crossed(first - 1) {
            if gap(first) > self.em * 3 / 4 {
                break;
            }
            first -= 1;
        }
        self.ambiguous |= doubtful;
        if first > 0 {
            Some(strips[first].0)
        } else {
            (last < strips.len()).then(|| strips[last].0)
        }
    }
    /// Order one region. Returns the last column number that it used.
    pub fn cut(&mut self, mut blocks: Vec<Block>, col: usize, f: &mut Fuel) -> Result<usize> {
        if blocks.is_empty() {
            return Ok(col);
        }
        let em = self.em;
        charge(f, blocks.len(), 640, 80)?;
        f.step(blocks.len().saturating_mul(self.gutters.len() * 6 + 1))?;
        blocks.sort_unstable_by_key(|b| (b.bounds.x, b.bounds.y, b.sources[0].atom));
        if let Some(i) = self.split(&blocks) {
            let right = blocks.split_off(i);
            self.ambiguous |= !prose(&blocks, &right, em, f)?;
            let toward = |d| {
                blocks
                    .iter()
                    .chain(&right)
                    .filter(|b| Direction::of(&b.text) == d)
                    .count()
            };
            let (first, second) = if toward(Direction::Right) > toward(Direction::Left) {
                self.ambiguous = true;
                (right, blocks)
            } else {
                (blocks, right)
            };
            let end = nested(f, |f| self.cut(first, col, f))?;
            return nested(f, |f| self.cut(second, end + 1, f));
        }
        let edge = blocks.iter().map(|b| b.bounds.right()).max().unwrap_or(0);
        blocks.sort_unstable_by_key(|b| (b.bounds.y, b.bounds.x, b.sources[0].atom));
        let at = match self.section(&blocks) {
            Some(i) => Some(i),
            None => self.widest_gap(&blocks),
        };
        if let Some(i) = at {
            let low = blocks.split_off(i);
            let a = nested(f, |f| self.cut(blocks, col, f))?;
            let b = nested(f, |f| self.cut(low, col, f))?;
            return Ok(a.max(b));
        }
        self.ambiguous |= blocks.windows(3).any(|w| {
            let [a, b, c] = [w[0].bounds, w[1].bounds, w[2].bounds];
            let apart = |p: Rect, q: Rect| p.right() <= q.x || q.right() <= p.x;
            apart(a, b) && apart(b, c) && !apart(a, c) && b.bottom() > c.y + em / 3
        });
        for mut b in blocks {
            b.column = col;
            b.measure = (edge - b.bounds.x).max(1);
            self.out.push(b)
        }
        Ok(col)
    }
    fn widest_gap(&self, blocks: &[Block]) -> Option<usize> {
        let em = self.em;
        let barrier = |b: &Block| {
            matches!(b.kind, Kind::Table(_) | Kind::Image { .. })
                || b.size > em * 6 / 5
                || b.font.contains("Bold")
        };
        let mut end = blocks[0].bounds.bottom();
        let mut best = None;
        let mut score = 0;
        for i in 1..blocks.len() {
            let b = &blocks[i];
            let gap = b.bounds.y - end;
            let bonus = if gap >= 0 && (barrier(b) || barrier(&blocks[i - 1])) {
                10 * em
            } else {
                0
            };
            let value = gap + bonus;
            if value > em * 3 / 4 && (value > score || value == score && i <= blocks.len() / 2) {
                best = Some(i);
                score = value
            }
            end = end.max(b.bounds.bottom())
        }
        best
    }
}
