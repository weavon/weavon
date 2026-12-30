//! Pure-Rust 2D vector scene intermediate representation.
//!
//! Coordinates follow SVG convention: X grows rightward, Y grows downward, and
//! `(0, 0)` is the top-left corner of the viewport.

use std::sync::Arc;

mod group;
mod pattern;

pub(crate) use group::{
    Bounds, Extent, FilterAreas, blur_reach, clipped, grown, intersect, items_bounds, moved,
    rect_bounds, stroked_rect, union,
};
pub use group::{
    CompositeOperator, Filter, FilterEffect, FilterInput, FilterPrimitive, Group, Mask, MaskKind,
};
pub use pattern::Pattern;
pub(crate) use pattern::fit_view_box;

/// A 2D affine transformation matrix `[a, b, c, d, e, f]`.
///
/// Represents the 3×3 matrix:
/// ```text
/// | a  c  e |
/// | b  d  f |
/// | 0  0  1 |
/// ```
/// Mapping `(x, y)` to `(a*x + c*y + e, b*x + d*y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform(pub [f64; 6]);

impl Default for Transform {
    fn default() -> Self {
        Self::identity()
    }
}

impl Transform {
    /// Returns the identity transformation.
    #[must_use]
    pub const fn identity() -> Self {
        Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }

    /// Returns `true` if all matrix entries are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// Returns `true` if this matrix is close to the identity transform.
    #[must_use]
    pub fn is_identity(self) -> bool {
        let [a, b, c, d, e, f] = self.0;
        (a - 1.0).abs() <= 1e-12
            && b.abs() <= 1e-12
            && c.abs() <= 1e-12
            && (d - 1.0).abs() <= 1e-12
            && e.abs() <= 1e-12
            && f.abs() <= 1e-12
    }

    /// Composes `self * rhs` (applying `rhs` first, then `self`).
    #[must_use]
    pub fn multiply(self, rhs: Self) -> Self {
        let [a1, b1, c1, d1, e1, f1] = self.0;
        let [a2, b2, c2, d2, e2, f2] = rhs.0;
        Self([
            a1 * a2 + c1 * b2,
            b1 * a2 + d1 * b2,
            a1 * c2 + c1 * d2,
            b1 * c2 + d1 * d2,
            a1 * e2 + c1 * f2 + e1,
            b1 * e2 + d1 * f2 + f1,
        ])
    }

    pub(crate) fn map_direction(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, ..] = self.0;
        [a * x + c * y, b * x + d * y]
    }

    pub(crate) fn ellipse_half_extents(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, ..] = self.0;
        [(a * x).hypot(c * y), (b * x).hypot(d * y)]
    }

    /// Returns a translation matrix by `(tx, ty)`.
    #[must_use]
    pub const fn translate(tx: f64, ty: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, tx, ty])
    }

    /// Returns a scaling matrix by `(sx, sy)`.
    #[must_use]
    pub const fn scale(sx: f64, sy: f64) -> Self {
        Self([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }

    /// Returns a rotation matrix by `angle_rad` radians (clockwise in Y-down space).
    #[must_use]
    pub fn rotate(angle_rad: f64) -> Self {
        let (s, c) = angle_rad.sin_cos();
        Self([c, s, -s, c, 0.0, 0.0])
    }

    /// Returns a rotation matrix by `angle_rad` radians around `(cx, cy)`.
    #[must_use]
    pub fn rotate_around(angle_rad: f64, cx: f64, cy: f64) -> Self {
        Self::translate(cx, cy)
            .multiply(Self::rotate(angle_rad))
            .multiply(Self::translate(-cx, -cy))
    }

    /// Returns a horizontal skew matrix by `angle_rad` radians.
    #[must_use]
    pub fn skew_x(angle_rad: f64) -> Self {
        Self([1.0, 0.0, angle_rad.tan(), 1.0, 0.0, 0.0])
    }

    /// Returns a vertical skew matrix by `angle_rad` radians.
    #[must_use]
    pub fn skew_y(angle_rad: f64) -> Self {
        Self([1.0, angle_rad.tan(), 0.0, 1.0, 0.0, 0.0])
    }

    /// Applies this transform to point `(x, y)`.
    #[must_use]
    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// Returns the inverse transform, or `None` if the matrix is singular.
    #[must_use]
    pub fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() <= 1e-18 {
            return None;
        }
        let inv = 1.0 / det;
        let ia = d * inv;
        let ib = -b * inv;
        let ic = -c * inv;
        let id = a * inv;
        let ie = -(ia * e + ic * f);
        let if_ = -(ib * e + id * f);
        let out = Self([ia, ib, ic, id, ie, if_]);
        out.is_finite().then_some(out)
    }
}

