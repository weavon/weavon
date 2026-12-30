//! Lengths and the other units of a page format.

use std::num::{NonZeroU32, NonZeroU64};

/// The largest coordinate of ECMA-376 (`ST_PositiveCoordinate` and the
/// bound of `ST_Coordinate`), in EMU.
const MAX_EMU: u64 = 27_273_042_316_900;

/// A length that cannot be negative. The unit is half an EMU, so one inch is
/// 1,828,800 units. The largest length is 27,273,042,316,900 EMU
/// (`ST_PositiveCoordinate`).
///
/// Each constructor takes an input type whose largest value fits that bound,
/// so only [`Length::emu`] can fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Length(u64);

impl Length {
    /// No length.
    pub const ZERO: Self = Self(0);

    /// A length in twentieths of a point (`ST_TwipsMeasure`).
    pub const fn twips(n: u32) -> Self {
        Self(n as u64 * 1270)
    }

    /// A length in eighths of a point (border widths).
    pub const fn eighth_points(n: u32) -> Self {
        Self(n as u64 * 3175)
    }

    /// A length in hundredths of a point.
    pub const fn hundredth_points(n: u32) -> Self {
        Self(n as u64 * 254)
    }

    /// A length in half points (`ST_HpsMeasure`, font sizes).
    pub const fn half_points(n: u16) -> Self {
        Self(n as u64 * 12_700)
    }

    /// A length in points.
    pub const fn points(n: u16) -> Self {
        Self(n as u64 * 25_400)
    }

    /// A length in EMU. `None` above 27,273,042,316,900 EMU.
    pub const fn emu(n: u64) -> Option<Self> {
        if n > MAX_EMU { None } else { Some(Self(n * 2)) }
    }

    /// The length in half EMU.
    pub const fn half_emu(self) -> u64 {
        self.0
    }

    /// The sum, or `None` above the bound.
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let sum = self.0.checked_add(other.0)?;
        (sum <= MAX_EMU * 2).then_some(Self(sum))
    }

    /// The difference, or `None` below zero.
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.0.checked_sub(other.0).map(Self)
    }
}

/// A length that can be negative, in half EMU. The bound is
/// ±27,273,042,316,900 EMU (`ST_Coordinate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SignedLength(i64);

impl SignedLength {
    /// No length.
    pub const ZERO: Self = Self(0);

    /// A length in twentieths of a point (`ST_SignedTwipsMeasure`).
    pub const fn twips(n: i32) -> Self {
        Self(n as i64 * 1270)
    }

    /// A length in half points.
    pub const fn half_points(n: i16) -> Self {
        Self(n as i64 * 12_700)
    }

    /// A length in points.
    pub const fn points(n: i16) -> Self {
        Self(n as i64 * 25_400)
    }

    /// A length in EMU. `None` outside ±27,273,042,316,900 EMU.
    pub const fn emu(n: i64) -> Option<Self> {
        if n.unsigned_abs() > MAX_EMU {
            None
        } else {
            Some(Self(n * 2))
        }
    }

    /// The length in half EMU.
    pub const fn half_emu(self) -> i64 {
        self.0
    }

    /// The length with no sign.
    pub const fn abs(self) -> Length {
        Length(self.0.unsigned_abs())
    }
}

const _: () = assert!(MAX_EMU * 2 <= i64::MAX as u64);

impl From<Length> for SignedLength {
    fn from(length: Length) -> Self {
        Self(length.0 as i64)
    }
}

/// A length above zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PositiveLength(NonZeroU64);

impl PositiveLength {
    /// The smallest length above zero.
    pub const MIN: Self = Self(NonZeroU64::MIN);

    /// `None` when `length` is zero.
    pub const fn new(length: Length) -> Option<Self> {
        match NonZeroU64::new(length.0) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// The length.
    pub const fn get(self) -> Length {
        Length(self.0.get())
    }
}

/// A line spacing in 240ths of a line (`w:line` with `w:lineRule="auto"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineFraction(NonZeroU32);

impl LineFraction {
    /// One line.
    pub const SINGLE: Self = Self(NonZeroU32::MIN.saturating_add(239));

    /// `None` when `n` is zero.
    pub const fn new(n: u32) -> Option<Self> {
        match NonZeroU32::new(n) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// The spacing in 240ths of a line.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl Default for LineFraction {
    fn default() -> Self {
        Self::SINGLE
    }
}

/// A part of a whole, from nothing to all, in thousandths of a percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Fraction(u32);

impl Fraction {
    /// Nothing.
    pub const ZERO: Self = Self(0);

