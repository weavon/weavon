//! Exact arithmetic and the sign test against independent formulas.

use crate::fixtures::fuel;
use std::cmp::Ordering;
use weavon_base::Fuel;
use weavon_proof_check::{
    Error,
    arithmetic::{BigRational, Fraction},
    living::paired_sign_95,
};

fn exact(num: i128, den: i128) -> BigRational {
    BigRational::from_wire(Fraction { num, den }, &mut fuel()).unwrap()
}

/// Random fractions whose parts are often near a limb or `i128` boundary.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn part(&mut self) -> i128 {
        let limb = |x: u64| match x % 5 {
            0 => 0,
            1 => 0xffff_ffff,
            2 => 0x8000_0000,
            _ => (x >> 20) as u32,
        };
        let wide = (0..4).fold(0u128, |n, _| n << 32 | u128::from(limb(self.next())));
        (wide >> (self.next() % 128)) as i128
    }
    fn fraction(&mut self) -> BigRational {
        let num = exact(self.part(), 1);
        loop {
            let den = exact(self.part(), 1);
            if den.signum() != 0 {
                return num.div(&den, &mut fuel()).unwrap();
            }
        }
    }
}

#[test]
fn arithmetic_obeys_the_field_laws() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let f = &mut fuel();
    let mut wide = 0;
    for _ in 0..4000 {
        let [a, b, c] = [(); 3].map(|()| random.fraction());
        let sum = a.add(&b, f).unwrap();
        let product = a.mul(&b, f).unwrap();
        assert_eq!(sum, b.add(&a, f).unwrap());
        assert_eq!(product, b.mul(&a, f).unwrap());
        assert_eq!(sum.sub(&b, f).unwrap(), a);
        if b.signum() != 0 {
            assert_eq!(product.div(&b, f).unwrap(), a);
        }
        let left = c.mul(&sum, f).unwrap();
        let right = c
            .mul(&a, f)
            .unwrap()
            .add(&c.mul(&b, f).unwrap(), f)
            .unwrap();
        assert_eq!(left, right);
        let gap = left.sub(&a, f).unwrap().signum();
        assert_eq!(left.cmp(&a, f).unwrap(), gap.cmp(&0));
        assert_eq!(a.cmp(&left, f).unwrap(), 0.cmp(&gap));

        let floor = left.floor(f).unwrap();
        let above = floor.add(&exact(1, 1), f).unwrap();
        assert!(floor.is_integer());
        assert_ne!(floor.cmp(&left, f).unwrap(), Ordering::Greater);
        assert_eq!(left.cmp(&above, f).unwrap(), Ordering::Less);
        assert_eq!(floor == left, left.is_integer());
        assert_eq!(left.neg(f).unwrap().signum(), -left.signum());
        match left.to_wire(f) {
            Ok(x) => assert_eq!(BigRational::from_wire(x, f).unwrap(), left),
            Err(e) => {
                assert_eq!(e, Error::Range);
                wide += 1;
            }
        }
    }
    assert!(wide > 1000, "{wide}");
}

#[test]
fn small_results_equal_machine_integers() {
    let f = &mut fuel();
    let gcd = |mut a: i128, mut b: i128| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.abs()
    };
    let wire = |num: i128, den: i128| {
        let common = gcd(num, den) * den.signum();
        Ok(Fraction {
            num: num / common,
            den: den / common,
        })
    };
    let all = || (-7..=7).flat_map(|n| (1..=6).map(move |d| (n, d)));
    for (a, b) in all().filter(|x| gcd(x.0, x.1) == 1) {
        for (c, d) in all().filter(|x| gcd(x.0, x.1) == 1) {
            let (x, y) = (exact(a, b), exact(c, d));
            assert_eq!(x.add(&y, f).unwrap().to_wire(f), wire(a * d + c * b, b * d));
            assert_eq!(x.sub(&y, f).unwrap().to_wire(f), wire(a * d - c * b, b * d));
            assert_eq!(x.mul(&y, f).unwrap().to_wire(f), wire(a * c, b * d));
            assert_eq!(x.cmp(&y, f).unwrap(), (a * d).cmp(&(c * b)));
            match x.div(&y, f) {
                Ok(x) => assert_eq!(x.to_wire(f), wire(a * d, b * c)),
                Err(e) => assert_eq!((e, c), (Error::ZeroDenominator, 0)),
            }
        }
        assert_eq!(exact(a, b).floor(f).unwrap(), exact(a.div_euclid(b), 1));
    }
    assert_eq!(exact(-1, 2).floor(f).unwrap(), exact(-1, 1));
}