/// An 8-bit-per-channel straight RGBA color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, where `255` is fully opaque).
    pub a: u8,
}

impl Default for Color {
    fn default() -> Self {
        Self::BLACK
    }
}

impl Color {
    /// Opaque black (`#000000ff`).
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Opaque white (`#ffffffff`).
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Fully transparent black (`#00000000`).
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);

    /// Creates an opaque RGB color.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Creates an RGBA color.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Scales this color's alpha channel by `opacity` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn with_opacity(self, opacity: f64) -> Self {
        let factor = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let a = (f64::from(self.a) * factor).round().clamp(0.0, 255.0) as u8;
        Self { a, ..self }
    }

    /// Parses a CSS/SVG color string (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`,
    /// `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`, `transparent`, or CSS
    /// named colors).
    #[must_use]
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(hex) = trimmed.strip_prefix('#') {
            return parse_hex_color(hex);
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "transparent" {
            return Some(Self::TRANSPARENT);
        }
        if let Some((name, args)) = lower.strip_suffix(')').and_then(|s| s.split_once('(')) {
            return match name {
                "rgb" | "rgba" => parse_color_func(args, rgb_channels),
                "hsl" | "hsla" => parse_color_func(args, hsl_channels),
                _ => None,
            };
        }
        named_css_color(&lower)
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let digits = hex.as_bytes();
    let width = match digits.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut rgba = [255; 4];
    for (channel, pair) in rgba.iter_mut().zip(digits.chunks(width)) {
        let (high, low) = (*pair.first()?, *pair.last()?);
        *channel = (hex_nibble(high)? << 4) | hex_nibble(low)?;
    }
    let [r, g, b, a] = rgba;
    Some(Color::rgba(r, g, b, a))
}

/// Reads a finite number and reports whether a `%` sign follows it.
fn parse_number(token: &str) -> Option<(f64, bool)> {
    let digits = token.strip_suffix('%');
    let value: f64 = digits.unwrap_or(token).parse().ok()?;
    value.is_finite().then_some((value, digits.is_some()))
}

