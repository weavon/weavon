//! Exact decimal numbers.

use std::fmt;

/// The largest absolute value of an exponent on the wire.
pub(crate) const MAX_EXPONENT: i32 = 30;

/// An exact decimal number, `coefficient times ten to the exponent`.
///
/// The exponent is always between -30 and 30, so each value fits the
/// `amount_i128` and `scale_pow10` fields of a number graph. An operation that
/// cannot give an exact result in this range gives `None`.
///
/// Two values are equal when they are the same number. `10` and `1 * 10^1` are
/// equal.
#[derive(Debug, Clone, Copy)]
pub struct Decimal {
    units: i128,
    exponent: i32,
}

impl Decimal {
    /// The number 0.
    pub const ZERO: Decimal = Decimal {
        units: 0,
        exponent: 0,
    };

    /// The number 1.
    pub const ONE: Decimal = Decimal {
        units: 1,
        exponent: 0,
    };

    /// Makes the number `coefficient times ten to the exponent`.
    ///
    /// The result keeps `exponent` when it is in range. Otherwise the units
    /// change by a power of ten, when that is exact.
    #[must_use]
    pub fn new(units: i128, exponent: i32) -> Option<Self> {
        if units == i128::MIN {
            return None;
        }
        if units == 0 {
            let exponent = exponent.clamp(-MAX_EXPONENT, MAX_EXPONENT);
            return Some(Decimal { units, exponent });
        }
        let in_range = exponent.clamp(-MAX_EXPONENT, MAX_EXPONENT);
        let factor = power_of_ten(exponent.checked_sub(in_range)?.unsigned_abs())?;
        let units = if exponent > in_range {
            units.checked_mul(factor)?
        } else if units % factor == 0 {
            units / factor
        } else {
            return None;
        };
        Some(Decimal {
            units,
            exponent: in_range,
        })
    }

    /// Reads the lexical form of `xs:decimal`, for example `-1.0`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (is_negative, digits) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let magnitude = Self::from_digits(whole, fraction)?;
        Some(if is_negative {
            magnitude.negated()
        } else {
            magnitude
        })
    }

    /// Makes a number from the ASCII digits before and after the decimal mark.
    pub(crate) fn from_digits(whole: &str, fraction: &str) -> Option<Self> {
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        let mut units: i128 = 0;
        for byte in whole.bytes().chain(fraction.bytes()) {
            if !byte.is_ascii_digit() {
                return None;
            }
            units = units
                .checked_mul(10)?
                .checked_add(i128::from(byte - b'0'))?;
        }
        let places = i32::try_from(fraction.len()).ok()?;
        Self::new(units, -places)
    }

    /// The integer that a power of ten multiplies.
    #[must_use]
    pub fn units(self) -> i128 {
        self.units
    }

    /// The power of ten that multiplies the units.
    #[must_use]
    pub fn exponent(self) -> i32 {
        self.exponent
    }

    /// Returns true for the number 0.
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.units == 0
    }

    /// Returns true for a number below 0.
    #[must_use]
    pub fn is_negative(self) -> bool {
        self.units < 0
    }

    /// The number with the opposite sign.
    #[must_use]
    pub fn negated(self) -> Self {
        Decimal {
            units: -self.units,
            ..self
        }
    }

    /// The absolute value.
    #[must_use]
    pub fn abs(self) -> Self {
        if self.is_negative() {
            self.negated()
        } else {
            self
        }
    }

    /// `self + other`
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let exponent = self.exponent.min(other.exponent);
        match (self.units_at(exponent), other.units_at(exponent)) {
            (Some(a), Some(b)) => Self::new(a.checked_add(b)?, exponent),
            _ if self.is_zero() => Some(other),
            _ if other.is_zero() => Some(self),
            _ => None,
        }
    }

    /// `self - other`
    #[must_use]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.checked_add(other.negated())
    }

    /// `self * other`
    #[must_use]
    pub fn checked_mul(self, other: Self) -> Option<Self> {
        if let Some(product) = self.units.checked_mul(other.units) {
            return Self::new(product, self.exponent + other.exponent);
        }
        let (a, x) = self.canonical();
        let (b, y) = other.canonical();
        Self::new(a.checked_mul(b)?, x + y)
    }

    /// `self * 10^power`
    pub(crate) fn scaled(self, power: i32) -> Option<Self> {
        Self::new(self.units, self.exponent.checked_add(power)?)
    }

    /// The same number with the largest exponent that is at most `limit`.
    #[must_use]
    pub fn coarsened_to(self, limit: i32) -> Self {
        let (units, exponent) = self.stripped(limit.min(MAX_EXPONENT));
        Decimal { units, exponent }
    }

    /// Returns true when the number is a multiple of `10^exponent`.
    pub(crate) fn is_multiple_of_power(self, exponent: i32) -> bool {
        self.is_zero() || self.stripped(exponent).1 >= exponent
    }

    /// The nearest binary number, to sort by.
    pub(crate) fn to_f64(self) -> f64 {
        self.units as f64 * 10_f64.powi(self.exponent)
    }

    /// The number of digits of the units.
    pub(crate) fn digit_count(self) -> i32 {
        self.units
            .unsigned_abs()
            .checked_ilog10()
            .map_or(1, |log| log as i32 + 1)
    }

    fn units_at(self, exponent: i32) -> Option<i128> {
        if self.is_zero() {
            return Some(0);
        }
        self.units
            .checked_mul(power_of_ten(self.exponent.abs_diff(exponent))?)
    }

    fn canonical(self) -> (i128, i32) {
        if self.is_zero() {
            return (0, 0);
        }
        self.stripped(i32::MAX)
    }

    fn stripped(self, limit: i32) -> (i128, i32) {
        let (mut units, mut exponent) = (self.units, self.exponent);
        while exponent < limit && units % 10 == 0 {
            units /= 10;
            exponent += 1;
        }
        (units, exponent)
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.canonical() == other.canonical()
    }
}

impl Eq for Decimal {}

impl std::hash::Hash for Decimal {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.canonical().hash(state);
    }
}

/// Writes the number with a comma between groups of three digits.
impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut digits = self.units.unsigned_abs().to_string();
        let places = usize::try_from(-self.exponent).unwrap_or(0);
        if self.exponent > 0 && !self.is_zero() {
            digits.extend(std::iter::repeat_n(
                '0',
                self.exponent.unsigned_abs() as usize,
            ));
        }
        let padded = format!("{digits:0>width$}", width = places + 1);
        let (whole, fraction) = padded.split_at(padded.len() - places);
        if self.is_negative() {
            f.write_str("-")?;
        }
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index).is_multiple_of(3) {
                f.write_str(",")?;
            }
            write!(f, "{digit}")?;
        }
        if !fraction.is_empty() {
            write!(f, ".{fraction}")?;
        }
        Ok(())
    }
}

fn power_of_ten(power: u32) -> Option<i128> {
    10_i128.checked_pow(power)
}
