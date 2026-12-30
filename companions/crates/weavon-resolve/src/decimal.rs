use std::fmt;

use crate::json::{Fields, Json};
use crate::rational::Rational;

/// The exact number `significand * 10^scale_pow10`.
///
/// Two decimals are equal when both parts are equal, so `15 * 10^-1` and
/// `150 * 10^-2` are different values of this type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    significand: i128,
    scale_pow10: i32,
}

impl Decimal {
    /// The number 0.
    pub const ZERO: Self = Decimal {
        significand: 0,
        scale_pow10: 0,
    };
    pub(crate) const ONE: Self = Decimal {
        significand: 1,
        scale_pow10: 0,
    };
    pub(crate) const MINUS_ONE: Self = Decimal {
        significand: -1,
        scale_pow10: 0,
    };
    pub(crate) const MAX_SCALE: i32 = 30;

    /// Returns `significand * 10^scale_pow10`, or `None` when the scale is
    /// not from -30 to 30.
    pub const fn new(significand: i128, scale_pow10: i32) -> Option<Self> {
        if scale_pow10 < -Self::MAX_SCALE || scale_pow10 > Self::MAX_SCALE {
            return None;
        }
        Some(Decimal {
            significand,
            scale_pow10,
        })
    }

    /// Returns the significand.
    pub const fn significand(self) -> i128 {
        self.significand
    }

    /// Returns the power of ten.
    pub const fn scale_pow10(self) -> i32 {
        self.scale_pow10
    }

    pub(crate) fn rational(self) -> Option<Rational> {
        Rational::scaled(self.significand, self.scale_pow10)
    }

    pub(crate) fn fields(self, amount: &'static str, scale: &'static str) -> Fields {
        Fields::default()
            .with(amount, Json::text(self.significand))
            .with(scale, Json::Integer(i64::from(self.scale_pow10)))
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.significand < 0 { "-" } else { "" };
        let digits = self.significand.unsigned_abs().to_string();
        let places = self.scale_pow10.unsigned_abs() as usize;
        if self.significand == 0 {
            return f.write_str("0");
        }
        if self.scale_pow10 >= 0 {
            return write!(f, "{sign}{digits}{}", "0".repeat(places));
        }
        let padded = format!("{digits:0>width$}", width = places + 1);
        let (whole, fraction) = padded.split_at(padded.len() - places);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_prints_its_exact_value() {
        for (significand, scale, text) in [
            (-1234, 6, "-1234000000"),
            (21, -1, "2.1"),
            (-5, -3, "-0.005"),
            (0, 6, "0"),
            (i128::MIN, 0, "-170141183460469231731687303715884105728"),
        ] {
            assert_eq!(
                Decimal::new(significand, scale)
                    .map(|value| value.to_string())
                    .as_deref(),
                Some(text)
            );
        }
        assert_eq!(Decimal::new(1, 31), None);
        assert_eq!(Decimal::new(1, -31), None);
    }
}