/// Rounds a channel in `0.0..=255.0` to a byte.
fn channel_byte(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn parse_color_func(args: &str, channels: fn([&str; 3]) -> Option<[u8; 3]>) -> Option<Color> {
    let parts: Vec<&str> = args
        .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    let (color, alpha) = parts.split_first_chunk::<3>()?;
    let a = match alpha {
        [] => 255,
        [alpha] => {
            let (value, percent) = parse_number(alpha)?;
            let fraction = if percent { value / 100.0 } else { value };
            channel_byte(fraction.clamp(0.0, 1.0) * 255.0)
        }
        _ => return None,
    };
    let [r, g, b] = channels(*color)?;
    Some(Color::rgba(r, g, b, a))
}

fn rgb_channels(tokens: [&str; 3]) -> Option<[u8; 3]> {
    let mut out = [0; 3];
    for (channel, token) in out.iter_mut().zip(tokens) {
        let (value, percent) = parse_number(token)?;
        *channel = channel_byte(if percent {
            value * 255.0 / 100.0
        } else {
            value
        });
    }
    Some(out)
}

fn hsl_channels([hue, saturation, lightness]: [&str; 3]) -> Option<[u8; 3]> {
    let percent = |token| match parse_number(token)? {
        (value, true) => Some((value / 100.0).clamp(0.0, 1.0)),
        _ => None,
    };
    let (h, false) = parse_number(hue.strip_suffix("deg").unwrap_or(hue))? else {
        return None;
    };
    let (s, l) = (percent(saturation)?, percent(lightness)?);
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    Some([1.0 / 3.0, 0.0, -1.0 / 3.0].map(|offset| {
        let mut t = h + offset;
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let c = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        channel_byte(c * 255.0)
    }))
}

/// Packed SVG / CSS3 named color table: repeated `[name_len, name..., r, g, b]`.
const NAMED_CSS_COLORS: &[u8] = b"\
    \x09aliceblue\xf0\xf8\xff\
    \x0cantiquewhite\xfa\xeb\xd7\
    \x04aqua\x00\xff\xff\
    \x0aaquamarine\x7f\xff\xd4\
    \x05azure\xf0\xff\xff\
    \x05beige\xf5\xf5\xdc\
    \x06bisque\xff\xe4\xc4\
    \x05black\x00\x00\x00\
    \x0eblanchedalmond\xff\xeb\xcd\
    \x04blue\x00\x00\xff\
    \x0ablueviolet\x8a\x2b\xe2\
    \x05brown\xa5\x2a\x2a\
    \x09burlywood\xde\xb8\x87\
    \x09cadetblue\x5f\x9e\xa0\
    \x0achartreuse\x7f\xff\x00\
    \x09chocolate\xd2\x69\x1e\
    \x05coral\xff\x7f\x50\
    \x0ecornflowerblue\x64\x95\xed\
    \x08cornsilk\xff\xf8\xdc\
    \x07crimson\xdc\x14\x3c\
    \x04cyan\x00\xff\xff\
    \x08darkblue\x00\x00\x8b\
    \x08darkcyan\x00\x8b\x8b\
    \x0ddarkgoldenrod\xb8\x86\x0b\
    \x08darkgray\xa9\xa9\xa9\
    \x09darkgreen\x00\x64\x00\
    \x08darkgrey\xa9\xa9\xa9\
    \x09darkkhaki\xbd\xb7\x6b\
    \x0bdarkmagenta\x8b\x00\x8b\
    \x0edarkolivegreen\x55\x6b\x2f\
    \x0adarkorange\xff\x8c\x00\
    \x0adarkorchid\x99\x32\xcc\
    \x07darkred\x8b\x00\x00\
    \x0adarksalmon\xe9\x96\x7a\
    \x0cdarkseagreen\x8f\xbc\x8f\
    \x0ddarkslateblue\x48\x3d\x8b\
    \x0ddarkslategray\x2f\x4f\x4f\
    \x0ddarkslategrey\x2f\x4f\x4f\
    \x0ddarkturquoise\x00\xce\xd1\
    \x0adarkviolet\x94\x00\xd3\
    \x08deeppink\xff\x14\x93\
    \x0bdeepskyblue\x00\xbf\xff\
    \x07dimgray\x69\x69\x69\
    \x07dimgrey\x69\x69\x69\
    \x0adodgerblue\x1e\x90\xff\
    \x09firebrick\xb2\x22\x22\
    \x0bfloralwhite\xff\xfa\xf0\
    \x0bforestgreen\x22\x8b\x22\
    \x07fuchsia\xff\x00\xff\
    \x09gainsboro\xdc\xdc\xdc\
    \x0aghostwhite\xf8\xf8\xff\
    \x04gold\xff\xd7\x00\
    \x09goldenrod\xda\xa5\x20\
    \x04gray\x80\x80\x80\
    \x05green\x00\x80\x00\
    \x0bgreenyellow\xad\xff\x2f\
    \x04grey\x80\x80\x80\
    \x08honeydew\xf0\xff\xf0\
    \x07hotpink\xff\x69\xb4\
    \x09indianred\xcd\x5c\x5c\
    \x06indigo\x4b\x00\x82\
    \x05ivory\xff\xff\xf0\
    \x05khaki\xf0\xe6\x8c\
    \x08lavender\xe6\xe6\xfa\
    \x0dlavenderblush\xff\xf0\xf5\
    \x09lawngreen\x7c\xfc\x00\
    \x0clemonchiffon\xff\xfa\xcd\
    \x09lightblue\xad\xd8\xe6\
    \x0alightcoral\xf0\x80\x80\
    \x09lightcyan\xe0\xff\xff\
    \x14lightgoldenrodyellow\xfa\xfa\xd2\
    \x09lightgray\xd3\xd3\xd3\
    \x0alightgreen\x90\xee\x90\
    \x09lightgrey\xd3\xd3\xd3\
    \x09lightpink\xff\xb6\xc1\
    \x0blightsalmon\xff\xa0\x7a\
    \x0dlightseagreen\x20\xb2\xaa\
    \x0clightskyblue\x87\xce\xfa\
    \x0elightslategray\x77\x88\x99\
    \x0elightslategrey\x77\x88\x99\
    \x0elightsteelblue\xb0\xc4\xde\
    \x0blightyellow\xff\xff\xe0\
    \x04lime\x00\xff\x00\
    \x09limegreen\x32\xcd\x32\
    \x05linen\xfa\xf0\xe6\
    \x07magenta\xff\x00\xff\
    \x06maroon\x80\x00\x00\
    \x10mediumaquamarine\x66\xcd\xaa\
    \x0amediumblue\x00\x00\xcd\
    \x0cmediumorchid\xba\x55\xd3\
    \x0cmediumpurple\x93\x70\xdb\
    \x0emediumseagreen\x3c\xb3\x71\
    \x0fmediumslateblue\x7b\x68\xee\
    \x11mediumspringgreen\x00\xfa\x9a\
    \x0fmediumturquoise\x48\xd1\xcc\
    \x0fmediumvioletred\xc7\x15\x85\
    \x0cmidnightblue\x19\x19\x70\
    \x09mintcream\xf5\xff\xfa\
    \x09mistyrose\xff\xe4\xe1\
    \x08moccasin\xff\xe4\xb5\
    \x0bnavajowhite\xff\xde\xad\
    \x04navy\x00\x00\x80\
    \x07oldlace\xfd\xf5\xe6\
    \x05olive\x80\x80\x00\
    \x09olivedrab\x6b\x8e\x23\
    \x06orange\xff\xa5\x00\
    \x09orangered\xff\x45\x00\
    \x06orchid\xda\x70\xd6\
    \x0dpalegoldenrod\xee\xe8\xaa\
    \x09palegreen\x98\xfb\x98\
    \x0dpaleturquoise\xaf\xee\xee\
    \x0dpalevioletred\xdb\x70\x93\
    \x0apapayawhip\xff\xef\xd5\
    \x09peachpuff\xff\xda\xb9\
    \x04peru\xcd\x85\x3f\
    \x04pink\xff\xc0\xcb\
    \x04plum\xdd\xa0\xdd\
    \x0apowderblue\xb0\xe0\xe6\
    \x06purple\x80\x00\x80\
    \x0drebeccapurple\x66\x33\x99\
    \x03red\xff\x00\x00\
    \x09rosybrown\xbc\x8f\x8f\
    \x09royalblue\x41\x69\xe1\
    \x0bsaddlebrown\x8b\x45\x13\
    \x06salmon\xfa\x80\x72\
    \x0asandybrown\xf4\xa4\x60\
    \x08seagreen\x2e\x8b\x57\
    \x08seashell\xff\xf5\xee\
    \x06sienna\xa0\x52\x2d\
    \x06silver\xc0\xc0\xc0\
    \x07skyblue\x87\xce\xeb\
    \x09slateblue\x6a\x5a\xcd\
    \x09slategray\x70\x80\x90\
    \x09slategrey\x70\x80\x90\
    \x04snow\xff\xfa\xfa\
    \x0bspringgreen\x00\xff\x7f\
    \x09steelblue\x46\x82\xb4\
    \x03tan\xd2\xb4\x8c\
    \x04teal\x00\x80\x80\
    \x07thistle\xd8\xbf\xd8\
    \x06tomato\xff\x63\x47\
    \x09turquoise\x40\xe0\xd0\
    \x06violet\xee\x82\xee\
    \x05wheat\xf5\xde\xb3\
    \x05white\xff\xff\xff\
    \x0awhitesmoke\xf5\xf5\xf5\
    \x06yellow\xff\xff\x00\
    \x0byellowgreen\x9a\xcd\x32";

/// Resolves standard SVG / CSS3 named colors (lowercase input).
fn named_css_color(name: &str) -> Option<Color> {
    let target = name.as_bytes();
    let mut i = 0;
    while let Some(&len_b) = NAMED_CSS_COLORS.get(i) {
        let len = usize::from(len_b);
        let start = i + 1;
        let end = start + len;
        if NAMED_CSS_COLORS.get(start..end) == Some(target)
            && let Some(&[r, g, b]) = NAMED_CSS_COLORS.get(end..end + 3)
        {
            return Some(Color::rgb(r, g, b));
        }
        i = end + 3;
    }
    None
}

/// Coordinate system for gradient geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientUnits {
    /// Coordinates are relative to the painted shape's bounding box (`[0, 1]`).
    #[default]
    ObjectBoundingBox,
    /// Coordinates are in the painted element's local user coordinate space.
    UserSpaceOnUse,
}

