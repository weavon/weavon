//! Lengths, colours and levels in the ranges that Word accepts.
//!
//! Each constructor moves a value to the nearest one that Word accepts, so no
//! value of these types can make Word refuse a file.

use std::fmt;

/// The largest length of Word, 22 inches, in twips.
const MAX_TWIPS: u32 = 31_680;
/// The largest length of Word, 22 inches, in EMU.
const MAX_EMU: u32 = 20_116_800;

macro_rules! number {
    ($(#[$meta:meta])* $name:ident($inner:ty), $min:expr, $max:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($inner);

        impl $name {
            /// The smallest value.
            pub const MIN: Self = Self($min);
            /// The largest value.
            pub const MAX: Self = Self($max);

            /// The nearest value in the range of the type.
            pub const fn new(value: $inner) -> Self {
                let value = if value > $min { value } else { $min };
                Self(if value < $max { value } else { $max })
            }

            /// The number.
            pub const fn get(self) -> $inner {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

number! {
    /// A length in twips, from 0 to 22 inches. A twip is 1/20 of a point.
    Twips(u32), 0, MAX_TWIPS
}
number! {
    /// A length in twips that can be negative, to 22 inches on each side.
    SignedTwips(i32), -(MAX_TWIPS as i32), MAX_TWIPS as i32
}
number! {
    /// A font size in half points, from 1 to 1,638 points.
    HalfPoints(u16), 2, 3_276
}
number! {
    /// A line width in eighths of a point, from 1/4 to 12 points.
    EighthPoints(u8), 2, 96
}
number! {
    /// A length in EMU, from 0 to 22 inches. A point is 12,700 EMU.
    Emu(u32), 0, MAX_EMU
}
number! {
    /// A length in EMU that can be negative, to 22 inches on each side.
    SignedEmu(i32), -(MAX_EMU as i32), MAX_EMU as i32
}
number! {
    /// The level of a heading, from 1 to 9.
    HeadingLevel(u8), 1, 9
}
number! {
    /// The level of a list, from 0 to 8.
    ListLevel(u8), 0, 8
}

impl Default for Twips {
    fn default() -> Self {
        Self::MIN
    }
}

impl Default for Emu {
    fn default() -> Self {
        Self::MIN
    }
}

impl Default for SignedTwips {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Default for SignedEmu {
    fn default() -> Self {
        Self::new(0)
    }
}

impl HeadingLevel {
    /// Each level, from 1 to 9.
    pub fn all() -> impl Iterator<Item = Self> {
        (1..=9).map(Self)
    }
}

impl ListLevel {
    /// Each level, from 0 to 8.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..=8).map(Self)
    }
}

/// An sRGB colour. It prints as Word writes it, for example `1F3864`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Reads six hexadecimal digits.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(text, 16).ok()?;
        let [_, red, green, blue] = value.to_be_bytes();
        Some(Self(red, green, blue))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

/// A colour, or the automatic colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Color {
    /// The colour that Word selects: black text, no fill.
    #[default]
    Auto,
    /// An sRGB colour.
    Rgb(Rgb),
}

impl Color {
    /// Reads `auto` or six hexadecimal digits.
    pub fn parse(text: &str) -> Option<Self> {
        if text == "auto" {
            return Some(Self::Auto);
        }
        Rgb::parse(text).map(Self::Rgb)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Rgb(rgb) => rgb.fmt(f),
        }
    }
}

/// The `w14:paraId` of a paragraph, from 1 to 2,147,483,647.
///
/// MS-DOCX 2.6.2.3 gives this range. Word writes the number with eight
/// hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParaId(u32);

impl ParaId {
    /// The largest identifier.
    pub const MAX: u32 = 0x7FFF_FFFF;

    /// An identifier, or `None` when the number is out of range.
    pub const fn new(value: u32) -> Option<Self> {
        if value == 0 || value > Self::MAX {
            None
        } else {
            Some(Self(value))
        }
    }

    /// Reads eight hexadecimal digits.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        Self::new(u32::from_str_radix(text, 16).ok()?)
    }

    /// The number.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ParaId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}
