use super::*;
use crate::path::{Poly, Precision, flatten};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    a: Point,
    b: Point,
    w: i32,
    path: usize,
}
impl Edge {
    fn x(self, y: f64) -> f64 {
        self.a.0 + (self.b.0 - self.a.0) * ((y - self.a.1) / (self.b.1 - self.a.1))
    }
}

/// Coverage inside a cropped device rectangle. Pixels outside it have zero coverage.
#[derive(Debug, Default)]
pub struct Mask {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) width: usize,
    pub(crate) data: Vec<u8>,
    pub(crate) soft: bool,
    edges: Vec<Edge>,
    rule: FillRule,
}
impl Mask {
    pub(crate) fn soft(width: usize, data: Vec<u8>) -> Self {
        Self {
            width,
            data,
            soft: true,
            ..Self::default()
        }
    }
    pub(crate) fn intersection(
        subject: Option<&Self>,
        masks: &[Mask],
        f: &mut Fuel,
    ) -> Result<Option<Self>> {
        f.step(masks.len())?;
        let mut paths = subject.into_iter().chain(masks).filter(|m| !m.soft);
        let Some(first) = paths.next() else {
            return Ok(None);
        };
        if paths.clone().next().is_none() {
            return Ok(None);
        }
        let mut left = 0;
        let mut top = 0;
        let mut right = usize::MAX;
        let mut bottom = usize::MAX;
        let mut rules = Vec::new();
        let mut edges = Vec::new();
        for m in core::iter::once(first).chain(paths) {
            if m.width == 0 {
                return Ok(Some(Self::default()));
            }
            left = left.max(m.x);
            top = top.max(m.y);
            right = right.min(m.x + m.width);
            bottom = bottom.min(m.y + m.data.len() / m.width);
            if left >= right || top >= bottom {
                return Ok(Some(Self::default()));
            }
            let path = rules.len();
            push(&mut rules, m.rule, f)?;
            f.step(m.edges.len())?;
            for &e in &m.edges {
                if e.b.1 > top as f64 && e.a.1 < bottom as f64 {
                    push(&mut edges, Edge { path, ..e }, f)?;
                }
            }
        }
        Ok(Some(Self::scan(
            edges,
            [left, top, right, bottom],
            &rules,
            f,
        )?))
    }
    pub fn at(&self, x: usize, y: usize) -> u8 {
        if x < self.x
            || x - self.x >= self.width
            || y < self.y
            || y - self.y >= self.data.len() / self.width
        {
            return 0;
        }
        self.data[(y - self.y) * self.width + x - self.x]
    }
    pub fn rows(&self) -> impl Iterator<Item = (usize, usize, &[u8])> {
        self.data
            .chunks(self.width.max(1))
            .enumerate()
            .map(|(i, row)| (self.x, self.y + i, row))
    }
    pub fn fill(
        size: (u32, u32),
        path: &[Command],
        matrix: Affine,
        rule: FillRule,
        f: &mut Fuel,
    ) -> Result<Self> {
        let dim = dimensions(size.0, size.1)?;
        let polys = flatten(path, Precision::fill(matrix.tolerance()?), f)?;
        Self::rasterize(dim, &polys, matrix, rule, f)
    }
    pub(crate) fn rasterize(
        (w, h): (usize, usize),
        polys: &[Poly],
        m: Affine,
        rule: FillRule,
        f: &mut Fuel,
    ) -> Result<Self> {
        let mut edges = Vec::new();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for poly in polys {
            f.step(poly.pts.len())?;
            let Some(&last) = poly.pts.last() else {
                continue;
            };
            let mut prev = m.map(last).valid()?;
            for &p in poly.pts.iter() {
                let q = m.map(p).valid()?;
                left = left.min(q.0 as usize);
                top = top.min(q.1 as usize);
                right = right.max((-floor(-q.0)) as usize);
                bottom = bottom.max((-floor(-q.1)) as usize);
                if prev.1 != q.1 && prev.1.max(q.1) > 0.0 && prev.1.min(q.1) < h as f64 {
                    let (a, b, w) = if prev.1 < q.1 {
                        (prev, q, 1)
                    } else {
                        (q, prev, -1)
                    };
                    push(&mut edges, Edge { a, b, w, path: 0 }, f)?;
                }
                prev = q;
            }
        }
        bottom = bottom.min(h);
        right = right.min(w);
        if edges.is_empty() || top >= bottom || left >= right {
            return Ok(Self::default());
        }
        Self::scan(edges, [left, top, right, bottom], &[rule], f)
    }
    fn scan(
        mut edges: Vec<Edge>,
        [left, top, right, bottom]: [usize; 4],
        rules: &[FillRule],
        f: &mut Fuel,
    ) -> Result<Self> {
        sort_cost(edges.len(), f)?;
        edges.sort_unstable_by(|a, b| a.a.1.total_cmp(&b.a.1));
        let width = right - left;
        let mut data = sized(width * (bottom - top), 0, f)?;
        let mut scan = Scan {
            left,
            coverage: sized(width + 1, 0., f)?,
            winding: sized(rules.len(), 0i64, f)?,
            rules,
            inside: 0,
            active: Vec::new(),
            segments: Vec::new(),
            order: Vec::new(),
            changes: Vec::new(),
        };
        let mut remainder = 0.0;
        let mut pending = edges.iter().peekable();
        for (k, row) in data.chunks_exact_mut(width).enumerate() {
            let mut y = (top + k) as f64;
            let hi = y + 1.;
            f.step(width)?;
            scan.coverage.fill(0.);
            while y < hi {
                f.step(scan.active.len())?;
                scan.active.retain(|e| e.b.1 > y);
                let old = scan.active.len();
                while let Some(e) = pending.next_if(|e| e.a.1 <= y) {
                    if e.b.1 > y {
                        push(&mut scan.active, e, f)?;
                    }
                }
                let next = pending.peek().map_or(hi, |e| hi.min(e.a.1));
                let end = scan.active.iter().fold(next, |v, e| v.min(e.b.1));
                scan.band(y, end, old, f)?;
                y = end;
            }
            let mut area = 0.;
            for (v, &delta) in row.iter_mut().zip(&scan.coverage) {
                area += delta;
                if area <= 0. || area >= 1. {
                    *v = if area <= 0. { 0 } else { 255 };
                    continue;
                }
                let exact = area * 255. + remainder;
                *v = (exact + 0.5) as u8;
                remainder = exact - f64::from(*v);
            }
        }
        Ok(Self {
            x: left,
            y: top,
            width,
            data,
            soft: false,
            edges,
            rule: rules[0],
        })
    }
}
#[derive(Clone, Copy)]
struct Segment<'a> {
    x: f64,
    end: f64,
    edge: &'a Edge,
}