/// Behavior of a gradient outside its `[0, 1]` stop range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpreadMethod {
    /// Extend the first and last stop colors indefinitely.
    #[default]
    Pad,
    /// Mirror the gradient pattern repeatedly outside `[0, 1]`.
    Reflect,
    /// Repeat the gradient pattern periodically outside `[0, 1]`.
    Repeat,
}

/// A single color stop in a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Stop position in `[0.0, 1.0]`.
    pub offset: f64,
    /// Stop color (already combined with `stop-opacity`).
    pub color: Color,
}

/// A linear color gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
    /// Start point X.
    pub x1: f64,
    /// Start point Y.
    pub y1: f64,
    /// End point X.
    pub x2: f64,
    /// End point Y.
    pub y2: f64,
    /// Coordinate space for `(x1, y1)` and `(x2, y2)`.
    pub units: GradientUnits,
    /// Spread behavior outside `[0, 1]`.
    pub spread: SpreadMethod,
    /// Additional gradient transform (`gradientTransform`).
    pub transform: Transform,
    /// Ordered color stops.
    pub stops: Vec<GradientStop>,
}

/// A radial color gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialGradient {
    /// Outer circle center X.
    pub cx: f64,
    /// Outer circle center Y.
    pub cy: f64,
    /// Outer circle radius.
    pub r: f64,
    /// Focal point X.
    pub fx: f64,
    /// Focal point Y.
    pub fy: f64,
    /// Coordinate space for center, radius, and focal point.
    pub units: GradientUnits,
    /// Spread behavior outside `[0, 1]`.
    pub spread: SpreadMethod,
    /// Additional gradient transform (`gradientTransform`).
    pub transform: Transform,
    /// Ordered color stops.
    pub stops: Vec<GradientStop>,
}

