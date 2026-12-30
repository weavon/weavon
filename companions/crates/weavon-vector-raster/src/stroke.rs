use super::*;
use crate::path::{Poly, Precision, flatten};
use core::f64::consts::{PI, TAU};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}
#[derive(Clone, Copy, Debug)]
pub struct Stroke<'a> {
    pub width: f64,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f64,
    pub dash: &'a [f64],
    pub offset: f64,
}
impl Default for Stroke<'_> {
    fn default() -> Self {
        Self {
            width: 1.,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.,
            dash: &[],
            offset: 0.,
        }
    }
}
struct Pen<'a> {
    style: Stroke<'a>,
    radius: f64,
    tol: f64,
    pieces: BoundedVec<Poly>,
}

impl Mask {
    pub fn stroke(
        size: (u32, u32),
        path: &[Command],
        matrix: Affine,
        style: Stroke<'_>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let dim = dimensions(size.0, size.1)?;
        let tol = matrix.tolerance()?;
        f.step(style.dash.len())?;
        let period =
            style.dash.iter().sum::<f64>() * if style.dash.len() % 2 == 1 { 2. } else { 1. };
        if !style.width.is_finite()
            || style.width < 0.
            || style.width > 1e9
            || !style.offset.is_finite()
            || !style.miter_limit.is_finite()
            || style.miter_limit < 1.
            || !period.is_finite()
            || style.dash.iter().any(|&s| s < 0.)
        {
            return Err(Error::Geometry);
        }
        if style.width == 0. {
            return Ok(Self::default());
        }
        let mut pen = Pen {
            style,
            radius: style.width * 0.5,
            tol,
            pieces: BoundedVec::new(),
        };
        let precision = Precision {
            tol,
            radius: pen.radius,
        };
        for poly in flatten(path, precision, f)?.into_vec() {
            if period == 0. {
                pen.draw(&poly, None, f)?;
            } else {
                pen.dashed(&poly, period, f)?;
            }
        }
        Self::rasterize(dim, &pen.pieces, matrix, FillRule::NonZero, f)
    }
}
fn normal(d: Point) -> Point {
    Point(-d.1, d.0)
}
impl Pen<'_> {
    fn round(
        &self,
        out: &mut Poly,
        p: Point,
        start: Point,
        sweep: f64,
        f: &mut Fuel,
    ) -> Result<()> {
        out.arc(
            p,
            Point(self.radius, self.radius),
            [0., math::atan2(start.1, start.0), sweep],
            Precision::fill(self.tol.min(self.radius * 0.001)),
            f,
        )
    }

    fn joint(
        &self,
        out: &mut Poly,
        p: Point,
        u: Point,
        v: Point,
        available: f64,
        f: &mut Fuel,
    ) -> Result<()> {
        let r = self.radius;
        let a = normal(u) * -r;
        let b = normal(v) * -r;
        let cross = u.cross(v);
        let dot = u.dot(v);
        if dot > 0. && cross.abs() * r <= self.tol / 4096. {
            return out.add(p + a, f);
        }
        let inner = cross < 0.;
        let miter = if inner {
            -2. * r * cross <= available * (1. + dot)
        } else {
            self.style.join == Join::Miter
                && 2. <= self.style.miter_limit * self.style.miter_limit * (1. + dot)
        };
        if miter && 1. + dot > 0. {
            return out.add(p + (a + b) * (1. / (1. + dot)), f);
        }
        out.add(p + a, f)?;
        if inner {
            out.add(p, f)?;
        } else if self.style.join == Join::Round {
            self.round(out, p, a, math::atan2(cross.abs(), dot), f)?;
        }
        out.add(p + b, f)
    }

    /// When normals cross within the pen, trace the fold and wind the
    /// returning lobe separately so it cannot cancel the rest of the stroke.
    fn side(&mut self, out: &mut Poly, path: &Poly, reverse: bool, f: &mut Fuel) -> Result<()> {
        let n = path.tangents.len();
        let point = |i: usize| path.pts[if reverse { n - i } else { i }];
        let dirs = |i: usize| {
            if reverse {
                let [u, v] = path.tangents[n - 1 - i];
                [v * -1., u * -1.]
            } else {
                path.tangents[i]
            }
        };
        let r = self.radius;
        let extend = if self.style.cap == Cap::Square { r } else { 0. };
        let fold = |i: usize| {
            let [u, v] = dirs(i);
            let turn = -u.cross(v);
            let chord = point(i + 1) - point(i);
            if turn > 0. && chord.dot(u).max(chord.dot(v)) < r * turn {
                Some(point(i) - normal(u) * (chord.dot(v) / turn))
            } else {
                None
            }
        };
        let mut i = 0;
        while i < n {
            let p = point(i);
            let v = dirs(i)[0];
            if i == 0 && !path.closed {
                out.add(p - normal(v) * r - v * extend, f)?;
                out.add(p - normal(v) * r, f)?;
            } else {
                let prev = if i == 0 { n - 1 } else { i - 1 };
                let u = dirs(prev)[1];
                let available = (p - point(prev)).len().min((point(i + 1) - p).len());
                self.joint(out, p, u, v, available, f)?;
            }
            let Some(mut center) = fold(i) else {
                i += 1;
                continue;
            };
            let start = i;
            let mut lobe = Poly::default();
            out.add(p - normal(v) * r, f)?;
            loop {
                out.add(center, f)?;
                lobe.add(center, f)?;
                i += 1;
                if i == n || dirs(i - 1)[1].dot(dirs(i)[0]) < 1. - 1e-12 {
                    break;
                }
                let Some(next) = fold(i) else { break };
                center = next;
            }
            let tip = point(i) - normal(dirs(i - 1)[1]) * r;
            out.add(tip, f)?;
            lobe.add(tip, f)?;
            for j in (start..i).rev() {
                lobe.add(point(j) - normal(dirs(j)[0]) * r, f)?;
            }
            self.pieces.push(lobe, f)?;
        }
        if !path.closed {
            let v = dirs(n - 1)[1];
            let end = point(n);
            let a = normal(v) * -r;
            out.add(end + a, f)?;
            out.add(end + a + v * extend, f)?;
            if self.style.cap == Cap::Round {
                self.round(out, end, a, PI, f)?;
            }
        }
        Ok(())
    }

    fn draw(&mut self, path: &Poly, tangent: Option<Point>, f: &mut Fuel) -> Result<()> {
        let Some(&first) = path.pts.first() else {
            return Ok(());
        };
        let mut out = Poly::default();
        if path.tangents.is_empty() {
            let u = tangent.unwrap_or(Point(1., 0.)) * self.radius;
            let v = normal(u);
            match self.style.cap {
                Cap::Butt => return Ok(()),
                Cap::Round => self.round(&mut out, first, u, TAU, f)?,
                Cap::Square => {
                    for p in [first - u - v, first + u - v, first + u + v, first - u + v] {
                        out.add(p, f)?;
                    }
                }
            }
        } else {
            self.side(&mut out, path, false, f)?;
            if path.closed {
                self.pieces.push(core::mem::take(&mut out), f)?;
            }
            self.side(&mut out, path, true, f)?;
        }
        self.pieces.push(out, f)?;
        Ok(())
    }
    fn dashed(&mut self, poly: &Poly, period: f64, f: &mut Fuel) -> Result<()> {
        let dash = self.style.dash;
        let mut offset = self.style.offset.abs();
        let mut unit = period;
        while unit <= offset * 0.5 && unit + unit <= offset {
            f.step(1)?;
            unit += unit;
        }
        while unit >= period {
            f.step(1)?;
            if offset >= unit {
                offset -= unit;
            }
            unit *= 0.5;
        }
        if self.style.offset < 0. && offset > 0. {
            offset = period - offset;
        }
        let mut i = 0;
        while offset > 0. && offset >= dash[i % dash.len()] {
            f.step(1)?;
            offset -= dash[i % dash.len()];
            i += 1;
        }
        let mut left = dash[i % dash.len()] - offset;
        if poly.tangents.is_empty() {
            return if i % 2 == 0 {
                self.draw(poly, None, f)
            } else {
                Ok(())
            };
        }
        let mut run = Poly::default();
        let mut seam = None;
        let pts = &poly.pts;
        let precision = Precision {
            tol: self.tol,
            radius: self.radius,
        };
        let mut direction = None;
        for (j, &[u, v]) in poly.tangents.iter().enumerate() {
            let (a, b) = (pts[j], pts[j + 1]);
            let len = (b - a).len();
            let mut pos = 0.;
            while pos < len {
                f.step(1)?;
                let step = left.min(len - pos);
                let end = if step == len - pos { len } else { pos + step };
                if step > 0. && end <= pos {
                    return Err(BudgetError::StepsExhausted.into());
                }
                if i % 2 == 0 {
                    let at = |s: f64| if s == len { b } else { a.lerp(b, s / len) };
                    let tangent = |s: f64| {
                        if s == 0. {
                            u
                        } else if s == len {
                            v
                        } else {
                            u.lerp(v, s / len).unit()
                        }
                    };
                    let start = tangent(pos);
                    if run.pts.is_empty() {
                        direction = Some(start);
                        run.add(at(pos), f)?;
                    }
                    run.segment(at(end), Some([start, tangent(end)]), precision, f)?;
                }
                pos = end;
                left -= step;
                if left == 0. {
                    if !run.pts.is_empty() {
                        if poly.closed && seam.is_none() && run.pts.first() == pts.first() {
                            seam = Some((core::mem::take(&mut run), direction));
                        } else {
                            self.draw(&run, direction, f)?;
                            run = Poly::default();
                        }
                    }
                    i += 1;
                    left = dash[i % dash.len()];
                }
            }
        }
        if let Some((first, start)) = seam {
            if run.pts.last() == pts.first() {
                for (&p, &dirs) in first.pts[1..].iter().zip(first.tangents.iter()) {
                    run.segment(p, Some(dirs), precision, f)?;
                }
            } else {
                self.draw(&first, start, f)?;
            }
        }
        run.closed = poly.closed && run.pts.first() == run.pts.last();
        self.draw(&run, direction, f)
    }
}