struct Change {
    segment: usize,
    at: f64,
    path: usize,
    delta: i32,
}

struct Scan<'a> {
    left: usize,
    coverage: Vec<f64>,
    rules: &'a [FillRule],
    winding: Vec<i64>,
    inside: usize,
    active: Vec<&'a Edge>,
    segments: Vec<Segment<'a>>,
    order: Vec<usize>,
    changes: Vec<Change>,
}

impl Scan<'_> {
    fn update(&mut self, path: usize, delta: i32) -> i32 {
        let was = self.inside == self.rules.len();
        let inside = |w: i64| match self.rules[path] {
            FillRule::EvenOdd => w & 1 != 0,
            FillRule::NonZero => w != 0,
        };
        self.inside -= usize::from(inside(self.winding[path]));
        self.winding[path] += i64::from(delta);
        self.inside += usize::from(inside(self.winding[path]));
        i32::from(self.inside == self.rules.len()) - i32::from(was)
    }

    fn band(&mut self, a: f64, b: f64, old: usize, f: &mut Fuel) -> Result<()> {
        let n = self.active.len();
        if n == 0 {
            return Ok(());
        }
        f.step(3 * n)?;
        self.order_band(a, b, old, f)?;
        self.integrate_band(b - a, f)
    }

    /// Merge starting edges at the top. Each adjacent inversion at the bottom
    /// changes the winding immediately to the left of the two crossing edges.
    fn order_band(&mut self, a: f64, b: f64, old: usize, f: &mut Fuel) -> Result<()> {
        let n = self.active.len();
        let added = &mut self.active[old..];
        sort_cost(added.len(), f)?;
        added.sort_unstable_by(|p, q| p.x(a).total_cmp(&q.x(a)));
        self.segments.clear();
        self.changes.clear();
        self.order.clear();
        let (previous, added) = self.active.split_at(old);
        let mut previous = previous.iter().copied().peekable();
        let mut added = added.iter().copied().peekable();
        for i in 0..n {
            let next = match (previous.peek(), added.peek()) {
                (Some(p), Some(q)) if q.x(a) < p.x(a) => added.next(),
                (Some(_), _) => previous.next(),
                _ => added.next(),
            };
            let edge = next.ok_or(Error::Geometry)?;
            let right = Segment {
                x: edge.x(a),
                end: edge.x(b),
                edge,
            };
            push(&mut self.segments, right, f)?;
            push(&mut self.order, i, f)?;
            let mut j = i;
            while j > 0 {
                let k = self.order[j - 1];
                let left = self.segments[k];
                if left.end <= right.end {
                    break;
                }
                f.step(4)?;
                let start = right.x - left.x;
                let at = start / (start + (left.end - right.end));
                if at < 1. {
                    push(
                        &mut self.changes,
                        Change {
                            segment: k,
                            at,
                            path: edge.path,
                            delta: edge.w,
                        },
                        f,
                    )?;
                    push(
                        &mut self.changes,
                        Change {
                            segment: i,
                            at,
                            path: left.edge.path,
                            delta: -left.edge.w,
                        },
                        f,
                    )?;
                }
                self.order[j] = k;
                j -= 1;
            }
            self.order[j] = i;
        }
        sort_cost(self.changes.len(), f)?;
        self.changes.sort_unstable_by(|p, q| {
            p.segment
                .cmp(&q.segment)
                .then_with(|| p.at.total_cmp(&q.at))
        });
        Ok(())
    }

    fn integrate_band(&mut self, height: f64, f: &mut Fuel) -> Result<()> {
        let n = self.active.len();
        let mut event = 0;
        for i in 0..n {
            self.active[i] = self.segments[self.order[i]].edge;
            let Segment { x, end, edge } = self.segments[i];
            let first = event;
            let mut t = 0.;
            loop {
                let next = self
                    .changes
                    .get(event)
                    .filter(|c| c.segment == i)
                    .map_or(1., |c| c.at);
                let sign = self.update(edge.path, edge.w);
                if sign != 0 && next > t {
                    let lo = if t == 0. { x } else { x + (end - x) * t };
                    let hi = if next == 1. {
                        end
                    } else {
                        x + (end - x) * next
                    };
                    self.integrate(lo, hi, height * (next - t) * f64::from(sign), f)?;
                }
                if next == 1. {
                    break;
                }
                self.update(edge.path, -edge.w);
                let c = &self.changes[event];
                self.update(c.path, c.delta);
                event += 1;
                t = next;
            }
            for j in first..event {
                let c = &self.changes[j];
                self.update(c.path, -c.delta);
            }
        }
        Ok(())
    }

    /// Add the signed area to the right of a boundary as first differences.
    fn integrate(&mut self, x: f64, y: f64, height: f64, f: &mut Fuel) -> Result<()> {
        let width = self.coverage.len() - 1;
        let x = x - self.left as f64;
        let y = y - self.left as f64;
        let start = (x.min(y) as usize).min(width);
        let end = ((-floor(-x.max(y))) as usize).min(width);
        f.step(end - start)?;
        let mut prev = 0.;
        for (offset, cell) in self.coverage[start..end].iter_mut().enumerate() {
            let j = start + offset;
            let value = height * (1. - integral(x - j as f64, y - j as f64));
            *cell += value - prev;
            prev = value;
        }
        self.coverage[end] += height - prev;
        Ok(())
    }
}
fn sort_cost(n: usize, f: &mut Fuel) -> Result<()> {
    f.step(
        n.checked_mul(n.max(1).ilog2() as usize + 1)
            .ok_or(BudgetError::Overflow)?,
    )?;
    Ok(())
}
/// Integral of clamp(lerp(x, y, t), 0, 1) on the unit interval.
fn integral(x: f64, y: f64) -> f64 {
    let a = x.min(y);
    let b = x.max(y);
    if a >= 1. {
        1.
    } else if b <= 0. {
        0.
    } else if a >= 0. && b <= 1. {
        (a + b) * 0.5
    } else {
        let u = a.max(0.);
        let v = b.min(1.);
        ((v - u) * (v + u) * 0.5 + (b - 1.).max(0.)) / (b - a)
    }
}