/// Interpolates a color at parameter `t` from gradient `stops` using `spread`.
#[must_use]
pub fn sample_gradient_stops(stops: &[GradientStop], t: f64, spread: SpreadMethod) -> Color {
    let Some(first) = stops.first() else {
        return Color::TRANSPARENT;
    };
    let Some(last) = stops.last() else {
        return first.color;
    };
    if stops.len() == 1 || !t.is_finite() {
        return first.color;
    }
    let u = match spread {
        SpreadMethod::Pad => t,
        SpreadMethod::Repeat => t.rem_euclid(1.0),
        SpreadMethod::Reflect => {
            let p = t.rem_euclid(2.0);
            if p <= 1.0 { p } else { 2.0 - p }
        }
    };
    if u < first.offset {
        return first.color;
    }
    if u >= last.offset {
        return last.color;
    }
    let idx = stops.partition_point(|s| s.offset <= u);
    if idx == 0 {
        return first.color;
    }
    let Some(&b) = stops.get(idx) else {
        return last.color;
    };
    let a = stops[idx - 1];
    let span = b.offset - a.offset;
    if !span.is_finite() || span <= 0.0 {
        return b.color;
    }
    let f = ((u - a.offset) / span).clamp(0.0, 1.0);
    let lerp = |c0: u8, c1: u8| -> u8 {
        (f64::from(c0) + (f64::from(c1) - f64::from(c0)) * f)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgba(
        lerp(a.color.r, b.color.r),
        lerp(a.color.g, b.color.g),
        lerp(a.color.b, b.color.b),
        lerp(a.color.a, b.color.a),
    )
}

/// Paint source for fills and strokes.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// Uniform solid RGBA color.
    Solid(Color),
    /// Linear color gradient.
    LinearGradient(LinearGradient),
    /// Radial color gradient.
    RadialGradient(RadialGradient),
    /// Repeating tile pattern.
    Pattern(Pattern),
}

