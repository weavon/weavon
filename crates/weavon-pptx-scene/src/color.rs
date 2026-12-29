//! Theme colours, colour maps and colour transforms.
//!
//! The transforms use fixed-point integers, because the result of the
//! floating-point power function depends on the platform.

use std::fmt;

use crate::geometry::Angle;
use crate::units::{NumberError, Percent, mul_div};

mod preset;

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    /// Black.
    pub const BLACK: Self = Self([0; 3]);

    /// White.
    pub const WHITE: Self = Self([255; 3]);

    /// Reads six hexadecimal digits (`a:srgbClr/@val`).
    pub fn parse(text: &str) -> Result<Self, NumberError> {
        if text.is_empty() {
            return Err(NumberError::Empty);
        }
        if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(NumberError::Malformed);
        }
        let value = u32::from_str_radix(text, 16).map_err(|_| NumberError::Malformed)?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Self([r, g, b]))
    }

    /// The colour of three linear parts (`a:scrgbClr`).
    pub fn from_linear(parts: [Percent; 3]) -> Self {
        Channels(parts.map(|part| to_gamma(unit(part)))).rgb()
    }

    /// The colour of a hue, a saturation and a luminance (`a:hslClr`).
    pub fn from_hsl(hue: Angle, saturation: Percent, luminance: Percent) -> Self {
        Hsl {
            hue: i128::from(hue.get()) * ONE / 3_600_000,
            saturation: unit(saturation),
            luminance: unit(luminance),
        }
        .channels()
        .rgb()
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "{r:02X}{g:02X}{b:02X}")
    }
}

/// A colour of a theme (`a:clrScheme`), in the order of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeColor {
    /// Dark 1 (`dk1`).
    Dark1,
    /// Light 1 (`lt1`).
    Light1,
    /// Dark 2 (`dk2`).
    Dark2,
    /// Light 2 (`lt2`).
    Light2,
    /// Accent 1.
    Accent1,
    /// Accent 2.
    Accent2,
    /// Accent 3.
    Accent3,
    /// Accent 4.
    Accent4,
    /// Accent 5.
    Accent5,
    /// Accent 6.
    Accent6,
    /// The colour of a hyperlink (`hlink`).
    Hyperlink,
    /// The colour of a visited hyperlink (`folHlink`).
    FollowedHyperlink,
}

impl ThemeColor {
    /// Each colour, in the order of the file.
    pub const ALL: [Self; 12] = [
        Self::Dark1,
        Self::Light1,
        Self::Dark2,
        Self::Light2,
        Self::Accent1,
        Self::Accent2,
        Self::Accent3,
        Self::Accent4,
        Self::Accent5,
        Self::Accent6,
        Self::Hyperlink,
        Self::FollowedHyperlink,
    ];

    /// The name of the element in `a:clrScheme`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dark1 => "dk1",
            Self::Light1 => "lt1",
            Self::Dark2 => "dk2",
            Self::Light2 => "lt2",
            Self::Accent1 => "accent1",
            Self::Accent2 => "accent2",
            Self::Accent3 => "accent3",
            Self::Accent4 => "accent4",
            Self::Accent5 => "accent5",
            Self::Accent6 => "accent6",
            Self::Hyperlink => "hlink",
            Self::FollowedHyperlink => "folHlink",
        }
    }

    /// The colour with a name of [`ThemeColor::name`].
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.name() == name)
    }
}

/// One value for each colour of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PerColor<T>([T; 12]);

impl<T: Copy> PerColor<T> {
    fn get(&self, color: ThemeColor) -> T {
        let [d1, l1, d2, l2, a1, a2, a3, a4, a5, a6, link, followed] = self.0;
        match color {
            ThemeColor::Dark1 => d1,
            ThemeColor::Light1 => l1,
            ThemeColor::Dark2 => d2,
            ThemeColor::Light2 => l2,
            ThemeColor::Accent1 => a1,
            ThemeColor::Accent2 => a2,
            ThemeColor::Accent3 => a3,
            ThemeColor::Accent4 => a4,
            ThemeColor::Accent5 => a5,
            ThemeColor::Accent6 => a6,
            ThemeColor::Hyperlink => link,
            ThemeColor::FollowedHyperlink => followed,
        }
    }

    fn with(self, color: ThemeColor, value: T) -> Self {
        let mut slots = self.0;
        for (slot, name) in slots.iter_mut().zip(ThemeColor::ALL) {
            if name == color {
                *slot = value;
            }
        }
        Self(slots)
    }
}

/// The twelve colours of a theme (`a:clrScheme`). The default is the scheme of
/// a new Office file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorScheme(PerColor<Rgb>);