#[test]
fn the_ends_of_the_range_do_not_overflow() {
    let f = &mut fuel();
    let (min, max) = (exact(i128::MIN, 1), exact(i128::MAX, 1));
    let least = exact(1, i128::MAX);
    assert_eq!(min.neg(f).unwrap().to_wire(f), Err(Error::Range));
    assert_eq!(min.neg(f).unwrap().neg(f).unwrap(), min);
    assert_eq!(min.neg(f).unwrap().sub(&exact(1, 1), f).unwrap(), max);
    assert_eq!(min.mul(&min, f).unwrap().div(&min, f).unwrap(), min);
    assert_eq!(min.div(&min, f).unwrap(), exact(1, 1));
    assert_eq!(min.div(&exact(-1, 1), f).unwrap(), min.neg(f).unwrap());
    assert_eq!(min.cmp(&max, f).unwrap(), Ordering::Less);
    assert_eq!(min.add(&least, f).unwrap().floor(f).unwrap(), min);
    assert_eq!(
        min.sub(&least, f).unwrap().floor(f).unwrap(),
        min.sub(&exact(1, 1), f).unwrap()
    );
    assert_eq!(least.mul(&max, f).unwrap(), exact(1, 1));

    let read = |num, den| BigRational::from_wire(Fraction { num, den }, &mut fuel()).map(|_| ());
    assert_eq!(read(1, 0), Err(Error::ZeroDenominator));
    for (num, den) in [
        (1, -1),
        (0, 2),
        (2, 4),
        (i128::MIN, 2),
        (1, i128::MIN),
        (i128::MIN, i128::MIN),
    ] {
        assert_eq!(read(num, den), Err(Error::Range), "{num}/{den}");
    }
    assert_eq!(read(i128::MIN, i128::MAX), Ok(()));
}

#[test]
fn a_long_product_returns_to_one() {
    let mut random = Random(7);
    let f = &mut fuel();
    let mut factors: Vec<_> = (0..60).map(|_| random.fraction()).collect();
    factors.retain(|x| x.signum() != 0);
    let mut x = exact(1, 1);
    for factor in &factors {
        x = x.mul(factor, f).unwrap();
    }
    assert_eq!(x.to_wire(f), Err(Error::Range));
    for factor in &factors {
        x = x.div(factor, f).unwrap();
    }
    assert_eq!(x, exact(1, 1));
}

/// A result that fits is exact even when its unreduced form does not fit.
#[test]
fn a_wide_operand_cancels_before_the_limit() {
    let f = &mut fuel();
    let one = exact(1, 1);
    let mut a = exact(2, 1);
    for _ in 0..16 {
        a = a.mul(&a, f).unwrap();
    }
    let b = a.add(&one, f).unwrap();
    let c = b.add(&one, f).unwrap();
    let (x, y) = (a.div(&b, f).unwrap(), b.div(&c, f).unwrap());
    assert_eq!(x.cmp(&y, f).unwrap(), Ordering::Less);
    assert_eq!(y.cmp(&x, f).unwrap(), Ordering::Greater);
    assert_eq!(x.cmp(&x, f).unwrap(), Ordering::Equal);
    assert_eq!(x.neg(f).unwrap().cmp(&y, f).unwrap(), Ordering::Less);
    let (low, high) = (y.neg(f).unwrap(), x.neg(f).unwrap());
    assert_eq!(low.cmp(&high, f).unwrap(), Ordering::Less);
    let rest = one.div(&b, f).unwrap();
    assert_eq!(x.add(&rest, f).unwrap(), one);
    assert_eq!(one.sub(&x, f).unwrap(), rest);
    assert_eq!(x.sub(&x, f).unwrap(), exact(0, 1));
    assert_eq!(x.mul(&y, f).unwrap(), a.div(&c, f).unwrap());
    assert_eq!(a.div(&c, f).unwrap().div(&y, f).unwrap(), x);
    assert_eq!(x.floor(f).unwrap(), exact(0, 1));
    assert_eq!(b.div(&a, f).unwrap().floor(f).unwrap(), one);
    // `2^131072` has one bit more than the limit, and nothing cancels.
    for wide in [a.mul(&a, f), a.div(&one.div(&a, f).unwrap(), f)] {
        assert_eq!(wide, Err(Error::Range));
    }
    let sum = rest.add(&one.div(&a, f).unwrap(), f);
    assert_eq!(sum, Err(Error::Range));
}