impl Paint {
    /// Returns one color that stands for this paint where only a solid color
    /// can be drawn. That color is the middle of a gradient, or the topmost
    /// fill of a pattern tile.
    #[must_use]
    pub fn representative_color(&self) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::LinearGradient(g) => sample_gradient_stops(&g.stops, 0.5, g.spread),
            Self::RadialGradient(g) => sample_gradient_stops(&g.stops, 0.5, g.spread),
            Self::Pattern(p) => p
                .items
                .iter()
                .rev()
                .find_map(|item| match item {
                    Item::Path { fill: Some(f), .. } => Some(f.paint.representative_color()),
                    _ => None,
                })
                .unwrap_or(Color::TRANSPARENT),
        }
    }
}

/// A single segment in a 2D vector path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSeg {
    /// Begins a new subpath at `(x, y)`.
    MoveTo(f64, f64),
    /// Draws a straight segment to `(x, y)`.
    LineTo(f64, f64),
    /// Draws a quadratic Bézier curve with control point `(x1, y1)` to `(x, y)`.
    QuadTo(f64, f64, f64, f64),
    /// Draws a cubic Bézier curve with control points `(x1, y1)` and `(x2, y2)` to `(x, y)`.
    CubicTo(f64, f64, f64, f64, f64, f64),
    /// Closes the current subpath back to its start point.
    Close,
}

impl PathSeg {
    /// Changes each point of the segment.
    pub(crate) fn map(self, point: &mut dyn FnMut(f64, f64) -> (f64, f64)) -> Self {
        match self {
            Self::MoveTo(x, y) => {
                let (x, y) = point(x, y);
                Self::MoveTo(x, y)
            }
            Self::LineTo(x, y) => {
                let (x, y) = point(x, y);
                Self::LineTo(x, y)
            }
            Self::QuadTo(x1, y1, x, y) => {
                let ((x1, y1), (x, y)) = (point(x1, y1), point(x, y));
                Self::QuadTo(x1, y1, x, y)
            }
            Self::CubicTo(x1, y1, x2, y2, x, y) => {
                let ((x1, y1), (x2, y2), (x, y)) = (point(x1, y1), point(x2, y2), point(x, y));
                Self::CubicTo(x1, y1, x2, y2, x, y)
            }
            Self::Close => Self::Close,
        }
    }
}