impl ColorScheme {
    /// The colours in the order of [`ThemeColor::ALL`].
    pub const fn new(colors: [Rgb; 12]) -> Self {
        Self(PerColor(colors))
    }

    /// The value of a colour.
    pub fn get(&self, color: ThemeColor) -> Rgb {
        self.0.get(color)
    }

    /// The scheme with a new value for one colour.
    pub fn with(self, color: ThemeColor, value: Rgb) -> Self {
        Self(self.0.with(color, value))
    }
}

impl Default for ColorScheme {
    fn default() -> Self {
        Self::new([
            Rgb::BLACK,
            Rgb::WHITE,
            Rgb([0x44, 0x54, 0x6A]),
            Rgb([0xE7, 0xE6, 0xE6]),
            Rgb([0x44, 0x72, 0xC4]),
            Rgb([0xED, 0x7D, 0x31]),
            Rgb([0xA5, 0xA5, 0xA5]),
            Rgb([0xFF, 0xC0, 0x00]),
            Rgb([0x5B, 0x9B, 0xD5]),
            Rgb([0x70, 0xAD, 0x47]),
            Rgb([0x05, 0x63, 0xC1]),
            Rgb([0x95, 0x4F, 0x72]),
        ])
    }
}

/// A colour name of a drawing (`a:schemeClr/@val`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchemeColor {
    /// `dk1`, `lt1`, `dk2` or `lt2`: a colour of the theme. No colour map
    /// changes it.
    Theme(ThemeColor),
    /// `bg1`, `tx1`, `bg2`, `tx2`, an accent or a hyperlink colour: the colour
    /// map of the slide gives the colour of the theme. The value is the
    /// attribute of the map: `tx1` is [`ThemeColor::Dark1`].
    Mapped(ThemeColor),
    /// `phClr`: the colour of the reference to a theme style.
    Placeholder,
}

impl SchemeColor {
    /// The colour with an `ST_SchemeColorVal` name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "tx1" => Self::Mapped(ThemeColor::Dark1),
            "bg1" => Self::Mapped(ThemeColor::Light1),
            "tx2" => Self::Mapped(ThemeColor::Dark2),
            "bg2" => Self::Mapped(ThemeColor::Light2),
            "phClr" => Self::Placeholder,
            "dk1" | "lt1" | "dk2" | "lt2" => Self::Theme(ThemeColor::from_name(name)?),
            _ => Self::Mapped(ThemeColor::from_name(name)?),
        })
    }
}

/// The colour map of a master, a layout or a slide (`p:clrMap` and
/// `a:overrideClrMapping`). The default maps each colour to itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorMap(PerColor<ThemeColor>);

impl ColorMap {
    /// The map with a new target for one attribute. `attribute` is `tx1`,
    /// `bg1`, `tx2`, `bg2`, or the name of an accent or a hyperlink colour. An
    /// attribute with another name changes nothing.
    pub fn with(self, attribute: &str, target: ThemeColor) -> Self {
        match SchemeColor::from_name(attribute) {
            Some(SchemeColor::Mapped(slot)) => Self(self.0.with(slot, target)),
            _ => self,
        }
    }
}

impl Default for ColorMap {
    fn default() -> Self {
        Self(PerColor(ThemeColor::ALL))
    }
}

/// A change of a colour, for example `a:lumMod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorTransform {
    /// Mixes the colour with white, in linear light. The maximum changes nothing.
    Tint(Percent),
    /// Mixes the colour with black, in linear light. The maximum changes nothing.
    Shade(Percent),
    /// Multiplies the luminance.
    LumMod(Percent),
    /// Adds to the luminance.
    LumOff(Percent),
    /// Multiplies the saturation.
    SatMod(Percent),
    /// Adds to the saturation.
    SatOff(Percent),
    /// Multiplies the hue.
    HueMod(Percent),
    /// Turns the hue.
    HueOff(Angle),
    /// Sets the opacity.
    Alpha(Percent),
    /// Multiplies the opacity.
    AlphaMod(Percent),
    /// Adds to the opacity.
    AlphaOff(Percent),
}

impl ColorTransform {
    /// The transform of an element, from its local name and its `val`.
    /// `None` is a name that this crate does not know.
    pub fn parse(name: &str, value: &str) -> Option<Result<Self, NumberError>> {
        let percent = |make: fn(Percent) -> Self| Percent::parse(value).map(make);
        Some(match name {
            "tint" => percent(Self::Tint),
            "shade" => percent(Self::Shade),
            "lumMod" => percent(Self::LumMod),
            "lumOff" => percent(Self::LumOff),
            "satMod" => percent(Self::SatMod),
            "satOff" => percent(Self::SatOff),
            "hueMod" => percent(Self::HueMod),
            "hueOff" => Angle::parse(value).map(Self::HueOff),
            "alpha" => percent(Self::Alpha),
            "alphaMod" => percent(Self::AlphaMod),
            "alphaOff" => percent(Self::AlphaOff),
            _ => return None,
        })
    }
}

