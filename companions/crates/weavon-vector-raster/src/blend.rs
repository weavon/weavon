use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operator {
    Clear,
    Source,
    Destination,
    #[default]
    SourceOver,
    DestinationOver,
    SourceIn,
    DestinationIn,
    SourceOut,
    DestinationOut,
    SourceAtop,
    DestinationAtop,
    Xor,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Composite {
    pub operator: Operator,
    pub blend: Blend,
    pub opacity: u8,
}
impl Default for Composite {
    fn default() -> Self {
        Self {
            operator: Operator::SourceOver,
            blend: Blend::Normal,
            opacity: 255,
        }
    }
}

fn lum([r, g, b]: [f64; 3]) -> f64 {
    0.3 * r + 0.59 * g + 0.11 * b
}
fn limits([r, g, b]: [f64; 3]) -> (f64, f64) {
    (r.min(g).min(b), r.max(g).max(b))
}
fn sat(c: [f64; 3]) -> f64 {
    let (a, b) = limits(c);
    b - a
}
fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let (a, b) = limits(c);
    if a == b {
        [0.; 3]
    } else {
        c.map(|x| (x - a) * s / (b - a))
    }
}
fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    let c = c.map(|x| x + d);
    let (a, b) = limits(c);
    if a < 0. {
        c.map(|x| l + (x - l) * l / (l - a))
    } else if b > 1. {
        c.map(|x| l + (x - l) * (1. - l) / (b - l))
    } else {
        c
    }
}
fn hard(b: f64, s: f64) -> f64 {
    if s <= 0.5 {
        2. * b * s
    } else {
        1. - 2. * (1. - b) * (1. - s)
    }
}
impl Blend {
    /// Evaluate the blend function on straight RGB triples in the unit interval.
    pub fn apply(self, back: [f64; 3], src: [f64; 3]) -> [f64; 3] {
        use Blend::*;
        match self {
            Hue => set_lum(set_sat(src, sat(back)), lum(back)),
            Saturation => set_lum(set_sat(back, sat(src)), lum(back)),
            Color => set_lum(src, lum(back)),
            Luminosity => set_lum(back, lum(src)),
            _ => core::array::from_fn(|i| {
                let b = back[i];
                let s = src[i];
                match self {
                    Multiply => b * s,
                    Screen => b + s - b * s,
                    Overlay => hard(s, b),
                    Darken => b.min(s),
                    Lighten => b.max(s),
                    ColorDodge => {
                        if b == 0. {
                            0.
                        } else if s == 1. {
                            1.
                        } else {
                            (b / (1. - s)).min(1.)
                        }
                    }
                    ColorBurn => {
                        if b == 1. {
                            1.
                        } else if s == 0. {
                            0.
                        } else {
                            1. - ((1. - b) / s).min(1.)
                        }
                    }
                    HardLight => hard(b, s),
                    SoftLight => {
                        if s <= 0.5 {
                            b - (1. - 2. * s) * b * (1. - b)
                        } else {
                            let d = if b <= 0.25 {
                                ((16. * b - 12.) * b + 4.) * b
                            } else {
                                math::sqrt(b)
                            };
                            b + (2. * s - 1.) * (d - b)
                        }
                    }
                    Difference => (b - s).abs(),
                    Exclusion => b + s - 2. * b * s,
                    _ => s,
                }
            }),
        }
    }
}
pub(crate) fn mix(a: [u8; 4], b: [u8; 4], t: u8) -> [u8; 4] {
    if t == 255 {
        return b;
    }
    let t = u32::from(t);
    core::array::from_fn(|i| {
        ((u32::from(a[i]) * (255 - t) + u32::from(b[i]) * t + 127) / 255) as u8
    })
}
pub(crate) fn mul(x: u8, y: u8) -> u8 {
    ((u16::from(x) * u16::from(y) + 127) / 255) as u8
}
impl Composite {
    /// Both arguments and the returned pixel are premultiplied RGBA8.
    pub fn apply(self, dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
        use Operator::*;
        let sa = f64::from(src[3]) / 255. * (f64::from(self.opacity) / 255.);
        let da = f64::from(dst[3]) / 255.;
        if self.operator == SourceOver && self.blend == Blend::Normal && sa == 1. {
            return src;
        }
        let (fs, fd) = match self.operator {
            Clear => (0., 0.),
            Source => (1., 0.),
            Destination => (0., 1.),
            SourceOver => (1., 1. - sa),
            DestinationOver => (1. - da, 1.),
            SourceIn => (da, 0.),
            DestinationIn => (0., sa),
            SourceOut => (1. - da, 0.),
            DestinationOut => (0., 1. - sa),
            SourceAtop => (da, 1. - sa),
            DestinationAtop => (1. - da, sa),
            Xor => (1. - da, 1. - sa),
        };
        let rgb = |p: [u8; 4]| core::array::from_fn(|i| f64::from(p[i]) / f64::from(p[3].max(1)));
        let s = rgb(src);
        let b = self.blend.apply(rgb(dst), s);
        let mut out = [0; 4];
        out[3] = byte(sa * fs + da * fd);
        for i in 0..3 {
            let c = s[i] + da * (b[i] - s[i]);
            out[i] = byte(sa * fs * c + fd * f64::from(dst[i]) / 255.).min(out[3]);
        }
        out
    }
}