/// Winding rule for path fills and clip masks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    /// Non-zero winding rule (`nonzero`).
    #[default]
    NonZero,
    /// Even-odd parity rule (`evenodd`).
    EvenOdd,
}

/// Shape of open subpath endpoints when stroking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    /// Flat cap flush with the endpoint.
    #[default]
    Butt,
    /// Semicircular cap extending by half the stroke width.
    Round,
    /// Rectangular cap extending by half the stroke width.
    Square,
}

/// Shape of vertices joining consecutive stroked segments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    /// Sharp corner extended up to `miter_limit`, then falling back to bevel.
    #[default]
    Miter,
    /// Circular arc join.
    Round,
    /// Flat beveled join.
    Bevel,
}

/// Stroke style parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// Paint applied to the stroke.
    pub paint: Paint,
    /// Stroke width in local user units.
    pub width: f64,
    /// Cap style for open endpoints.
    pub cap: LineCap,
    /// Join style for path corners.
    pub join: LineJoin,
    /// Maximum ratio of miter length to stroke width before bevel fallback.
    pub miter_limit: f64,
    /// Alternating dash/gap lengths (empty means solid line).
    pub dash_array: Vec<f64>,
    /// Starting offset into `dash_array`.
    pub dash_offset: f64,
    /// Additional stroke opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f64,
}

impl Default for Stroke {
    fn default() -> Self {
        Self {
            paint: Paint::Solid(Color::BLACK),
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dash_array: Vec::new(),
            dash_offset: 0.0,
            opacity: 1.0,
        }
    }
}

/// Fill style parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Paint applied to the fill.
    pub paint: Paint,
    /// Fill winding rule.
    pub rule: FillRule,
    /// Additional fill opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f64,
}

impl Default for Fill {
    fn default() -> Self {
        Self {
            paint: Paint::Solid(Color::BLACK),
            rule: FillRule::NonZero,
            opacity: 1.0,
        }
    }
}

/// A clipping region made of one or more vector paths.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPath {
    /// Clipping subpaths paired with their fill rules, shared across items.
    pub paths: Arc<[(Vec<PathSeg>, FillRule)]>,
    /// Transform applied to the clipping geometry (in scene user space).
    pub transform: Transform,
}

/// Horizontal text alignment relative to `TextItem::x`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAnchor {
    /// Left-aligned at `x`.
    #[default]
    Start,
    /// Centered horizontally on `x`.
    Middle,
    /// Right-aligned at `x`.
    End,
}

impl TextAnchor {
    /// Returns the left edge of a run that is `advance` wide and anchored at `x`.
    pub(crate) fn start_x(self, x: f64, advance: f64) -> f64 {
        match self {
            Self::Start => x,
            Self::Middle => x - advance * 0.5,
            Self::End => x - advance,
        }
    }
}

/// A positioned text run inside a [`Scene`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    /// UTF-8 text content.
    pub text: String,
    /// Anchor X position in local coordinates.
    pub x: f64,
    /// Baseline Y position in local coordinates (Y grows downward).
    pub y: f64,
    /// Font family list (for example `"sans-serif"`).
    pub font_family: String,
    /// Font size in local user units.
    pub font_size: f64,
    /// Whether bold weight is requested.
    pub bold: bool,
    /// Whether italic style is requested.
    pub italic: bool,
    /// Horizontal anchor alignment.
    pub anchor: TextAnchor,
    /// Optional fill style for the text glyphs.
    pub fill: Option<Fill>,
    /// Optional stroke style for the text glyph outlines.
    pub stroke: Option<Stroke>,
    /// Local-to-scene transform.
    pub transform: Transform,
    /// Clip paths in scene coordinates.
    pub clip: Option<Arc<[ClipPath]>>,
}

