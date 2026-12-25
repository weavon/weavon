//! The numbers of `\pdfuniformdeviate` and `\pdfnormaldeviate`.
//!
//! D. E. Knuth describes both methods in volume 2 of "The Art of Computer
//! Programming". The numbers come from the subtractive method with the lags 24
//! and 55. The normal deviates come from the ratio method, which is the
//! algorithm R. The order of the numbers and the way to round them agree with the
//! output of pdfTeX.

#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use crate::format::{Formatted, Reader, Stored, Writer, require};
use crate::scaled::rounded_quotient;

const SIZE: usize = 55;
const LAG: usize = 24;
const MODULUS: i32 = 1 << 28;

#[derive(Debug)]
pub(crate) struct Random {
    pub(crate) seed: i32,
    numbers: [i32; SIZE],
    unused: usize,
}

impl Stored for Random {
    fn save(&self, out: &mut Writer) -> Formatted<()> {
        self.seed.save(out)?;
        self.numbers
            .iter()
            .try_for_each(|number| number.save(out))?;
        out.count(self.unused)
    }

    fn load(input: &mut Reader<'_>) -> Formatted<Self> {
        let seed = i32::load(input)?;
        let mut numbers = [0; SIZE];
        for number in &mut numbers {
            *number = i32::load(input)?;
            require((0..MODULUS).contains(number))?;
        }
        let unused = u32::load(input)? as usize;
        require(seed >= 0 && unused <= SIZE)?;
        Ok(Random {
            seed,
            numbers,
            unused,
        })
    }
}

impl Random {
    pub(crate) fn new(seed: i32) -> Self {
        // The method puts the first numbers at places with this distance.
        const DISTANCE: usize = 21;
        const TURNS_BEFORE_USE: usize = 3;
        let seed = seed.saturating_abs();
        let mut number = seed;
        while number >= MODULUS {
            number /= 2;
        }
        let mut random = Random {
            seed,
            numbers: [0; SIZE],
            unused: SIZE - 1,
        };
        let mut next = 1;
        for index in 0..SIZE {
            (number, next) = (next, (number - next).rem_euclid(MODULUS));
            random.numbers[index * DISTANCE % SIZE] = number;
        }
        (0..TURNS_BEFORE_USE).for_each(|_| random.turn());
        random
    }

    fn turn(&mut self) {
        for index in 0..SIZE {
            let other = (index + SIZE - LAG) % SIZE;
            let difference = self.numbers[index] - self.numbers[other];
            self.numbers[index] = difference.rem_euclid(MODULUS);
        }
    }

    fn number(&mut self) -> i32 {
        if self.unused == 0 {
            self.turn();
            self.unused = SIZE;
        }
        self.unused -= 1;
        self.numbers[self.unused]
    }

    /// Returns a number between zero and `limit`, but not `limit` itself.
    pub(crate) fn uniform(&mut self, limit: i32) -> i32 {
        let product = i64::from(limit) * i64::from(self.number());
        let number = quotient(product, i64::from(MODULUS));
        if number == limit { 0 } else { number }
    }

    /// Returns a number of the normal distribution with the mean 0 and the
    /// standard deviation 65536. Returns `None` for a pair of numbers that the
    /// method does not use, which is one of four pairs.
    pub(crate) fn normal(&mut self) -> Option<i32> {
        const UNIT: f64 = 65_536.0;
        /// The square root of 8/e as a multiple of 1/65536.
        const LARGEST: i64 = 112_429;
        let modulus = i64::from(MODULUS);
        let above_middle = i64::from(self.number() - MODULUS / 2);
        let part = quotient(LARGEST * above_middle, modulus);
        let divisor = self.number();
        if part.abs() >= divisor {
            return None;
        }
        let ratio = quotient(i64::from(part) * modulus, i64::from(divisor));
        let square = (f64::from(ratio) / UNIT).powi(2);
        let limit = -4.0 * (f64::from(divisor) / f64::from(MODULUS)).ln();
        (square <= limit).then_some(ratio)
    }
}

fn quotient(number: i64, divisor: i64) -> i32 {
    let quotient = rounded_quotient(number, divisor);
    quotient
        .and_then(|quotient| i32::try_from(quotient).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_agree_with_pdftex() {
        let mut random = Random::new(1_234_567);
        let numbers = [1_000_000, 1_000_000, -50, 0].map(|limit| random.uniform(limit));
        assert_eq!(numbers, [207_514, 962_483, -6, 0]);
        let mut normal = || (0..100).find_map(|_| random.normal());
        let numbers = [(); 5].map(|()| normal());
        let expected = [37_077, -97_112, 16_665, 57_161, -54_404];
        assert_eq!(numbers, expected.map(Some));
    }

    #[test]
    fn each_seed_gives_numbers_in_the_range() {
        for seed in [0, 1, -5, MODULUS, i32::MAX, i32::MIN] {
            let mut random = Random::new(seed);
            assert!(random.seed >= 0);
            for limit in [1, 7, -7, i32::MAX, i32::MIN + 1, i32::MIN] {
                for _ in 0..200 {
                    let number = i64::from(random.uniform(limit));
                    assert!(number.abs() < i64::from(limit).abs(), "{seed} {limit}");
                    assert!(number * i64::from(limit) >= 0, "{seed} {limit}");
                }
            }
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    fn with_any_number() -> Random {
        let number = kani::any();
        kani::assume((0..MODULUS).contains(&number));
        Random {
            seed: 0,
            numbers: [number; SIZE],
            unused: SIZE,
        }
    }

    #[kani::proof]
    fn each_uniform_number_is_below_its_limit() {
        let limit: i32 = kani::any();
        let number = i64::from(with_any_number().uniform(limit));
        assert!(number.abs() < i64::from(limit).abs() || limit == 0 && number == 0);
    }
}
