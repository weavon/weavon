use super::*;
use core::ops::{Add, Mul, Sub};

const ERROR: f64 = 0.004;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point(pub f64, pub f64);
impl Add for Point {
    type Output = Self;
    fn add(self, p: Self) -> Self {
        Self(self.0 + p.0, self.1 + p.1)
    }
}
impl Sub for Point {
    type Output = Self;
    fn sub(self, p: Self) -> Self {
        Self(self.0 - p.0, self.1 - p.1)
    }
}
impl Mul<f64> for Point {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self(self.0 * k, self.1 * k)
    }
}
impl Point {
    pub(crate) fn dot(self, p: Self) -> f64 {
        self.0 * p.0 + self.1 * p.1
    }
    pub(crate) fn cross(self, p: Self) -> f64 {
        self.0 * p.1 - self.1 * p.0
    }
    pub(crate) fn len(self) -> f64 {
        math::sqrt(self.dot(self))
    }
    pub(crate) fn unit(self) -> Self {
        let len = self.len();
        if len > 0. {
            Point(self.0 / len, self.1 / len)
        } else {
            Point::default()
        }
    }
    pub(crate) fn valid(self) -> Result<Self> {
        if self.0.abs() <= 1e9 && self.1.abs() <= 1e9 {
            Ok(self)
        } else {
            Err(Error::Geometry)
        }
    }
    pub(crate) fn lerp(self, p: Self, k: f64) -> Self {
        self + (p - self) * k
    }
}
/// Maps (x, y) to (ax + cy + e, bx + dy + f).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f64; 6]);
impl Default for Affine {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Affine {
    pub const IDENTITY: Self = Self([1., 0., 0., 1., 0., 0.]);
    pub fn scale(x: f64, y: f64) -> Self {
        Self([x, 0., 0., y, 0., 0.])
    }
    pub fn translate(x: f64, y: f64) -> Self {
        Self([1., 0., 0., 1., x, y])
    }
    pub fn rotate(radians: f64) -> Self {
        let (s, c) = math::sin_cos(radians);
        Self([c, s, -s, c, 0., 0.])
    }
    pub fn map(self, p: Point) -> Point {
        let [a, b, c, d, e, f] = self.0;
        Point(a * p.0 + c * p.1 + e, b * p.0 + d * p.1 + f)
    }
    /// Apply this transform first, then the argument.
    pub fn then(self, next: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [x, y, z, w, u, v] = next.0;
        Self([
            x * a + z * b,
            y * a + w * b,
            x * c + z * d,
            y * c + w * d,
            x * e + z * f + u,
            y * e + w * f + v,
        ])
    }
    pub(crate) fn tolerance(self) -> Result<f64> {
        if self.0.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
            return Err(Error::Geometry);
        }
        Ok(ERROR / math::sqrt(self.0[..4].iter().map(|v| v * v).sum()).max(1e-15))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    MoveTo(Point),
    LineTo(Point),
    QuadTo(Point, Point),
    CubicTo(Point, Point, Point),
    /// Angles in radians. A connecting line joins the current point to the start.
    Arc {
        center: Point,
        radii: Point,
        rotation: f64,
        start: f64,
        sweep: f64,
    },
    Close,
}
pub fn rectangle(x: f64, y: f64, w: f64, h: f64) -> [Command; 5] {
    use Command::*;
    [
        MoveTo(Point(x, y)),
        LineTo(Point(x + w, y)),
        LineTo(Point(x + w, y + h)),
        LineTo(Point(x, y + h)),
        Close,
    ]
}
pub fn circle(center: Point, r: f64) -> [Command; 2] {
    [
        Command::Arc {
            center,
            radii: Point(r, r),
            rotation: 0.,
            start: 0.,
            sweep: core::f64::consts::TAU,
        },
        Command::Close,
    ]
}

#[derive(Clone, Copy)]
pub(crate) struct Precision {
    pub tol: f64,
    pub radius: f64,
}
impl Precision {
    pub fn fill(tol: f64) -> Self {
        Self { tol, radius: 0. }
    }
    fn close(self, a: Point, b: Point) -> bool {
        let v = b - a;
        let limit = self.tol / 4096.;
        v.dot(v) <= limit * limit
    }
}

#[derive(Default)]
pub(crate) struct Poly {
    pub pts: BoundedVec<Point>,
    pub closed: bool,
    pub tangents: BoundedVec<[Point; 2]>,
    drawn: bool,
}
impl Poly {
    pub fn add(&mut self, p: Point, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        if self.pts.len() >= 1_048_576 {
            return Err(BudgetError::StepsExhausted.into());
        }
        if self.pts.last() != Some(&p) {
            self.pts.push(p.valid()?, f)?;
        }
        Ok(())
    }
    pub fn segment(
        &mut self,
        p: Point,
        tangents: Option<[Point; 2]>,
        precision: Precision,
        f: &mut Fuel,
    ) -> Result<()> {
        self.drawn = true;
        if precision.radius > 0.
            && let Some(&a) = self.pts.last()
        {
            if precision.close(a, p.valid()?) {
                f.step(1)?;
                return Ok(());
            }
            let dirs = tangents.unwrap_or_else(|| [(p - a).unit(); 2]);
            self.tangents.push(dirs, f)?;
        }
        self.add(p, f)
    }
    fn curve(
        &mut self,
        p: [Point; 4],
        precision: Precision,
        depth: u8,
        f: &mut Fuel,
    ) -> Result<()> {
        let Precision { tol, radius } = precision;
        let [a, b, c, d] = p;
        let flat = |p: Point| {
            let chord = d - a;
            let l = chord.dot(chord);
            let t = if l == 0.0 {
                0.0
            } else {
                ((p - a).dot(chord) / l).clamp(0., 1.)
            };
            let v = p - a.lerp(d, t);
            v.dot(v) <= tol * tol
        };
        if flat(b) && flat(c) {
            if radius == 0. {
                return self.segment(d, None, precision, f);
            }
            let chord = (d - a).unit();
            let vectors = [b - a, c - b, d - c];
            let mut dirs = vectors
                .into_iter()
                .filter(|v| v.dot(*v) > 0.)
                .map(Point::unit);
            let u = dirs.next().unwrap_or(chord);
            let v = dirs.next_back().unwrap_or(u);
            let aligned = |dir: Point| {
                let diff = dir - chord;
                radius * diff.dot(diff) <= tol * 0.5
            };
            if (aligned(u) && aligned(v) && dirs.all(aligned))
                || (precision.close(a, b) && precision.close(a, c) && precision.close(a, d))
            {
                return self.segment(d, Some([u, v]), precision, f);
            }
        }
        if depth >= 32 {
            return Err(BudgetError::DepthExceeded.into());
        }
        f.step(1)?;
        f.enter()?;
        let ab = (a + b) * 0.5;
        let bc = (b + c) * 0.5;
        let cd = (c + d) * 0.5;
        let x = (ab + bc) * 0.5;
        let y = (bc + cd) * 0.5;
        let z = (x + y) * 0.5;
        let result = self
            .curve([a, ab, x, z], precision, depth + 1, f)
            .and_then(|()| self.curve([z, y, cd, d], precision, depth + 1, f));
        f.leave()?;
        result
    }
    pub fn arc(
        &mut self,
        center: Point,
        r: Point,
        angles: [f64; 3],
        precision: Precision,
        f: &mut Fuel,
    ) -> Result<()> {
        let Precision { tol, radius } = precision;
        let [rotation, start, sweep] = angles;
        center.valid()?;
        r.valid()?;
        if r.0 < 0. || r.1 < 0. || angles.iter().any(|v| !v.is_finite() || v.abs() > 1e6) {
            return Err(Error::Geometry);
        }
        let major = r.0.max(r.1);
        let minor = r.0.min(r.1);
        let ratio = if minor > 0. && radius > 0. {
            major / minor
        } else {
            0.
        };
        let steps_per_radian =
            math::sqrt(((major + radius * ratio * ratio) / (8. * tol)).max(512.));
        let n = 1u64.saturating_add((sweep.abs() * steps_per_radian) as u64);
        if n > 1_000_000 {
            return Err(BudgetError::StepsExhausted.into());
        }
        let (s, c) = math::sin_cos(rotation);
        let mut prev = Point::default();
        for i in 0..=n {
            let angle = if i == n && sweep.abs() == core::f64::consts::TAU {
                start
            } else {
                start + sweep * i as f64 / n as f64
            };
            let (y, x) = math::sin_cos(angle);
            let rotate = |u, v| Point(c * u - s * v, s * u + c * v);
            let p = center + rotate(r.0 * x, r.1 * y);
            if radius > 0. && minor > 0. {
                let tangent = rotate(-r.0 * y, r.1 * x).unit() * sweep.signum();
                self.segment(p, (i != 0).then_some([prev, tangent]), precision, f)?;
                prev = tangent;
            } else {
                self.segment(p, None, precision, f)?;
            }
        }
        Ok(())
    }
}
pub(crate) fn flatten(
    path: &[Command],
    precision: Precision,
    f: &mut Fuel,
) -> Result<BoundedVec<Poly>> {
    use Command::*;
    if path.len() > 1_048_576 {
        return Err(BudgetError::StepsExhausted.into());
    }
    f.step(path.len())?;
    let mut out = BoundedVec::new();
    let mut poly = Poly::default();
    let mut restart = None;
    for &cmd in path {
        if !matches!(cmd, MoveTo(_) | Close)
            && poly.pts.is_empty()
            && let Some(p) = restart
        {
            poly.add(p, f)?;
        }
        match cmd {
            MoveTo(p) => {
                if poly.drawn {
                    out.push(core::mem::take(&mut poly), f)?;
                } else {
                    poly.pts.pop();
                }
                poly.add(p, f)?;
            }
            Arc {
                center,
                radii,
                rotation,
                start,
                sweep,
            } => poly.arc(center, radii, [rotation, start, sweep], precision, f)?,
            Close => {
                if let Some(&p) = poly.pts.first() {
                    restart = Some(p);
                    if poly.drawn || precision.radius > 0. {
                        if precision.radius > 0. && poly.pts.len() > 1 {
                            if precision.close(p, *poly.pts.last().ok_or(Error::Geometry)?) {
                                *poly.pts.last_mut().ok_or(Error::Geometry)? = p;
                            } else {
                                poly.segment(p, None, precision, f)?;
                            }
                        }
                        poly.closed = true;
                        out.push(core::mem::take(&mut poly), f)?;
                    } else {
                        poly.pts.pop();
                    }
                }
            }
            _ => {
                let a = *poly.pts.last().ok_or(Error::Geometry)?;
                match cmd {
                    LineTo(d) => poly.segment(d, None, precision, f)?,
                    QuadTo(b, d) => poly.curve(
                        [
                            a,
                            a.lerp(b.valid()?, 2. / 3.),
                            d.valid()?.lerp(b, 2. / 3.),
                            d,
                        ],
                        precision,
                        0,
                        f,
                    )?,
                    CubicTo(b, c, d) => {
                        poly.curve([a, b.valid()?, c.valid()?, d.valid()?], precision, 0, f)?
                    }
                    _ => return Err(Error::Geometry),
                }
            }
        }
    }
    if poly.drawn {
        out.push(poly, f)?;
    }
    Ok(out)
}
