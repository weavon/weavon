#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::fmt::Write;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// A dimension in scaled points. One point has 65,536 scaled points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Scaled(pub i32);

/// The sums of sizes wrap at 32 bits, as in TeX.
impl Add for Scaled {
    type Output = Scaled;

    fn add(self, other: Scaled) -> Scaled {
        Scaled(self.0.wrapping_add(other.0))
    }
}

impl Sub for Scaled {
    type Output = Scaled;

    fn sub(self, other: Scaled) -> Scaled {
        Scaled(self.0.wrapping_sub(other.0))
    }
}

impl Neg for Scaled {
    type Output = Scaled;

    fn neg(self) -> Scaled {
        Scaled(self.0.wrapping_neg())
    }
}

impl AddAssign for Scaled {
    fn add_assign(&mut self, other: Scaled) {
        *self = *self + other;
    }
}

impl SubAssign for Scaled {
    fn sub_assign(&mut self, other: Scaled) {
        *self = *self - other;
    }
}

impl Scaled {
    pub(crate) const ZERO: Scaled = Scaled(0);
    pub(crate) const MAX: Scaled = Scaled(MAX_DIMEN);

    pub(crate) fn excess_over(self, other: Scaled) -> i64 {
        i64::from(self.0) - i64::from(other.0)
    }

    pub(crate) fn half(self) -> Scaled {
        // TeX rounds the half of an odd number up.
        Scaled(if self.0 & 1 == 1 {
            self.0.wrapping_add(1) / 2
        } else {
            self.0 / 2
        })
    }

    pub(crate) fn times(self, count: i32) -> Scaled {
        Scaled(self.0.wrapping_mul(count))
    }

    /// `self * count / 1000`, with the rounding of pdfTeX. A positive result
    /// is the nearest size, and a negative one goes toward zero.
    pub(crate) fn thousandths(self, count: i32) -> Scaled {
        let product = i64::from(self.0) * i64::from(count);
        let size = (product + if product > 0 { 500 } else { 0 }) / 1000;
        Scaled(size.clamp(-i64::from(i32::MAX), i64::from(i32::MAX)) as i32)
    }

    pub(crate) fn ratio(self, numerator: i32, denominator: i32) -> Scaled {
        let product = i64::from(self.0) * i64::from(numerator);
        let quotient = product.checked_div(i64::from(denominator)).unwrap_or(0);
        Scaled(quotient.clamp(-i64::from(i32::MAX), i64::from(i32::MAX)) as i32)
    }
}

pub(crate) const INFINITELY_BAD: i32 = 10_000;

/// The badness of a line that needs `excess` and has `available` stretch or
/// shrink. It is approximately 100 times the cube of the ratio.
pub(crate) fn badness(excess: i64, available: Scaled) -> i32 {
    // The limits keep the products below 31 bits, and TeX documents depend on
    // the exact result of the rounding.
    const SMALL_EXCESS: i64 = 7_230_584;
    const LARGE_AVAILABLE: i64 = 1_663_497;
    const LARGEST_RATIO: i64 = 1_290;
    let available = i64::from(available.0);
    if excess == 0 {
        return 0;
    }
    if excess < 0 || available <= 0 {
        return INFINITELY_BAD;
    }
    let ratio = if excess <= SMALL_EXCESS {
        excess * 297 / available
    } else if available >= LARGE_AVAILABLE {
        excess / (available / 297)
    } else {
        excess
    };
    if ratio > LARGEST_RATIO {
        return INFINITELY_BAD;
    }
    ((ratio * ratio * ratio + (1 << 17)) >> 18) as i32
}

pub(crate) const MAX_DIMEN: i32 = (1 << 30) - 1;
pub(crate) const UNITY: i64 = 1 << 16;

/// The strength of a stretch or shrink component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[repr(u8)]
pub(crate) enum Order {
    /// A length in points or in math units.
    #[default]
    Normal,
    /// The unit `fil`.
    Fil,
    /// The unit `fill`.
    Fill,
    /// The unit `filll`.
    Filll,
}

/// A space with its stretch and its shrink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Glue {
    /// The natural width.
    pub width: Scaled,
    /// The stretch component.
    pub stretch: Scaled,
    /// The unit of the stretch component.
    pub stretch_order: Order,
    /// The shrink component.
    pub shrink: Scaled,
    /// The unit of the shrink component.
    pub shrink_order: Order,
    /// Tells that the glue does not come from a register or a parameter. At the
    /// edge of a line, pdfTeX ignores only the zero glue of a register.
    pub is_new: bool,
}

impl Glue {
    pub(crate) fn rigid(width: i32) -> Glue {
        Glue {
            width: Scaled(width),
            is_new: true,
            ..Glue::default()
        }
    }