#[test]
fn a_wide_product_stops_at_the_budget() {
    let min = exact(i128::MIN, 1);
    let square = |f: &mut Fuel| min.mul(&min, f).map(|_| ());
    assert!(matches!(
        square(&mut Fuel::new(0, 1 << 20, 1)),
        Err(Error::Budget(_))
    ));
    assert!(matches!(
        square(&mut Fuel::new(1 << 20, 2, 1)),
        Err(Error::Budget(_))
    ));
    assert_eq!(square(&mut fuel()), Ok(()));
}

/// Compare each count of signs with binomial sums from Pascal's triangle.
#[test]
fn the_sign_test_is_exact_for_each_sample() {
    let mut row = vec![1u128];
    for n in 1..=120 {
        let next = |k: usize| {
            let left = if k > 0 { row[k - 1] } else { 0 };
            left + row.get(k).copied().unwrap_or(0)
        };
        row = (0..=n).map(next).collect();
        let all = 1u128 << n;
        for negative in 0..=n {
            let values = (1..=n as i128).map(|x| x - negative as i128);
            let values: Vec<_> = values.map(|x| if x <= 0 { x - 1 } else { x }).collect();
            let answer = paired_sign_95(&values, &mut fuel()).unwrap();
            if n < 6 {
                assert_eq!(answer, None);
                continue;
            }
            let answer = answer.unwrap();
            let rare = negative.min(n - negative);
            let twice = (2 * row[..=rare].iter().sum::<u128>()).min(all);
            let p = exact(answer.p.num, answer.p.den);
            let scaled = p.mul(&exact(1 << (n - n / 2), 1), &mut fuel()).unwrap();
            let scaled = scaled.mul(&exact(1 << (n / 2), 1), &mut fuel()).unwrap();
            assert_eq!(scaled, exact(twice as i128, 1), "{n} {negative}");
            assert_eq!(answer.significant, twice * 20 <= all);
            // The widest tail that holds at most 2.5% on each side.
            let mut cut = 0;
            while 40 * row[..=cut + 1].iter().sum::<u128>() <= all {
                cut += 1;
            }
            assert_eq!(
                (answer.low, answer.high),
                (values[cut], values[n - 1 - cut])
            );
            assert_eq!(answer.significant, answer.low > 0 || answer.high < 0);
        }
    }
}

#[test]
fn the_sign_test_drops_zeros_and_bounds_its_sample() {
    let test = |xs: &[i128]| paired_sign_95(xs, &mut fuel());
    let six = test(&[4, 9, 1, 7, 2, 5]).unwrap().unwrap();
    assert_eq!(
        (six.direction, six.p, six.significant),
        (1, Fraction { num: 1, den: 32 }, true)
    );
    assert_eq!((six.low, six.high), (1, 9));
    let even = test(&[-3, -2, -1, 3, 4, 5]).unwrap().unwrap();
    assert_eq!(
        (even.direction, even.p, even.significant),
        (1, Fraction::integer(1), false)
    );
    assert_eq!(test(&[1, 1, 1, 1, 1, 0]), Ok(None));
    assert_eq!(test(&[0; 120]), Ok(None));
    assert_eq!(test(&[1; 121]), Err(Error::Range));
    let ends = test(&[
        i128::MIN,
        i128::MIN,
        i128::MIN,
        i128::MIN,
        i128::MIN,
        i128::MAX,
    ]);
    assert_eq!(ends.unwrap().unwrap().direction, -1);
    let ends = test(&[i128::MAX; 7]).unwrap().unwrap();
    assert_eq!((ends.direction, ends.low), (1, i128::MAX));
}
