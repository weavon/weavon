use std::rc::Rc;

use crate::shield::color::Rgb;

use super::font::Font;
use super::geometry::{Area, IDENTITY, Matrix};
use super::space::{Base, Space};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum BlendMode {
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

impl BlendMode {
    pub(super) fn named(name: &str) -> Option<Self> {
        Some(weavon_ast::match_name! { name,
            "Normal" | "Compatible" => Self::Normal,
            "Multiply" => Self::Multiply,
            "Screen" => Self::Screen,
            "Overlay" => Self::Overlay,
            "Darken" => Self::Darken,
            "Lighten" => Self::Lighten,
            "ColorDodge" => Self::ColorDodge,
            "ColorBurn" => Self::ColorBurn,
            "HardLight" => Self::HardLight,
            "SoftLight" => Self::SoftLight,
            "Difference" => Self::Difference,
            "Exclusion" => Self::Exclusion,
            "Hue" => Self::Hue,
            "Saturation" => Self::Saturation,
            "Color" => Self::Color,
            "Luminosity" => Self::Luminosity,
            _ => return None,
        })
    }

    /// Computes the PDF blend color `B(backdrop, source)` (ISO 32000-1, clause
    /// 11.3.5, Tables 136 and 137).
    pub(super) fn blend(self, backdrop: Rgb, source: Rgb) -> Rgb {
        let sep = |f: fn(f32, f32) -> f32| {
            Rgb::new(
                f(backdrop.red, source.red),
                f(backdrop.green, source.green),
                f(backdrop.blue, source.blue),
            )
        };
        match self {
            Self::Normal => source,
            Self::Multiply => sep(|b, s| b * s),
            Self::Screen => sep(|b, s| b + s - b * s),
            Self::Overlay => sep(|b, s| hard_light(s, b)),
            Self::Darken => sep(f32::min),
            Self::Lighten => sep(f32::max),
            Self::ColorDodge => sep(|b, s| {
                if b <= 0.0 {
                    0.0
                } else if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }),
            Self::ColorBurn => sep(|b, s| {
                if b >= 1.0 {
                    1.0
                } else if s <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - b) / s).min(1.0)
                }
            }),
            Self::HardLight => sep(hard_light),
            Self::SoftLight => sep(|b, s| {
                if s <= 0.5 {
                    b - (1.0 - 2.0 * s) * b * (1.0 - b)
                } else {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
            }),
            Self::Difference => sep(|b, s| (b - s).abs()),
            Self::Exclusion => sep(|b, s| b + s - 2.0 * b * s),
            Self::Hue => set_lum(set_sat(source, sat(backdrop)), lum(backdrop)),
            Self::Saturation => set_lum(set_sat(backdrop, sat(source)), lum(backdrop)),
            Self::Color => set_lum(source, lum(backdrop)),
            Self::Luminosity => set_lum(backdrop, lum(source)),
        }
    }
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        2.0 * b * s
    } else {
        1.0 - 2.0 * (1.0 - b) * (1.0 - s)
    }
}

fn lum(c: Rgb) -> f32 {
    0.3 * c.red + 0.59 * c.green + 0.11 * c.blue
}

fn sat(c: Rgb) -> f32 {
    c.red.max(c.green).max(c.blue) - c.red.min(c.green).min(c.blue)
}

fn set_lum(c: Rgb, l: f32) -> Rgb {
    let d = l - lum(c);
    let (mut r, mut g, mut b) = (c.red + d, c.green + d, c.blue + d);
    let n = r.min(g).min(b);
    let x = r.max(g).max(b);
    if n < 0.0 && l > n {
        let scale = l / (l - n);
        r = l + (r - l) * scale;
        g = l + (g - l) * scale;
        b = l + (b - l) * scale;
    }
    if x > 1.0 && x > l {
        let scale = (1.0 - l) / (x - l);
        r = l + (r - l) * scale;
        g = l + (g - l) * scale;
        b = l + (b - l) * scale;
    }
    Rgb::new(r, g, b)
}

fn set_sat(c: Rgb, s: f32) -> Rgb {
    let mut ch = [c.red, c.green, c.blue];
    let mut order = [0usize, 1, 2];
    for (a, b) in [(0, 1), (1, 2), (0, 1)] {
        if ch[order[a]].total_cmp(&ch[order[b]]).is_gt() {
            order.swap(a, b);
        }
    }
    let [lo, mid, hi] = order;
    if ch[hi] > ch[lo] {
        ch[mid] = (ch[mid] - ch[lo]) * s / (ch[hi] - ch[lo]);
        ch[hi] = s;
    } else {
        ch[mid] = 0.0;
        ch[hi] = 0.0;
    }
    ch[lo] = 0.0;
    Rgb::new(ch[0], ch[1], ch[2])
}

#[derive(Debug, Clone)]
pub(super) struct Graphics {
    pub(super) ctm: Matrix,
    pub(super) fill: Option<Rgb>,
    pub(super) stroke: Option<Rgb>,
    pub(super) fill_space: Space,
    pub(super) stroke_space: Space,
    pub(super) fill_alpha: f64,
    pub(super) stroke_alpha: f64,
    pub(super) blend: BlendMode,
    pub(super) clip: Option<Area>,
    pub(super) font: Option<Rc<Font>>,
    pub(super) size: f64,
    pub(super) render: u8,
    pub(super) char_space: f64,
    pub(super) word_space: f64,
    pub(super) scale: f64,
    pub(super) leading: f64,
    pub(super) rise: f64,
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            ctm: IDENTITY,
            fill: Some(Rgb::new(0.0, 0.0, 0.0)),
            stroke: Some(Rgb::new(0.0, 0.0, 0.0)),
            fill_space: Space::Device(Base::Gray),
            stroke_space: Space::Device(Base::Gray),
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            blend: BlendMode::Normal,
            clip: None,
            font: None,
            size: 0.0,
            render: 0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        }
    }
}

/// The least opacity of a paint that hides what is under it.
const OPAQUE: f32 = 0.9;

#[derive(Clone, Copy)]
pub(super) enum Paint {
    Color(Rgb, BlendMode),
    Unknown,
    /// An image, with its object number and its pixels for each point of the
    /// page.
    Image {
        number: u32,
        density: f32,
    },
}

impl Paint {
    pub(super) fn covers(self) -> bool {
        match self {
            Paint::Color(color, _) => color.alpha >= OPAQUE,
            Paint::Image { .. } => true,
            Paint::Unknown => false,
        }
    }
}