/// The colour before its transforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorBase {
    /// A fixed colour.
    Rgb(Rgb),
    /// A colour of the theme.
    Scheme(SchemeColor),
}

/// A colour of a source file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ColorSource {
    /// The colour before its transforms.
    pub base: ColorBase,
    /// The transforms, in the order of the file.
    pub transforms: Vec<ColorTransform>,
}

impl ColorSource {
    /// A fixed colour.
    pub const fn rgb(rgb: Rgb) -> Self {
        Self {
            base: ColorBase::Rgb(rgb),
            transforms: Vec::new(),
        }
    }

    /// A colour of the theme.
    pub const fn scheme(color: SchemeColor) -> Self {
        Self {
            base: ColorBase::Scheme(color),
            transforms: Vec::new(),
        }
    }

    /// The colour with one more transform.
    pub fn with(mut self, transform: ColorTransform) -> Self {
        self.transforms.push(transform);
        self
    }
}

/// A resolved colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorRef {
    /// A fixed colour, or a colour of the theme after its transforms.
    Rgb(Rgb),
    /// A colour of the theme with no transform.
    Theme {
        /// The colour of the theme, after the colour map.
        color: ThemeColor,
        /// Its value.
        rgb: Rgb,
    },
}

impl ColorRef {
    /// The value.
    pub const fn rgb(self) -> Rgb {
        match self {
            Self::Rgb(rgb) | Self::Theme { rgb, .. } => rgb,
        }
    }
}

/// A resolved colour with an opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Paint {
    /// The colour.
    pub color: ColorRef,
    /// The opacity, as a fraction of the maximum.
    pub opacity: Percent,
}

/// The colours that one slide, layout or master sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Palette {
    /// The colours of the theme.
    pub scheme: ColorScheme,
    /// The colour map.
    pub map: ColorMap,
}

impl Palette {
    /// The value of a source colour. `placeholder` is the value of
    /// [`SchemeColor::Placeholder`]. Without one, it is the text colour.
    pub fn resolve(&self, source: &ColorSource, placeholder: Option<Paint>) -> Paint {
        let base = match source.base {
            ColorBase::Rgb(rgb) => ColorRef::Rgb(rgb).into(),
            ColorBase::Scheme(SchemeColor::Placeholder) => {
                placeholder.unwrap_or_else(|| self.mapped(ThemeColor::Dark1).into())
            }
            ColorBase::Scheme(SchemeColor::Theme(color)) => self.theme(color).into(),
            ColorBase::Scheme(SchemeColor::Mapped(slot)) => self.mapped(slot).into(),
        };
        let mut opacity = i64::from(base.opacity.get());
        let mut channels = None;
        for transform in &source.transforms {
            match *transform {
                ColorTransform::Alpha(value) => opacity = value.get().into(),
                ColorTransform::AlphaMod(value) => opacity = value.of(opacity),
                ColorTransform::AlphaOff(value) => opacity += i64::from(value.get()),
                other => {
                    let start = || Channels::of(base.color.rgb());
                    channels = Some(channels.unwrap_or_else(start).changed(other));
                }
            }
            opacity = opacity.clamp(0, Percent::FULL.get().into());
        }
        Paint {
            color: channels.map_or(base.color, |channels| ColorRef::Rgb(channels.rgb())),
            opacity: Percent::new(opacity as i32),
        }
    }

    /// The colour of the theme for an attribute of the colour map.
    pub fn mapped(&self, slot: ThemeColor) -> ColorRef {
        self.theme(self.map.0.get(slot))
    }

    fn theme(&self, color: ThemeColor) -> ColorRef {
        ColorRef::Theme {
            color,
            rgb: self.scheme.get(color),
        }
    }
}

impl From<ColorRef> for Paint {
    fn from(color: ColorRef) -> Self {
        Self {
            color,
            opacity: Percent::FULL,
        }
    }
}

/// The value 1 of a fixed-point number.
const ONE: i128 = 1 << 60;

fn mul(a: i128, b: i128) -> i128 {
    (a * b) >> 60
}

fn div(a: i128, b: i128) -> i128 {
    (a << 60) / b
}

fn part_of(value: i128, percent: Percent) -> i128 {
    mul_div(value, percent.get().into(), 100_000)
}

fn unit(percent: Percent) -> i128 {
    part_of(ONE, percent).clamp(0, ONE)
}

