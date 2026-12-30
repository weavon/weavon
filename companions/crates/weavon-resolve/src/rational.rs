use std::cmp::Ordering;

use crate::decimal::Decimal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rational {
    numerator: i128,
    denominator: i128,
}

impl Rational {
    pub(crate) const ZERO: Self = Rational::integer(0);
    pub(crate) const ONE: Self = Rational::integer(1);

    pub(crate) const fn integer(value: i128) -> Self {
        Rational {
            numerator: value,
            denominator: 1,
        }
    }

    fn reduced(numerator: i128, denominator: i128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        let divisor = gcd(numerator.unsigned_abs(), denominator.unsigned_abs());
        let divisor = i128::try_from(divisor).ok()?;
        let (numerator, denominator) = (numerator / divisor, denominator / divisor);
        if denominator > 0 {
            return Some(Rational {
                numerator,
                denominator,
            });
        }
        Some(Rational {
            numerator: numerator.checked_neg()?,
            denominator: denominator.checked_neg()?,
        })
    }

    pub(crate) fn scaled(significand: i128, power: i32) -> Option<Self> {
        if significand == 0 {
            return Some(Rational::ZERO);
        }
        let factor = 10_i128.checked_pow(power.unsigned_abs())?;
        if power >= 0 {
            return significand.checked_mul(factor).map(Rational::integer);
        }
        Rational::reduced(significand, factor)
    }

    pub(crate) fn add(self, other: Self) -> Option<Self> {
        let shared = i128::try_from(gcd(
            self.denominator.unsigned_abs(),
            other.denominator.unsigned_abs(),
        ))
        .ok()?;
        let left = self.numerator.checked_mul(other.denominator / shared)?;
        let right = other.numerator.checked_mul(self.denominator / shared)?;
        let denominator = (self.denominator / shared).checked_mul(other.denominator)?;
        Rational::reduced(left.checked_add(right)?, denominator)
    }

    pub(crate) fn sub(self, other: Self) -> Option<Self> {
        self.add(other.negated()?)
    }

    pub(crate) fn mul(self, other: Self) -> Option<Self> {
        let left = Rational::reduced(self.numerator, other.denominator)?;
        let right = Rational::reduced(other.numerator, self.denominator)?;
        Some(Rational {
            numerator: left.numerator.checked_mul(right.numerator)?,
            denominator: left.denominator.checked_mul(right.denominator)?,
        })
    }

    pub(crate) fn div(self, other: Self) -> Option<Self> {
        self.mul(Rational::reduced(other.denominator, other.numerator)?)
    }

    fn negated(self) -> Option<Self> {
        Some(Rational {
            numerator: self.numerator.checked_neg()?,
            ..self
        })
    }

    pub(crate) fn abs(self) -> Option<Self> {
        if self.numerator < 0 {
            return self.negated();
        }
        Some(self)
    }

    pub(crate) const fn is_zero(self) -> bool {
        self.numerator == 0
    }

    pub(crate) fn exact_decimal(self) -> Option<Decimal> {
        let value = self.decimal_bound()?;
        (value.rational()? == self).then_some(value)
    }

    /// Keeps the most decimal places that fit. Rounding toward zero keeps a tolerance conservative.
    pub(crate) fn decimal_bound(self) -> Option<Decimal> {
        let mut significand = self.numerator / self.denominator;
        let mut remainder = (self.numerator % self.denominator).unsigned_abs();
        let denominator = self.denominator.unsigned_abs();
        let mut scale = 0;
        while remainder != 0 && scale > -Decimal::MAX_SCALE {
            let (digit, rest) = next_digit(remainder, denominator);
            let Some(next) = significand
                .checked_mul(10)
                .and_then(|n| n.checked_add(digit * self.numerator.signum()))
            else {
                break;
            };
            significand = next;
            remainder = rest;
            scale -= 1;
        }
        while significand != 0 && significand % 10 == 0 && scale < Decimal::MAX_SCALE {
            significand /= 10;
            scale += 1;
        }
        Decimal::new(significand, scale)
    }
}

fn next_digit(remainder: u128, denominator: u128) -> (i128, u128) {
    let mut digit = 0;
    let mut rest = 0;
    for _ in 0..10 {
        rest += remainder;
        if rest >= denominator {
            rest -= denominator;
            digit += 1;
        }
    }
    (digit, rest)
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_as_continued_fractions(*self, *other)
    }
}

fn compare_as_continued_fractions(mut left: Rational, mut right: Rational) -> Ordering {
    let mut inverted = false;
    loop {
        let whole = left
            .numerator
            .div_euclid(left.denominator)
            .cmp(&right.numerator.div_euclid(right.denominator));
        let rest = (
            left.numerator.rem_euclid(left.denominator),
            right.numerator.rem_euclid(right.denominator),
        );
        let ordering = match (whole, rest) {
            (Ordering::Equal, (0, 0)) => Ordering::Equal,
            (Ordering::Equal, (0, _)) => Ordering::Less,
            (Ordering::Equal, (_, 0)) => Ordering::Greater,
            (Ordering::Equal, (left_rest, right_rest)) => {
                (left.numerator, left.denominator) = (left.denominator, left_rest);
                (right.numerator, right.denominator) = (right.denominator, right_rest);
                inverted = !inverted;
                continue;
            }
            (decided, _) => decided,
        };
        return if inverted {
            ordering.reverse()
        } else {
            ordering
        };
    }
}

const fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fraction(numerator: i128, denominator: i128) -> Rational {
        Rational {
            numerator,
            denominator,
        }
    }

    #[test]
    fn tenths_add_with_no_drift() {
        let tenth = fraction(1, 10);
        let sum = (0..10).try_fold(Rational::ZERO, |sum, _| sum.add(tenth));
        assert_eq!(sum, Some(Rational::ONE));
    }

    #[test]
    fn an_operation_that_does_not_fit_gives_no_number() {
        let large = Rational::integer(i128::MAX);
        assert_eq!(large.add(Rational::ONE), None);
        assert_eq!(large.mul(Rational::integer(2)), None);
        assert_eq!(Rational::integer(i128::MIN).abs(), None);
        assert_eq!(Rational::scaled(1, 39), None);
        assert_eq!(Rational::ONE.div(Rational::ZERO), None);
    }

    #[test]
    fn a_comparison_does_not_overflow() {
        let max = i128::MAX;
        assert!(fraction(max, max - 1) > Rational::ONE);
        assert!(fraction(max - 1, max) < fraction(max, max - 1));
        assert!(fraction(max - 2, max - 1) < fraction(max - 1, max));
        assert!(fraction(-1, 3) < fraction(-1, 4));
        assert!(fraction(-7, 2) < fraction(-10, 3));
        assert_eq!(fraction(2, 6).cmp(&fraction(1, 3)), Ordering::Equal);
    }

    #[test]
    fn only_tolerances_can_round_a_recurring_decimal() {
        let third = fraction(-1, 3);
        assert_eq!(third.exact_decimal(), None);
        assert_eq!(
            third.decimal_bound(),
            Decimal::new(-333_333_333_333_333_333_333_333_333_333, -30)
        );
        let tiny = fraction(1, 3_000_000_000_000_000);
        assert_eq!(tiny.decimal_bound(), Decimal::new(333_333_333_333_333, -30));
        assert_eq!(tiny.exact_decimal(), None);
        assert_eq!(fraction(1_500_000, 1).exact_decimal(), Decimal::new(15, 5));
    }
}