    /// The whole.
    pub const FULL: Self = Self(100_000);

    /// `None` above 100,000.
    pub const fn new(n: u32) -> Option<Self> {
        if n <= Self::FULL.0 {
            Some(Self(n))
        } else {
            None
        }
    }

    /// The part in thousandths of a percent.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A scale above zero, in thousandths of a percent. `Scale::default()` is
/// the full size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scale(NonZeroU32);

impl Scale {
    /// The original size.
    pub const FULL: Self = Self(NonZeroU32::MIN.saturating_add(99_999));

    /// `None` when `n` is zero.
    pub const fn new(n: u32) -> Option<Self> {
        match NonZeroU32::new(n) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// The scale in thousandths of a percent.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl Default for Scale {
    fn default() -> Self {
        Self::FULL
    }
}

macro_rules! unit {
    ($(#[$doc:meta])* $name:ident($inner:ty)) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        pub struct $name($inner);

        impl $name {
            /// The unit with the value `n`.
            pub const fn new(n: $inner) -> Self {
                Self(n)
            }

            /// The value.
            pub const fn get(self) -> $inner {
                self.0
            }
        }
    };
}

unit!(
    /// Hundredths of a line (`w:beforeLines`, `w:afterLines`).
    LineHundredths(u32)
);
unit!(
    /// Hundredths of a character width (`w:firstLineChars` and the other
    /// character indents).
    CharHundredths(i32)
);
unit!(
    /// Fiftieths of a percent (`w:tblW` and `w:tcW` with `w:type="pct"`).
    Fiftieths(u32)
);
unit!(
    /// Thousandths of a percent (`a:ST_Percentage`). It can be negative.
    PctThousandths(i32)
);

/// An outline level, 0 to 9 (`w:outlineLvl`). Level 9 is body text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct OutlineLevel(u8);

impl OutlineLevel {
    /// `None` above 9.
    pub const fn new(level: u8) -> Option<Self> {
        if level <= 9 { Some(Self(level)) } else { None }
    }

    /// The level.
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// A list level, 0 to 8 (`w:ilvl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ListLevel(u8);

impl ListLevel {
    /// `None` above 8.
    pub const fn new(level: u8) -> Option<Self> {
        if level <= 8 { Some(Self(level)) } else { None }
    }

    /// The level.
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// Space before or after a paragraph.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Space {
    /// A length.
    Abs {
        /// The space.
        length: Length,
    },
    /// Hundredths of a line.
    Lines {
        /// The space.
        lines: LineHundredths,
    },
    /// The automatic space of HTML-style spacing (`w:beforeAutospacing`).
    Auto,
}

impl Default for Space {
    fn default() -> Self {
        Self::Abs {
            length: Length::ZERO,
        }
    }
}

/// An indent of a paragraph.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Indent {
    /// A length.
    Abs {
        /// The indent.
        length: SignedLength,
    },
    /// Hundredths of a character width.
    Chars {
        /// The indent.
        chars: CharHundredths,
    },
}

impl Default for Indent {
    fn default() -> Self {
        Self::Abs {
            length: SignedLength::ZERO,
        }
    }
}

/// A preferred width of a table or a cell (`ST_TblWidth`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Width {
    /// The layout decides.
    #[default]
    Auto,
    /// No width.
    Nil,
    /// A length.
    Abs {
        /// The width.
        length: Length,
    },
    /// A part of the available width.
    Pct {
        /// The width.
        pct: Fiftieths,
    },
}

/// The line spacing of a paragraph (`w:spacing/@w:line` and `@w:lineRule`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineSpacing {
    /// A multiple of the line height.
    Auto {
        /// The multiple.
        lines: LineFraction,
    },
    /// At least a length.
    AtLeast {
        /// The smallest height.
        length: Length,
    },
    /// Exactly a length.
    Exact {
        /// The height.
        length: PositiveLength,
    },
}

impl Default for LineSpacing {
    fn default() -> Self {
        Self::Auto {
            lines: LineFraction::SINGLE,
        }
    }
}

/// An sRGB colour. `Color::default()` is black.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Color {
    /// A colour from its three parts.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// A colour of the theme (`ST_ThemeColor`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeColor {
    /// Dark 1.
    #[default]
    Dark1,
    /// Light 1.
    Light1,
    /// Dark 2.
    Dark2,
    /// Light 2.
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
    /// The colour of a hyperlink (`hyperlink`).
    Hyperlink,
    /// The colour of a visited hyperlink (`followedHyperlink`).
    FollowedHyperlink,
}

/// A colour value of a source file.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorRef {
    /// The automatic colour: black on a light background.
    #[default]
    Auto,
    /// An sRGB colour.
    Rgb {
        /// The colour.
        color: Color,
    },
    /// A theme colour with a tint and a shade (0 to 255, 255 is no change).
    Theme {
        /// The theme colour.
        theme: ThemeColor,
        /// The tint (`w:themeTint`), which makes the colour lighter.
        tint: u8,
        /// The shade (`w:themeShade`), which makes the colour darker.
        shade: u8,
    },
    /// An sRGB colour that also keeps its theme colour link (`w:val` with `w:themeColor`).
    ThemedRgb {
        /// The resolved sRGB colour.
        color: Color,
        /// The theme colour.
        theme: ThemeColor,
        /// The tint (`w:themeTint`), which makes the colour lighter.
        tint: u8,
        /// The shade (`w:themeShade`), which makes the colour darker.
        shade: u8,
    },
}

/// A width and a height.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Extent {
    /// The size along the x axis.
    pub width: Length,
    /// The size along the y axis.
    pub height: Length,
}

