//! The closed identifier forms of the wire.

use crate::{Error, R, V};
use weavon_base::{BudgetError, Fuel};

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `[A-Za-z0-9][A-Za-z0-9_.:/-]*` with at most `max` bytes.
fn slug(s: &str, max: usize) -> bool {
    let tail = |&b: &u8| word(b) || matches!(b, b'.' | b':' | b'/' | b'-');
    s.len() <= max
        && s.as_bytes()
            .split_first()
            .is_some_and(|(b, rest)| b.is_ascii_alphanumeric() && rest.iter().all(tail))
}
pub(crate) fn item_id(s: &str) -> bool {
    slug(s, 128)
}
pub(crate) fn row_id(s: &str) -> bool {
    slug(s, 64)
}
pub(crate) fn variable(s: &str) -> bool {
    s.len() <= 64
        && s.as_bytes().split_first().is_some_and(|(&b, rest)| {
            word(b) && !b.is_ascii_digit() && rest.iter().all(|&b| word(b))
        })
}
pub(crate) fn rule_id(s: &str) -> bool {
    let part = |s: &str, dash: bool| {
        s.as_bytes().split_first().is_some_and(|(b, rest)| {
            let tail = |&b: &u8| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || dash && b == b'-'
            };
            b.is_ascii_lowercase() && rest.iter().all(tail)
        })
    };
    s.split_once('.')
        .is_some_and(|(head, tail)| part(head, false) && tail.split('.').all(|s| part(s, true)))
}
pub(crate) fn semver(s: &str) -> bool {
    let (core, suffix) = match s.find(['+', '-']) {
        Some(at) => (&s[..at], Some(&s[at + 1..])),
        None => (s, None),
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = core.split('.');
    let three = parts.by_ref().take(3).filter(|s| number(s)).count() == 3;
    let tail = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    three && parts.next().is_none() && suffix.is_none_or(|s| !s.is_empty() && s.bytes().all(tail))
}
/// Nonblank text without ASCII control characters.
pub(crate) fn single_line(s: &str) -> bool {
    !s.bytes().any(|b| b < 0x20 || b == 0x7f) && s.chars().any(|c| !c.is_whitespace())
}
/// Text of the contract graph, which also excludes the Unicode line controls.
pub(crate) fn line(s: &str) -> bool {
    let control = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    single_line(s) && !s.contains(control)
}
/// A fixed prefix and 1 to 60 more identifier characters.
pub(crate) fn prefixed(s: &str, prefix: &str) -> bool {
    let tail = |b: u8| word(b) || matches!(b, b'.' | b':' | b'/' | b'-');
    s.strip_prefix(prefix)
        .is_some_and(|rest| (1..=60).contains(&rest.len()) && rest.bytes().all(tail))
}
pub(crate) fn certificate_id(s: &str) -> bool {
    s.strip_prefix("cert_").is_some_and(|hex| {
        (16..=32).contains(&hex.len())
            && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(crate) fn require(ok: bool) -> R<()> {
    if ok { Ok(()) } else { Err(Error::Syntax) }
}

/// Days from 0001-01-01, which is day 1.
pub(crate) fn day(s: &str) -> R<i128> {
    let digits = |range: core::ops::Range<usize>| {
        s.as_bytes().get(range).and_then(|part| {
            part.iter().try_fold(0i128, |n, b| {
                b.is_ascii_digit().then(|| n * 10 + i128::from(b - b'0'))
            })
        })
    };
    let dash = |at: usize| s.as_bytes().get(at) == Some(&b'-');
    let (Some(y), Some(m), Some(d), 10, true, true) = (
        digits(0..4),
        digits(5..7),
        digits(8..10),
        s.len(),
        dash(4),
        dash(7),
    ) else {
        return Err(Error::Syntax);
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i128::from(leap),
        _ => return Err(Error::Range),
    };
    if y == 0 || d == 0 || d > days {
        return Err(Error::Range);
    }
    // Count from March so that the leap day is the last day of the year.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    Ok(365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 306)
}

/// Write a day number as `YYYY-MM-DD`. The day comes from [`day`].
pub(crate) fn date(day: i128) -> [u8; 10] {
    // Count from 0000-03-01 in cycles of 400 years.
    let (cycle, rest) = ((day + 305) / 146_097, (day + 305) % 146_097);
    let year = (rest - rest / 1460 + rest / 36_524 - rest / 146_096) / 365;
    let rest = rest - (365 * year + year / 4 - year / 100);
    let month = (5 * rest + 2) / 153;
    let d = rest - (153 * month + 2) / 5 + 1;
    let y = year + 400 * cycle + i128::from(month > 9);
    let m = if month > 9 { month - 9 } else { month + 3 };
    let digit = |n: i128| b'0' + (n % 10) as u8;
    [
        digit(y / 1000),
        digit(y / 100),
        digit(y / 10),
        digit(y),
        b'-',
        digit(m / 10),
        digit(m),
        b'-',
        digit(d / 10),
        digit(d),
    ]
}

/// The halvings of a sorted list with this many elements.
pub(crate) fn rounds(len: usize) -> usize {
    len.checked_ilog2().unwrap_or(0) as usize + 1
}

/// Charge `a * b + 1` steps. No budget covers a product that overflows.
pub(crate) fn charge(a: usize, b: usize, f: &mut Fuel) -> R<()> {
    let steps = a.checked_mul(b).and_then(|n| n.checked_add(1));
    Ok(f.step(steps.ok_or(BudgetError::StepsExhausted)?)?)
}

/// Reject a repeated value.
pub(crate) fn unique<T: Ord>(all: impl Iterator<Item = T>, f: &mut Fuel) -> R<V<T>> {
    let mut sorted = V::new();
    for x in all {
        sorted.push(x, f)?;
    }
    charge(sorted.len(), rounds(sorted.len()), f)?;
    sorted.sort_unstable();
    require(sorted.windows(2).all(|pair| pair[0] != pair[1]))?;
    Ok(sorted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_product_that_overflows_exceeds_each_budget() {
        let mut f = Fuel::new(0, usize::MAX, 0);
        assert_eq!(charge(0, usize::MAX, &mut f), Ok(()));
        assert_eq!(charge(3, 5, &mut f), Ok(()));
        assert_eq!(usize::MAX - f.steps_left(), 17);
        let half = usize::MAX / 2 + 1;
        for (a, b) in [(half, 2), (usize::MAX, 1), (usize::MAX, usize::MAX)] {
            let stopped = Err(Error::Budget(BudgetError::StepsExhausted));
            assert_eq!(charge(a, b, &mut Fuel::new(0, usize::MAX, 0)), stopped);
        }
        assert_eq!([0, 1, 2, 3, 4, 1 << 20].map(rounds), [1, 1, 2, 2, 3, 21]);
    }

    #[test]
    fn each_day_has_one_date() {
        assert_eq!(day("0001-01-01"), Ok(1));
        assert_eq!(day("1970-01-01"), Ok(719_163));
        assert_eq!(day("9999-12-31"), Ok(3_652_059));
        // The calendar repeats after 146,097 days.
        for range in [1..=292_194, 3_505_963..=3_652_059] {
            let mut last = [0; 10];
            for n in range {
                let text = date(n);
                assert!(last < text);
                assert_eq!(day(core::str::from_utf8(&text).unwrap()), Ok(n));
                last = text;
            }
        }
    }

    #[test]
    fn a_day_outside_the_calendar_is_refused() {
        for s in [
            "2025-02-29",
            "1900-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "0000-01-01",
        ] {
            assert_eq!(day(s), Err(Error::Range), "{s}");
        }
        for s in [
            "2026-1-01",
            "2026-01-01\n",
            "+026-01-01",
            "20260101",
            "2026-01-0\u{661}",
        ] {
            assert_eq!(day(s), Err(Error::Syntax), "{s}");
        }
    }
}
