//! Percentages, font sizes and the text form of numbers.

use std::fmt;

/// Why a number of a source file has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumberError {
    /// The text is empty.
    Empty,
    /// The text is not a number, or it has an unknown unit.
    Malformed,
    /// The number is outside the range of its type.
    OutOfRange,
}

impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "the number is empty",
            Self::Malformed => "the text is not a number of this type",
            Self::OutOfRange => "the number is out of range",
        })
    }
}

impl std::error::Error for NumberError {}

/// `value * numerator / denominator`, rounded to the nearest integer. A value
/// in the middle goes away from zero. The
/// denominator is above zero.
pub(crate) fn mul_div(value: i128, numerator: i128, denominator: i128) -> i128 {
    let product = value * numerator;
    (product + product.signum() * (denominator / 2)) / denominator
}

/// Reads a decimal number with an optional unit, and multiplies it by the
/// size of the unit. `units` holds the name and the size of each unit.
pub(crate) fn parse_scaled(text: &str, units: &[(&str, i64)]) -> Result<i64, NumberError> {
    let text = text.trim_matches([' ', '\t', '\r', '\n']);
    if text.is_empty() {
        return Err(NumberError::Empty);
    }
    let (negative, unsigned) = match text.as_bytes().first() {
        Some(b'-') => (true, text.get(1..).unwrap_or_default()),
        Some(b'+') => (false, text.get(1..).unwrap_or_default()),
        _ => (false, text),
    };
    let end = unsigned
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(unsigned.len());
    let (number, unit) = unsigned.split_at(end);
    let size = units
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|(_, size)| *size)
        .ok_or(NumberError::Malformed)?;
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    if whole.is_empty() || part.contains('.') || (number.contains('.') && part.is_empty()) {
        return Err(NumberError::Malformed);
    }
    let whole: i64 = whole.parse().map_err(|_| NumberError::OutOfRange)?;
    let mut value = i128::from(whole) * i128::from(size);
    let mut carry = 0;
    let mut tenths = 0;
    for digit in part.bytes().rev() {
        let product = i128::from(digit - b'0') * i128::from(size) + carry;
        carry = product / 10;
        tenths = product % 10;
    }
    value += carry + i128::from(tenths >= 5);
    let value = if negative { -value } else { value };
    i64::try_from(value).map_err(|_| NumberError::OutOfRange)
}

/// A percentage in thousandths of a percent (`ST_Percentage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Percent(i32);

impl Percent {
    /// Nothing.
    pub const ZERO: Self = Self(0);

    /// The whole.
    pub const FULL: Self = Self(100_000);

    /// A percentage from thousandths of a percent.
    pub const fn new(thousandths: i32) -> Self {
        Self(thousandths)
    }

    /// The thousandths of a percent.
    pub const fn get(self) -> i32 {
        self.0
    }

    /// Reads `92500` or its percentage equivalent.
    pub fn parse(text: &str) -> Result<Self, NumberError> {
        let value = parse_scaled(text, &[("", 1), ("%", 1000)])?;
        i32::try_from(value)
            .map(Self)
            .map_err(|_| NumberError::OutOfRange)
    }

    /// The part of `value`, rounded to the nearest integer.
    pub fn of(self, value: i64) -> i64 {
        let part = mul_div(i128::from(value), i128::from(self.0), 100_000);
        i64::try_from(part).unwrap_or(if part < 0 { i64::MIN } else { i64::MAX })
    }
}

/// A font size in hundredths of a point (`ST_TextFontSize`), from 1 pt to
/// 4000 pt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontSize(u32);

impl FontSize {
    /// The size of text for which no style has a size: 18 pt.
    pub const DEFAULT: Self = Self(1800);

    /// The nearest size in the range.
    pub fn new(hundredths: i64) -> Self {
        Self(hundredths.clamp(100, 400_000) as u32)
    }

    /// The hundredths of a point.
    pub const fn get(self) -> u32 {
        self.0
    }

    /// The size at a scale, for text that shrinks to its box.
    pub fn scaled(self, scale: Percent) -> Self {
        Self::new(scale.of(i64::from(self.0)))
    }
}

impl Default for FontSize {
    fn default() -> Self {
        Self::DEFAULT
    }
}