impl Extent {
    /// An extent from its two sides.
    pub const fn new(width: Length, height: Length) -> Self {
        Self { width, height }
    }
}

/// A horizontal and a vertical distance.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Offset {
    /// The distance to the right.
    pub x: SignedLength,
    /// The distance down.
    pub y: SignedLength,
}

impl Offset {
    /// An offset from its two distances.
    pub const fn new(x: SignedLength, y: SignedLength) -> Self {
        Self { x, y }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_input_of_each_constructor_is_inside_the_bound() {
        let bound = Length::emu(MAX_EMU).unwrap();
        assert!(Length::twips(u32::MAX) < bound);
        assert!(Length::eighth_points(u32::MAX) < bound);
        assert!(Length::hundredth_points(u32::MAX) < bound);
        assert!(Length::half_points(u16::MAX) < bound);
        assert!(Length::points(u16::MAX) < bound);
        assert_eq!(Length::emu(MAX_EMU + 1), None);
        assert_eq!(Length::twips(u32::MAX).half_emu(), 2 * 2_727_304_232_325);
        assert_eq!(
            Length::eighth_points(u32::MAX).half_emu(),
            13_636_521_161_625
        );
        let signed = SignedLength::emu(-(MAX_EMU as i64)).unwrap();
        assert!(SignedLength::twips(i32::MIN) > signed);
        assert!(SignedLength::points(i16::MIN) > signed);
        assert_eq!(SignedLength::emu(-(MAX_EMU as i64) - 1), None);
    }

    #[test]
    fn units_convert_to_half_emu() {
        assert_eq!(Length::points(1), Length::twips(20));
        assert_eq!(Length::points(1), Length::half_points(2));
        assert_eq!(Length::points(1), Length::eighth_points(8));
        assert_eq!(Length::points(1), Length::hundredth_points(100));
        assert_eq!(Length::emu(12_700), Some(Length::points(1)));
        assert_eq!(SignedLength::twips(-20).abs(), Length::points(1));
    }

    #[test]
    fn checked_add_stops_at_the_bound() {
        let bound = Length::emu(MAX_EMU).unwrap();
        assert_eq!(bound.checked_add(Length::ZERO), Some(bound));
        assert_eq!(bound.checked_add(Length::twips(1)), None);
        assert_eq!(Length::ZERO.checked_sub(Length::twips(1)), None);
    }

    #[test]
    fn levels_and_positive_lengths_refuse_values_outside_their_range() {
        assert!(OutlineLevel::new(9).is_some());
        assert!(OutlineLevel::new(10).is_none());
        assert!(ListLevel::new(8).is_some());
        assert!(ListLevel::new(9).is_none());
        assert!(PositiveLength::new(Length::ZERO).is_none());
        assert_eq!(Fraction::new(100_000), Some(Fraction::FULL));
        assert_eq!(Fraction::new(100_001), None);
        assert_eq!(Scale::new(0), None);
        assert_eq!(Scale::default().get(), 100_000);
        assert!(LineFraction::new(0).is_none());
        assert_eq!(LineFraction::SINGLE.get(), 240);
    }
}
