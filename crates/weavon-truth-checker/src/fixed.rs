//! Exact decimal values and the interval that a rounded number stands for.

use std::cmp::Ordering;

/// An exact decimal, equal to `coefficient times ten to the exponent`.
#[derive(Debug, Clone, Copy)]
pub struct Fixed {
    units: i128,
    exponent: i32,
}

impl Fixed {
    /// Zero.
    pub const ZERO: Self = Self::new(0, 0);

    /// Makes the value `coefficient times ten to the exponent`.
    #[must_use]
    pub const fn new(units: i128, exponent: i32) -> Self {
        Self { units, exponent }
    }

    /// The signed integer part of the representation.
    #[must_use]
    pub const fn units(self) -> i128 {
        self.units
    }

    /// The power of ten that multiplies [`Fixed::units`].
    #[must_use]
    pub const fn exponent(self) -> i32 {
        self.exponent
    }

    /// Whether the value is zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.units == 0
    }

    fn units_at(self, exponent: i32) -> Option<i128> {
        if self.units == 0 {
            return Some(0);
        }
        let shift = u32::try_from(self.exponent.checked_sub(exponent)?).ok()?;
        10_i128.checked_pow(shift)?.checked_mul(self.units)
    }

    fn aligned(self, other: Self) -> Option<(i128, i128, i32)> {
        let exponent = match (self.units, other.units) {
            (0, _) => other.exponent,
            (_, 0) => self.exponent,
            _ => self.exponent.min(other.exponent),
        };
        Some((
            self.units_at(exponent)?,
            other.units_at(exponent)?,
            exponent,
        ))
    }

    /// The exact sum, or `None` when it does not fit in an `i128`.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let (left, right, exponent) = self.aligned(other)?;
        Some(Self::new(left.checked_add(right)?, exponent))
    }

    /// The exact difference, or `None` when it does not fit in an `i128`.
    #[must_use]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        let (left, right, exponent) = self.aligned(other)?;
        Some(Self::new(left.checked_sub(right)?, exponent))
    }

    /// The value with the opposite sign.
    #[must_use]
    pub fn checked_neg(self) -> Option<Self> {
        Some(Self::new(self.units.checked_neg()?, self.exponent))
    }

    /// The value without its sign.
    #[must_use]
    pub fn checked_abs(self) -> Option<Self> {
        Some(Self::new(self.units.checked_abs()?, self.exponent))
    }

    /// Multiplies by a power of ten.
    #[must_use]
    pub fn scaled(self, power: i32) -> Option<Self> {
        Some(Self::new(self.units, self.exponent.checked_add(power)?))
    }

    /// Compares two values, or `None` when they cannot be aligned.
    #[must_use]
    pub fn checked_cmp(self, other: Self) -> Option<Ordering> {
        let (left, right, _) = self.aligned(other)?;
        Some(left.cmp(&right))
    }
}

/// Two values are equal when they are the same number: `10 * 10^0` equals
/// `1 * 10^1`.
impl PartialEq for Fixed {
    fn eq(&self, other: &Self) -> bool {
        self.checked_cmp(*other) == Some(Ordering::Equal)
    }
}

/// The range of true values that a printed number stands for.
///
/// A number printed with `d` decimals stands for every value from
/// `v - 0.5 * 10^-d` to `v + 0.5 * 10^-d`. Adding two intervals adds their
/// radii, so a sum of `k` printed numbers has a radius of `k` half steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    /// The printed value.
    pub center: Fixed,
    /// The largest rounding error, never negative.
    pub radius: Fixed,
}

impl Interval {
    /// The sum of no numbers.
    pub const ZERO: Self = Self {
        center: Fixed::ZERO,
        radius: Fixed::ZERO,
    };

    /// The interval of a value printed in steps of `10^step_exponent`.
    #[must_use]
    pub fn of_printed(center: Fixed, step_exponent: i32) -> Option<Self> {
        Some(Self {
            center,
            radius: Fixed::new(5, step_exponent.checked_sub(1)?),
        })
    }

    fn valid_radius(self) -> Option<Fixed> {
        (self.radius.units() >= 0).then_some(self.radius)
    }

    /// The interval of the sum.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            center: self.center.checked_add(other.center)?,
            radius: self.valid_radius()?.checked_add(other.valid_radius()?)?,
        })
    }

    /// The interval of the value with the opposite sign.
    #[must_use]
    pub fn checked_neg(self) -> Option<Self> {
        Some(Self {
            center: self.center.checked_neg()?,
            radius: self.valid_radius()?,
        })
    }

    /// Whether one true value can lie in both intervals.
    #[must_use]
    pub fn overlaps(self, other: Self) -> Option<bool> {
        let gap = self.center.checked_sub(other.center)?.checked_abs()?;
        let reach = self.valid_radius()?.checked_add(other.valid_radius()?)?;
        Some(gap.checked_cmp(reach)? != Ordering::Greater)
    }
}