/// A single styled span inside a multi-span SVG [`TextChunk`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    /// UTF-8 text content.
    pub text: String,
    /// Relative horizontal advance shift (`dx`) applied before this span, in local user units.
    pub dx: f64,
    /// Vertical baseline offset from the enclosing [`TextChunk::y`] in local user units (Y grows downward).
    pub y_offset: f64,
    /// Font family list (for example `"sans-serif"`).
    pub font_family: String,
    /// Font size in local user units.
    pub font_size: f64,
    /// Whether bold weight is requested.
    pub bold: bool,
    /// Whether italic style is requested.
    pub italic: bool,
    /// Optional fill style for this span's glyphs.
    pub fill: Option<Fill>,
    /// Optional stroke style for this span's glyph outlines.
    pub stroke: Option<Stroke>,
}

/// A sequence of inline SVG text spans sharing one anchor point, alignment,
/// transform, and clip stack (for example `<text>Hello <tspan font-weight="bold">World</tspan></text>`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextChunk {
    /// Anchor X position in local coordinates.
    pub x: f64,
    /// Baseline Y position in local coordinates (Y grows downward).
    pub y: f64,
    /// Horizontal anchor alignment applied to the combined advance of `spans`.
    pub anchor: TextAnchor,
    /// Ordered inline spans.
    pub spans: Vec<TextSpan>,
    /// Local-to-scene transform.
    pub transform: Transform,
    /// Clip paths in scene coordinates.
    pub clip: Option<Arc<[ClipPath]>>,
}

/// A single drawable element in a [`Scene`].
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A vector path with optional fill, optional stroke, transform, clip, and opacity.
    Path {
        /// Path segments in local coordinates.
        segs: Vec<PathSeg>,
        /// Optional interior fill.
        fill: Option<Fill>,
        /// Optional outline stroke.
        stroke: Option<Stroke>,
        /// Local-to-scene affine transform.
        transform: Transform,
        /// Optional stack of clipping regions (shared via `Arc` to avoid per-child cloning).
        clip: Option<Arc<[ClipPath]>>,
        /// Group/element opacity multiplier in `[0.0, 1.0]`.
        opacity: f64,
    },
    /// A positioned text item.
    Text(TextItem),
    /// A multi-span inline text chunk sharing a single anchor and transform.
    TextChunk(TextChunk),
    /// An embedded RGBA raster image.
    Image {
        /// Destination top-left X coordinate.
        x: f64,
        /// Destination top-left Y coordinate.
        y: f64,
        /// Destination width in user units.
        width: f64,
        /// Destination height in user units.
        height: f64,
        /// Pixel width of `rgba`.
        rgba_width: u32,
        /// Pixel height of `rgba`.
        rgba_height: u32,
        /// Straight RGBA pixel buffer (`rgba_width * rgba_height * 4` bytes).
        rgba: Vec<u8>,
        /// Local-to-scene affine transform.
        transform: Transform,
        /// Opacity multiplier in `[0.0, 1.0]`.
        opacity: f64,
    },
    /// Items that share a clip, a mask, a filter or an opacity.
    Group(Group),
}

/// A complete 2D vector graphic scene ready for PDF emission or rasterization.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// Viewport width in user units (CSS pixels).
    pub width: f64,
    /// Viewport height in user units (CSS pixels).
    pub height: f64,
    /// Optional `[min_x, min_y, width, height]` viewBox mapping into `[0..width, 0..height]`.
    pub view_box: Option<[f64; 4]>,
    /// The baseline that the root `vertical-align` states, in the units of
    /// `height` above the bottom edge, as MathJax does for a formula.
    pub baseline: Option<f64>,
    /// Drawable items in painter's (back-to-front) order.
    pub items: Vec<Item>,
}

impl Scene {
    /// Returns the affine transform mapping `view_box` into `[0..width, 0..height]`
    /// using SVG's default `xMidYMid meet` aspect-ratio preservation.
    ///
    /// Returns [`Transform::identity`] when `view_box` is `None` or degenerate.
    #[must_use]
    pub fn view_box_transform(&self) -> Transform {
        fit_view_box(self.view_box, self.width, self.height)
    }
}