    /// Gives a component of size zero the unit points.
    pub(crate) fn normalized(self) -> Glue {
        let order = |size: Scaled, order| match size {
            Scaled(0) => Order::Normal,
            _ => order,
        };
        Glue {
            stretch_order: order(self.stretch, self.stretch_order),
            shrink_order: order(self.shrink, self.shrink_order),
            ..self
        }
    }

    pub(crate) fn is_zero(self) -> bool {
        [self.width, self.stretch, self.shrink] == [Scaled(0); 3]
    }

    pub(crate) fn negated(self) -> Glue {
        Glue {
            width: Scaled(self.width.0.wrapping_neg()),
            stretch: Scaled(self.stretch.0.wrapping_neg()),
            shrink: Scaled(self.shrink.0.wrapping_neg()),
            is_new: true,
            ..self
        }
    }

    pub(crate) fn try_map(self, change: impl Fn(i32) -> Option<i32>) -> Option<Glue> {
        Some(Glue {
            width: Scaled(change(self.width.0)?),
            stretch: Scaled(change(self.stretch.0)?),
            shrink: Scaled(change(self.shrink.0)?),
            ..self
        })
    }

    /// Adds `other`, or subtracts it when `negative` is set. A component of
    /// `other` with a stronger unit replaces the component, and TeX then keeps
    /// its sign in a subtraction too.
    pub(crate) fn plus(self, other: Glue, negative: bool, max: i32) -> Option<Glue> {
        let sum = |a: Scaled, b: Scaled| {
            let step = i64::from(b.0) * if negative { -1 } else { 1 };
            within(i64::from(a.0) + step, max).map(Scaled)
        };
        let component = |a: (Scaled, Order), b: (Scaled, Order)| match a.1.cmp(&b.1) {
            std::cmp::Ordering::Equal => Some((sum(a.0, b.0)?, a.1)),
            std::cmp::Ordering::Less if b.0 != Scaled(0) => Some(b),
            _ => Some(a),
        };
        let (stretch, stretch_order) = component(
            (self.stretch, self.stretch_order),
            (other.stretch, other.stretch_order),
        )?;
        let (shrink, shrink_order) = component(
            (self.shrink, self.shrink_order),
            (other.shrink, other.shrink_order),
        )?;
        Some(Glue {
            width: sum(self.width, other.width)?,
            stretch,
            stretch_order,
            shrink,
            shrink_order,
            is_new: true,
        })
    }

    pub(crate) fn write(self, out: &mut String, unit: &str) {
        write_scaled(out, self.width.0, unit);
        for (word, size, order) in [
            (" plus ", self.stretch, self.stretch_order),
            (" minus ", self.shrink, self.shrink_order),
        ] {
            if size.0 != 0 {
                out.push_str(word);
                write_scaled(
                    out,
                    size.0,
                    match order {
                        Order::Normal => unit,
                        Order::Fil => "fil",
                        Order::Fill => "fill",
                        Order::Filll => "filll",
                    },
                );
            }
        }
    }
}