fn ratio(numerator: i128, denominator: i128) -> i128 {
    numerator * ONE / denominator
}

/// The root of a number from 0 to 1, with Newton's method.
fn root(value: i128, degree: u32) -> i128 {
    let mut root = ONE;
    loop {
        let power = (2..degree).fold(root, |power, _| mul(power, root));
        let degree = i128::from(degree);
        let next = ((degree - 1) * root + div(value, power.max(1))) / degree;
        if next >= root {
            return root;
        }
        root = next;
    }
}

fn square_root(value: i128) -> i128 {
    (value << 60).isqrt()
}

/// The linear light of an sRGB channel (IEC 61966-2-1).
fn to_linear(channel: i128) -> i128 {
    if channel <= ratio(4045, 100_000) {
        return channel * 100 / 1292;
    }
    let base = (channel + ratio(55, 1000)) * 1000 / 1055;
    let square = mul(base, base);
    mul(square, root(square, 5))
}

/// The sRGB channel of linear light.
fn to_gamma(light: i128) -> i128 {
    if light <= ratio(31_308, 10_000_000) {
        return light * 1292 / 100;
    }
    let twelfth = root(square_root(square_root(light)), 3);
    let square = mul(twelfth, twelfth);
    mul(mul(square, square), twelfth) * 1055 / 1000 - ratio(55, 1000)
}

/// Red, green and blue from 0 to 1.
#[derive(Clone, Copy)]
struct Channels([i128; 3]);

impl Channels {
    fn of(rgb: Rgb) -> Self {
        Self(rgb.0.map(|channel| i128::from(channel) * ONE / 255))
    }

    fn rgb(self) -> Rgb {
        Rgb(self.0.map(|channel| {
            let value = (channel.clamp(0, ONE) * 255 + ONE / 2) >> 60;
            value as u8
        }))
    }

    fn changed(self, transform: ColorTransform) -> Self {
        let light = |change: &dyn Fn(i128) -> i128| {
            Self(self.0.map(|channel| to_gamma(change(to_linear(channel)))))
        };
        let hsl = |change: &dyn Fn(&mut Hsl)| {
            let mut value = Hsl::of(self);
            change(&mut value);
            value.saturation = value.saturation.clamp(0, ONE);
            value.luminance = value.luminance.clamp(0, ONE);
            value.channels()
        };
        match transform {
            ColorTransform::Tint(part) => {
                let part = unit(part);
                light(&|channel| mul(channel, part) + ONE - part)
            }
            ColorTransform::Shade(part) => light(&|channel| mul(channel, unit(part))),
            ColorTransform::LumMod(part) => hsl(&|c| c.luminance = part_of(c.luminance, part)),
            ColorTransform::LumOff(part) => hsl(&|c| c.luminance += part_of(ONE, part)),
            ColorTransform::SatMod(part) => hsl(&|c| c.saturation = part_of(c.saturation, part)),
            ColorTransform::SatOff(part) => hsl(&|c| c.saturation += part_of(ONE, part)),
            ColorTransform::HueMod(part) => hsl(&|c| c.hue = part_of(c.hue, part)),
            ColorTransform::HueOff(angle) => {
                hsl(&|c| c.hue += i128::from(angle.get()) * ONE / 3_600_000)
            }
            ColorTransform::Alpha(_)
            | ColorTransform::AlphaMod(_)
            | ColorTransform::AlphaOff(_) => self,
        }
    }
}

struct Hsl {
    /// The sixths of a full turn.
    hue: i128,
    saturation: i128,
    luminance: i128,
}

impl Hsl {
    fn of(Channels([r, g, b]): Channels) -> Self {
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let (sum, spread) = (high + low, high - low);
        if spread == 0 {
            return Self {
                hue: 0,
                saturation: 0,
                luminance: high,
            };
        }
        let hue = if high == r {
            div(g - b, spread)
        } else if high == g {
            div(b - r, spread) + 2 * ONE
        } else {
            div(r - g, spread) + 4 * ONE
        };
        Self {
            hue: hue.rem_euclid(6 * ONE),
            saturation: div(spread, if sum <= ONE { sum } else { 2 * ONE - sum }),
            luminance: sum / 2,
        }
    }

    fn channels(&self) -> Channels {
        let room = ONE - (2 * self.luminance - ONE).abs();
        let spread = mul(room, self.saturation);
        let low = self.luminance - spread / 2;
        let channel = |shift: i128| {
            let place = (self.hue + shift * ONE).rem_euclid(6 * ONE);
            let part = ((place - 3 * ONE).abs() - ONE).clamp(0, ONE);
            low + mul(spread, part)
        };
        Channels([channel(0), channel(4), channel(2)])
    }
}
