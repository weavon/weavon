use super::*;
use crate::blend::mul;
use core::f64::consts::TAU;

/// Straight sRGB input with alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u8, pub u8, pub u8, pub u8);
impl Color {
    pub const TRANSPARENT: Self = Self(0, 0, 0, 0);
    pub const BLACK: Self = Self(0, 0, 0, 255);
    pub const WHITE: Self = Self(255, 255, 255, 255);
    pub fn cmyk(c: u8, m: u8, y: u8, k: u8) -> Self {
        let channel = |x| mul(255 - x, 255 - k);
        Self(channel(c), channel(m), channel(y), 255)
    }
    pub fn premultiplied(self) -> [u8; 4] {
        let Self(r, g, b, a) = self;
        [mul(r, a), mul(g, a), mul(b, a), a]
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Spread {
    #[default]
    Pad,
    Repeat,
    Reflect,
}
impl Spread {
    fn map(self, t: f64) -> f64 {
        match self {
            Self::Pad => t.clamp(0., 1.),
            Self::Repeat => t - floor(t),
            Self::Reflect => 1. - (t - 2. * floor(t / 2.) - 1.).abs(),
        }
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    #[default]
    Srgb,
    Linear,
}
#[derive(Debug, Clone, Copy)]
pub struct Stop(pub f64, pub Color);
#[derive(Debug, Clone, Copy)]
pub enum Gradient {
    Linear(Point, Point),
    Radial {
        start: Point,
        r0: f64,
        end: Point,
        r1: f64,
    },
    Conic {
        center: Point,
        angle: f64,
    },
}
#[derive(Debug, Clone, Copy)]
pub enum Paint<'a> {
    Solid(Color),
    Gradient {
        kind: Gradient,
        stops: &'a [Stop],
        spread: Spread,
        space: Space,
    },
    /// PDF Type 6 patches are transparent outside their boundaries.
    Mesh(&'a [CoonsPatch], Space),
    /// Extend a single patch along its two parameter axes.
    Patch {
        patch: &'a CoonsPatch,
        spread: Spread,
        space: Space,
    },
}
impl From<Color> for Paint<'_> {
    fn from(c: Color) -> Self {
        Self::Solid(c)
    }
}
/// Each 1/4096 interval contains at most one byte transition, even at the 12.92 slope.
const THRESHOLDS: [f64; 256] = {
    let mut thresholds = [2.; 256];
    let mut i = 0;
    while i < 255 {
        let s = (i as f64 + 0.5) / 255.;
        thresholds[i] = if s <= 0.04045 {
            s / 12.92
        } else {
            let b = (s + 0.055) / 1.055;
            let square = b * b;
            let mut root = 1.;
            let mut j = 0;
            while j < 16 {
                root = (4. * root + square / (root * root * root * root)) / 5.;
                j += 1;
            }
            square * root
        };
        i += 1;
    }
    thresholds
};
static LOW: [u8; 4096] = {
    let mut bytes = [0; 4096];
    let mut i = 0;
    let mut code = 0;
    while i < bytes.len() {
        if i as f64 / 4096. >= THRESHOLDS[code] {
            code += 1;
        }
        bytes[i] = code as u8;
        i += 1;
    }
    bytes
};

fn opaque_linear(value: f64) -> u8 {
    let low = LOW[((value * 4096.) as usize).min(4095)];
    let threshold = THRESHOLDS[usize::from(low)];
    if (value - threshold).abs() < 1e-14 {
        return byte(math::linear_to_srgb(value));
    }
    low + u8::from(value >= threshold)
}

/// For each octave from 2^-9 to 1, store 64 pairs (1 / midpoint, midpoint^(5/12)).
const TRANSFER_BASE: u64 = (1023 - 9) << 6;
static TRANSFER: [(f64, f64); 9 * 64] = {
    let mut table = [(0., 0.); 9 * 64];
    let mut i = 0;
    while i < table.len() {
        let x = f64::from_bits(((TRANSFER_BASE + i as u64) << 46) + (1 << 45));
        let x5 = x * x * x * x * x;
        let mut root = 1.;
        let mut j = 0;
        while j < 48 {
            let r2 = root * root;
            let r4 = r2 * r2;
            root = (11. * root + x5 / (r4 * r4 * r2 * root)) / 12.;
            j += 1;
        }
        table[i] = (1. / x, root);
        i += 1;
    }
    table
};

/// Expand (1 + t)^(5/12) for |t| < 1/128. Use the full transfer at a rounding boundary.
fn encode_linear(value: f64, alpha: f64) -> u8 {
    let x = (value / alpha).clamp(0., 1.);
    if !(0.0031308..1.).contains(&x) {
        return byte(alpha * if x >= 1. { 1. } else { 12.92 * x });
    }
    let (inv, power) = TRANSFER[((x.to_bits() >> 46) - TRANSFER_BASE) as usize];
    let t = x * inv - 1.;
    let factor = 1.
        + t * (5. / 12.) * (1. - t * (7. / 24.) * (1. - t * (19. / 36.) * (1. - t * (31. / 48.))));
    let scaled = alpha * (1.055 * power * factor - 0.055) * 255. + 0.5;
    if (scaled + 1e-8) as u8 != (scaled - 1e-8) as u8 {
        return byte(alpha * math::linear_to_srgb(x));
    }
    scaled as u8
}
fn interpolate<const N: usize, const STRAIGHT: bool>(
    colors: [Color; N],
    weights: [f64; N],
    space: Space,
) -> [u8; 4] {
    let mut rgb = [0.; 3];
    let mut alpha = 0.;
    for (Color(r, g, b, a), w) in colors.into_iter().zip(weights) {
        let k = w * f64::from(a) / 255.;
        alpha += k;
        let k = if STRAIGHT { w } else { k };
        for (channel, x) in rgb.iter_mut().zip([r, g, b]) {
            *channel += k * match space {
                Space::Srgb => f64::from(x) / 255.,
                Space::Linear => math::srgb8_to_linear(x),
            };
        }
    }
    if alpha <= 0. {
        return [0; 4];
    }
    if STRAIGHT {
        rgb = rgb.map(|v| v * alpha);
    }
    let [r, g, b] = match space {
        Space::Srgb => rgb.map(byte),
        Space::Linear if alpha == 1. => rgb.map(opaque_linear),
        Space::Linear => rgb.map(|x| encode_linear(x, alpha)),
    };
    [r, g, b, byte(alpha)]
}
impl Gradient {
    fn parameter(self, p: Point) -> Option<f64> {
        match self {
            Self::Linear(a, b) => {
                let d = b - a;
                Some(if a == b {
                    1.
                } else {
                    (p - a).dot(d) / d.dot(d)
                })
            }
            Self::Conic { center, angle } => {
                let v = p - center;
                let t = (math::atan2(v.1, v.0) - angle) / TAU;
                Some(t - floor(t))
            }
            Self::Radial { start, r0, end, r1 } => {
                let v = p - start;
                let d = end - start;
                let r = r1 - r0;
                let a = d.dot(d) - r * r;
                let b = v.dot(d) + r * r0;
                let c = v.dot(v) - r0 * r0;
                if a == 0. {
                    if b == 0. {
                        return (c == 0.).then_some(0.);
                    }
                    let t = c / (2. * b);
                    return (r0 + r * t >= 0.).then_some(t);
                }
                let det = b * b - a * c;
                if det < 0. {
                    return None;
                }
                let root = math::sqrt(det);
                let q = if b >= 0. { b + root } else { b - root };
                let x = q / a;
                let y = if q == 0. { x } else { c / q };
                [x.max(y), x.min(y)].into_iter().find(|&t| r0 + r * t >= 0.)
            }
        }
    }
}
impl Paint<'_> {
    pub(crate) fn cost(self, f: &mut Fuel) -> Result<usize> {
        match self {
            Self::Solid(_) => Ok(1),
            Self::Gradient {
                kind, stops, space, ..
            } => {
                f.step(stops.len())?;
                if stops.is_empty()
                    || stops.iter().any(|s| !s.0.is_finite())
                    || stops.windows(2).any(|w| w[0].0 > w[1].0)
                {
                    return Err(Error::Paint);
                }
                match kind {
                    Gradient::Linear(a, b) => {
                        a.valid()?;
                        b.valid()?;
                    }
                    Gradient::Conic { center, angle } => {
                        center.valid()?;
                        if !angle.is_finite() {
                            return Err(Error::Paint);
                        }
                    }
                    Gradient::Radial { start, r0, end, r1 } => {
                        start.valid()?;
                        end.valid()?;
                        if !(0.0..=1e9).contains(&r0) || !(0.0..=1e9).contains(&r1) {
                            return Err(Error::Paint);
                        }
                    }
                }
                Ok(2 + stops.len().ilog2() as usize + 3 * usize::from(space == Space::Linear))
            }
            Self::Patch { patch, space, .. } => {
                Self::Mesh(core::slice::from_ref(patch), space).cost(f)
            }
            Self::Mesh(patches, space) => {
                f.step(patches.len())?;
                for patch in patches {
                    for p in patch.boundary {
                        p.valid()?;
                    }
                }
                Ok(1 + patches.len() * 64 + 3 * usize::from(space == Space::Linear))
            }
        }
    }
    pub fn sample(self, p: Point, f: &mut Fuel) -> Result<[u8; 4]> {
        let n = self.cost(f)?;
        f.step(n)?;
        Ok(self.pixel::<false>(p.valid()?))
    }
    pub(crate) fn pixel<const STRAIGHT: bool>(self, p: Point) -> [u8; 4] {
        match self {
            Self::Solid(c) => c.premultiplied(),
            Self::Gradient {
                kind,
                stops,
                spread,
                space,
            } => {
                let Some(t) = kind.parameter(p).filter(|v| v.is_finite()) else {
                    return [0; 4];
                };
                if spread == Spread::Pad && t < stops[0].0 {
                    return stops[0].1.premultiplied();
                }
                let t = spread.map(t);
                let i = stops.partition_point(|s| s.0 <= t);
                if i == 0 {
                    return stops[0].1.premultiplied();
                }
                if i == stops.len() {
                    return stops[i - 1].1.premultiplied();
                }
                let Stop(a, x) = stops[i - 1];
                let Stop(b, y) = stops[i];
                let u = (t - a) / (b - a);
                interpolate::<2, STRAIGHT>([x, y], [1. - u, u], space)
            }
            Self::Mesh(patches, space) => patches
                .iter()
                .rev()
                .find_map(|patch| patch.sample(p, None, space))
                .unwrap_or([0; 4]),
            Self::Patch {
                patch,
                spread,
                space,
            } => patch.sample(p, Some(spread), space).unwrap_or([0; 4]),
        }
    }
}

/// Twelve consecutive cubic boundary points in PDF Type 6 order.
/// Colors correspond to boundary indices 0, 3, 6 and 9.
#[derive(Clone, Copy, Debug)]
pub struct CoonsPatch {
    pub boundary: [Point; 12],
    pub colors: [Color; 4],
}
fn curve([a, b, c, d]: [Point; 4], t: f64) -> (Point, Point) {
    let p = a.lerp(b, t).lerp(b.lerp(c, t), t);
    let q = b.lerp(c, t).lerp(c.lerp(d, t), t);
    (p.lerp(q, t), (q - p) * 3.)
}
impl CoonsPatch {
    fn eval(&self, u: f64, v: f64) -> (Point, Point, Point) {
        let [a, b, c, d, e, f, g, h, i, j, k, l] = self.boundary;
        let (top, du0) = curve([a, b, c, d], u);
        let (bottom, du1) = curve([j, i, h, g], u);
        let (left, dv0) = curve([a, l, k, j], v);
        let (right, dv1) = curve([d, e, f, g], v);
        let p = top.lerp(bottom, v) + left.lerp(right, u) - a.lerp(d, u).lerp(j.lerp(g, u), v);
        let du = du0.lerp(du1, v) + right - left - (d - a).lerp(g - j, v);
        let dv = dv0.lerp(dv1, u) + bottom - top - (j - a).lerp(g - d, u);
        (p, du, dv)
    }
    pub fn point(&self, u: f64, v: f64) -> Point {
        self.eval(u, v).0
    }
    fn sample(&self, p: Point, spread: Option<Spread>, space: Space) -> Option<[u8; 4]> {
        for (mut u, mut v) in [(0.5, 0.5), (0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)] {
            for _ in 0..12 {
                let (q, a, b) = self.eval(u, v);
                let diff = p - q;
                if diff.dot(diff) < 1e-12 {
                    if spread.is_none()
                        && (!(-1e-8..=1.00000001).contains(&u)
                            || !(-1e-8..=1.00000001).contains(&v))
                    {
                        break;
                    }
                    let extend = spread.unwrap_or(Spread::Pad);
                    let u = extend.map(u);
                    let v = extend.map(v);
                    return Some(interpolate::<4, false>(
                        self.colors,
                        [(1. - u) * (1. - v), u * (1. - v), u * v, (1. - u) * v],
                        space,
                    ));
                }
                let det = a.cross(b);
                if det == 0. {
                    break;
                }
                u += diff.cross(b) / det;
                v += a.cross(diff) / det;
                if spread.is_none() && (u.abs() > 4. || v.abs() > 4.) {
                    break;
                }
            }
        }
        None
    }
}