pub(crate) fn within(value: i64, max: i32) -> Option<i32> {
    (value.abs() <= max as i64).then_some(value as i32)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Factor {
    pub(crate) whole: i64,
    pub(crate) part: i64,
}

impl Factor {
    const TOO_LARGE_IN_EACH_UNIT: i64 = i32::MAX as i64;

    pub(crate) fn times(self, size: i32) -> i64 {
        let size = i64::from(size);
        self.whole * size + times_ratio(size, self.part, UNITY).0
    }

    pub(crate) fn points(self) -> i64 {
        self.whole * UNITY + self.part
    }

    pub(crate) fn points_of_ratio(self, numerator: i64, denominator: i64) -> i64 {
        let (whole, rest) = times_ratio(self.whole, numerator, denominator);
        whole * UNITY + (numerator * self.part + UNITY * rest) / denominator
    }

    pub(crate) fn in_true_units(self, mag: i64) -> Factor {
        let (whole, rest) = times_ratio(self.whole, 1000, mag);
        let part = (1000 * self.part + UNITY * rest) / mag;
        Factor {
            whole: (whole + part / UNITY).min(Self::TOO_LARGE_IN_EACH_UNIT),
            part: part % UNITY,
        }
    }
}

fn times_ratio(x: i64, n: i64, d: i64) -> (i64, i64) {
    let product = x * n;
    (product / d, product % d)
}

pub(crate) fn rounded_quotient(n: i64, d: i64) -> Option<i64> {
    let [dividend, divisor] = [n, d].map(|number| u128::from(number.unsigned_abs()));
    let quotient = (2 * dividend + divisor).checked_div(2 * divisor)?;
    let quotient = i64::try_from(quotient).unwrap_or(i64::MAX);
    Some(if (n < 0) == (d < 0) {
        quotient
    } else {
        -quotient
    })
}

pub(crate) fn fraction(digits: &[u8]) -> i64 {
    let sum = digits
        .iter()
        .rev()
        .fold(0, |sum, digit| (sum + i64::from(*digit) * (2 * UNITY)) / 10);
    (sum + 1) / 2
}

/// Writes a dimension with the fewest decimal digits that give it back.
pub(crate) fn write_scaled(out: &mut String, value: i32, unit: &str) {
    if value < 0 {
        out.push('-');
    }
    let value = i64::from(value).abs();
    let _ = write!(out, "{}.", value / UNITY);
    let mut rest = 10 * (value % UNITY) + 5;
    let mut delta = 10;
    loop {
        if delta > UNITY {
            rest += UNITY / 2 - 50_000;
        }
        out.push(char::from(b'0' + (rest / UNITY) as u8));
        rest = 10 * (rest % UNITY);
        delta *= 10;
        if rest <= delta {
            break;
        }
    }
    out.push_str(unit);
}

const ROMAN: [(i32, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

/// Writes the digits of `\romannumeral`. A number below 1 has no digits.
pub(crate) fn roman(mut number: i32) -> impl Iterator<Item = char> {
    let mut row = 0;
    std::iter::from_fn(move || {
        while let Some((value, digits)) = ROMAN.get(row) {
            if number >= *value {
                number -= value;
                return Some(*digits);
            }
            row += 1;
        }
        None
    })
    .flat_map(str::chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_quotient_stays_in_its_range() {
        const MAX: i64 = i64::MAX;
        for (n, d, expected) in [
            (7, 2, 4),
            (-7, 2, -4),
            (7, -3, -2),
            (MAX, 1, MAX),
            (MAX, 2, 1 << 62),
            (MAX, MAX, 1),
            (1, MAX, 0),
            (i64::MIN, 1, -MAX),
            (i64::MIN, -1, MAX),
            (i64::MIN, i64::MIN, 1),
        ] {
            assert_eq!(rounded_quotient(n, d), Some(expected), "{n} {d}");
        }
        assert_eq!(rounded_quotient(1, 0), None);
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::scan::UNITS;

    fn any_scanned_factor() -> Factor {
        let factor = Factor {
            whole: i64::from(kani::any::<i32>()).abs(),
            part: kani::any(),
        };
        kani::assume((0..=UNITY).contains(&factor.part));
        factor
    }

    fn any_mag() -> i64 {
        let mag = kani::any();
        kani::assume((1..=32_768).contains(&mag));
        mag
    }

    #[kani::proof]
    fn a_true_factor_stays_in_the_range_of_a_factor() {
        let factor = any_scanned_factor().in_true_units(any_mag());
        assert!((0..=Factor::TOO_LARGE_IN_EACH_UNIT).contains(&factor.whole));
        assert!((0..UNITY).contains(&factor.part));
    }

    #[kani::proof]
    fn each_size_of_a_factor_fits() {
        let factor = any_scanned_factor();
        assert!(factor.points() >= 0);
        let _ = factor.times(kani::any());
        for (_, numerator, denominator) in UNITS {
            assert!(factor.points_of_ratio(numerator, denominator) >= 0);
        }
    }

    #[kani::proof]
    fn the_largest_true_factor_is_too_large_in_each_unit() {
        let factor = Factor {
            whole: Factor::TOO_LARGE_IN_EACH_UNIT,
            part: 0,
        };
        assert!(within(factor.whole, MAX_DIMEN).is_none());
        assert!(within(factor.points(), MAX_DIMEN).is_none());
        for (_, numerator, denominator) in UNITS {
            let size = factor.points_of_ratio(numerator, denominator);
            assert!(within(size, MAX_DIMEN).is_none());
        }
    }

    #[kani::proof]
    fn each_badness_is_in_its_range() {
        let excess = Scaled(kani::any()).excess_over(Scaled(kani::any()));
        let badness = badness(excess, Scaled(kani::any()));
        assert!((0..=INFINITELY_BAD).contains(&badness));
        assert!(excess != 0 || badness == 0);
        assert!(excess >= 0 || badness == INFINITELY_BAD);
    }

    #[kani::proof]
    fn each_glue_has_a_negative() {
        let width: i32 = kani::any();
        let glue = Glue::rigid(width).negated();
        assert!(width == i32::MIN || glue.width.0 == -width);
        assert!(glue.negated().width.0 == width);
    }
}
