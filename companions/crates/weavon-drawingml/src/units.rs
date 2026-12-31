use crate::{DrawingError::InvalidGeometry, Result};
pub(crate) const LIMIT: i64 = 27_273_042_316_900;
pub(crate) const ONE: i128 = 65536;
pub(crate) type Rect = [i64; 4];
pub(crate) type Point = (i64, i64);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Emu(i64);
impl Emu {
    pub const PER_POINT: i64 = 12700;
    pub const MAX: Self = Self(LIMIT);
    pub const MIN: Self = Self(-LIMIT);
    pub fn new(x: i64) -> Option<Self> {
        (-LIMIT..=LIMIT).contains(&x).then_some(Self(x))
    }
    pub const fn get(self) -> i64 {
        self.0
    }
    pub fn checked_add(self, other: Self) -> Option<Self> {
        Self::new(self.0 + other.0)
    }
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        Self::new(self.0 - other.0)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Angle60k(i32);
impl Angle60k {
    pub fn new(raw: i64) -> Self {
        Self(raw.rem_euclid(21600000) as i32)
    }
    pub const fn get(self) -> i32 {
        self.0
    }
    pub fn sin_cos(self) -> (f64, f64) {
        weavon_base::math::sin_cos_degrees(self.0 as f64 / 60000.)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fixed16(pub(crate) i128);
impl Fixed16 {
    pub const ONE: Self = Self(ONE);
    pub fn new(n: i64) -> Self {
        Self(n as i128 * ONE)
    }
    pub(crate) fn from_real(n: f64) -> Self {
        let v = n * ONE as f64;
        Self((v + 0.5f64.copysign(v)) as i128)
    }
    pub fn raw(self) -> i128 {
        self.0
    }
    pub fn rounded(self) -> i64 {
        let whole = self.0 / ONE;
        let fraction = self.0 % ONE;
        (whole + div_round(fraction, ONE)).clamp(i64::MIN as i128, i64::MAX as i128) as i64
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectEmu {
    pub x: Emu,
    pub y: Emu,
    pub width: Emu,
    pub height: Emu,
}
impl RectEmu {
    pub fn new([x, y, w, h]: Rect) -> Option<Self> {
        if w < 0 || h < 0 {
            return None;
        }
        Some(Self {
            x: Emu::new(x)?,
            y: Emu::new(y)?,
            width: Emu::new(w)?,
            height: Emu::new(h)?,
        })
    }
    pub fn array(self) -> Rect {
        [self.x.0, self.y.0, self.width.0, self.height.0]
    }
}
pub(crate) fn frame((w, h): Point) -> Result<Rect> {
    RectEmu::new([0, 0, w, h])
        .map(RectEmu::array)
        .ok_or(InvalidGeometry("frame size"))
}
pub(crate) fn div_round(x: i128, d: i128) -> i128 {
    (x + x.signum() * (d / 2)) / d
}
pub(crate) fn round(x: f64) -> i64 {
    (x + 0.5f64.copysign(x)) as i64
}
pub(crate) fn union([x, y, w, h]: Rect, [l, t, a, b]: Rect) -> Rect {
    let (u, v) = (x.min(l), y.min(t));
    [u, v, (x + w).max(l + a) - u, (y + h).max(t + b) - v]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Matrix2D(pub(crate) [i128; 6]);
impl Matrix2D {
    pub const IDENTITY: Self = Self([Self::S, 0, 0, Self::S, 0, 0]);
    pub(crate) const S: i128 = 1 << 36;
    pub fn translation(x: i64, y: i64) -> Self {
        Self([
            Self::S,
            0,
            0,
            Self::S,
            x as i128 * Self::S,
            y as i128 * Self::S,
        ])
    }
    pub fn compose(self, other: Self) -> Result<Self> {
        let [a, b, c, d, e, g] = self.0;
        let [h, i, j, k, l, m] = other.0;
        let product = |p: i128, q: i128, r: i128, s: i128, t: i128| -> Result<i128> {
            let x = p
                .checked_mul(q)
                .and_then(|n| n.checked_add(r.checked_mul(s)?))
                .ok_or(InvalidGeometry("matrix product"))?;
            (x / Self::S)
                .checked_add(t)
                .ok_or(InvalidGeometry("matrix offset"))
        };
        Ok(Self([
            product(a, h, c, i, 0)?,
            product(b, h, d, i, 0)?,
            product(a, j, c, k, 0)?,
            product(b, j, d, k, 0)?,
            product(a, l, c, m, e)?,
            product(b, l, d, m, g)?,
        ]))
    }
    pub fn point(self, x: i64, y: i64) -> Result<Point> {
        let [a, b, c, d, e, g] = self.0;
        let axis = |p: i128, q: i128, t: i128| {
            let v = p
                .checked_mul(x as i128)?
                .checked_add(q.checked_mul(y as i128)?)?
                .checked_add(t)?;
            if v.unsigned_abs() > (LIMIT as i128 * Self::S) as u128 {
                return None;
            }
            Some(div_round(v, Self::S) as i64)
        };
        Ok((
            axis(a, c, e).ok_or(InvalidGeometry("x coordinate"))?,
            axis(b, d, g).ok_or(InvalidGeometry("y coordinate"))?,
        ))
    }
    pub fn bounds(self, [x, y, w, h]: Rect) -> Result<Rect> {
        let r = x.checked_add(w).ok_or(InvalidGeometry("right edge"))?;
        let b = y.checked_add(h).ok_or(InvalidGeometry("bottom edge"))?;
        let (u, v) = self.point(x, y)?;
        let mut out = [u, v, 0, 0];
        for (i, j) in [(r, y), (x, b), (r, b)] {
            let (p, q) = self.point(i, j)?;
            out = union(out, [p, q, 0, 0]);
        }
        Ok(out)
    }
}
