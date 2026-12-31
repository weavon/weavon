//! The two length units of the Office formats, as separate types.

use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// EMUs (English Metric Units) in one twip.
pub const EMU_PER_TWIP: i64 = 635;

macro_rules! length {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub i64);

        impl $name {
            /// No length.
            pub const ZERO: Self = Self(0);

            /// This length, or zero when it is negative.
            #[must_use]
            pub fn at_least_zero(self) -> Self {
                self.max(Self::ZERO)
            }

            /// `self * numerator / denominator`, to the nearest unit with a half away from
            /// zero. Gives zero when the denominator is zero.
            #[must_use]
            pub fn scale(self, numerator: i64, denominator: i64) -> Self {
                Self(mul_div(self.0, numerator, denominator))
            }
        }

        impl Add for $name {
            type Output = Self;
            fn add(self, other: Self) -> Self {
                Self(self.0.saturating_add(other.0))
            }
        }

        impl Sub for $name {
            type Output = Self;
            fn sub(self, other: Self) -> Self {
                Self(self.0.saturating_sub(other.0))
            }
        }

        impl Neg for $name {
            type Output = Self;
            fn neg(self) -> Self {
                Self(self.0.saturating_neg())
            }
        }

        impl AddAssign for $name {
            fn add_assign(&mut self, other: Self) {
                *self = *self + other;
            }
        }

        impl SubAssign for $name {
            fn sub_assign(&mut self, other: Self) {
                *self = *self - other;
            }
        }

        impl Sum for $name {
            fn sum<I: Iterator<Item = Self>>(lengths: I) -> Self {
                lengths.fold(Self::ZERO, Add::add)
            }
        }
    };
}

length! {
    /// A length in twips, 1/1440 inch. WordprocessingML uses this unit.
    Twips
}

length! {
    /// A length in EMUs, 1/914400 inch. DrawingML uses this unit.
    Emu
}

impl Twips {
    /// This length in points.
    #[must_use]
    pub fn to_points(self) -> f64 {
        self.0 as f64 / 20.0
    }

    /// This length in EMUs, limited to the range of an `i64`.
    #[must_use]
    pub fn to_emu(self) -> Emu {
        Emu(self.0.saturating_mul(EMU_PER_TWIP))
    }

    /// The width of a border line of `eighths` of a point (`w:sz`), rounded up to a whole twip.
    #[must_use]
    pub fn border(eighths: i64) -> Self {
        Self::from_eighths(eighths, 2)
    }

    /// Half the width of a border line of `eighths` of a point (`w:sz`), rounded up to a whole
    /// twip.
    #[must_use]
    pub fn half_border(eighths: i64) -> Self {
        Self::from_eighths(eighths, 4)
    }

    fn from_eighths(eighths: i64, divisor: i128) -> Self {
        let rounded = (i128::from(eighths.max(0)) * 5 + divisor - 1) / divisor;
        Self(i64::try_from(rounded).unwrap_or(i64::MAX))
    }
}

impl Emu {
    /// This length in points.
    #[must_use]
    pub fn to_points(self) -> f64 {
        self.0 as f64 / 12_700.0
    }

    /// This length in twips, to the nearest twip.
    #[must_use]
    pub fn to_twips(self) -> Twips {
        Twips(mul_div(self.0, 1, EMU_PER_TWIP))
    }
}

/// `value * numerator / denominator`, to the nearest integer with a half away from zero.
pub(crate) fn mul_div(value: i64, numerator: i64, denominator: i64) -> i64 {
    if denominator == 0 {
        return 0;
    }
    let product = i128::from(value) * i128::from(numerator);
    let denominator = i128::from(denominator);
    let half = denominator.abs() / 2;
    let same_sign = (product < 0) == (denominator < 0);
    let rounded = if same_sign {
        (product.abs() + half) / denominator.abs()
    } else {
        -((product.abs() + half) / denominator.abs())
    };
    i64::try_from(rounded).unwrap_or(if rounded < 0 { i64::MIN } else { i64::MAX })
}
