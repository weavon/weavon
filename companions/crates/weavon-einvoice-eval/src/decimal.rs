use crate::{Error, Result};
use core::cmp::Ordering;

const BAD: Error = Error::Arithmetic;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Num {
    n: i128,
    d: i128,
}
fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b)
    }
    a.abs()
}
fn mul(a: i128, b: i128) -> Result<i128> {
    a.checked_mul(b).filter(|&x| x != i128::MIN).ok_or(BAD)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Decimal<'a> {
    negative: bool,
    whole: &'a str,
    fraction: &'a str,
}
impl<'a> Decimal<'a> {
    pub fn read(s: &'a str) -> Option<Self> {
        let negative = s.starts_with('-');
        let s = s.strip_prefix(['-', '+']).unwrap_or(s);
        let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let whole = whole.trim_start_matches('0');
        let fraction = fraction.trim_end_matches('0');
        Some(Self {
            negative: negative && (!whole.is_empty() || !fraction.is_empty()),
            whole,
            fraction,
        })
    }
    pub fn digits(self) -> usize {
        if self.whole.is_empty() {
            self.fraction.trim_start_matches('0').len().max(1)
        } else {
            self.whole.len() + self.fraction.len()
        }
    }
    pub fn places(self) -> usize {
        self.fraction.len()
    }
    pub fn compare(self, rhs: Self) -> Ordering {
        if self.negative != rhs.negative {
            return rhs.negative.cmp(&self.negative);
        }
        let key = |v: Self| (v.whole.len(), v.whole, v.fraction);
        let cmp = key(self).cmp(&key(rhs));
        if self.negative { cmp.reverse() } else { cmp }
    }
}
impl Num {
    pub const ZERO: Self = Self { n: 0, d: 1 };
    pub fn int(n: usize) -> Self {
        Self { n: n as i128, d: 1 }
    }
    fn ratio(n: i128, d: i128) -> Result<Self> {
        if n == i128::MIN || d == i128::MIN || d == 0 {
            return Err(BAD);
        }
        let g = gcd(n, d) * d.signum();
        Ok(Self { n: n / g, d: d / g })
    }
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim_matches(crate::xml::space);
        let Decimal {
            negative: neg,
            whole: a,
            fraction: b,
        } = Decimal::read(s).ok_or(BAD)?;
        let mut n = 0i128;
        for x in a.bytes().chain(b.bytes()) {
            n = n
                .checked_mul(10)
                .and_then(|n| n.checked_add((x - b'0') as i128))
                .ok_or(BAD)?;
        }
        Self::ratio(
            if neg { -n } else { n },
            10i128
                .checked_pow(b.len().try_into().map_err(|_| BAD)?)
                .ok_or(BAD)?,
        )
    }
    pub fn neg(self) -> Self {
        Self { n: -self.n, ..self }
    }
    pub fn abs(self) -> Self {
        Self {
            n: self.n.abs(),
            ..self
        }
    }
    pub fn add(self, b: Self) -> Result<Self> {
        let g = gcd(self.d, b.d);
        Self::ratio(
            mul(self.n, b.d / g)?
                .checked_add(mul(b.n, self.d / g)?)
                .ok_or(BAD)?,
            mul(self.d, b.d / g)?,
        )
    }
    pub fn times(self, b: Self) -> Result<Self> {
        let g = gcd(self.n, b.d);
        let h = gcd(b.n, self.d);
        Self::ratio(mul(self.n / g, b.n / h)?, mul(self.d / h, b.d / g)?)
    }
    pub fn div(self, b: Self) -> Result<Self> {
        self.times(Self::ratio(b.d, b.n)?)
    }
    pub fn trunc(self) -> Self {
        Self {
            n: self.n / self.d,
            d: 1,
        }
    }
    pub fn floor(self) -> Self {
        Self {
            n: self.n.div_euclid(self.d),
            d: 1,
        }
    }
    pub fn integer(self) -> Result<i128> {
        if self.d == 1 { Ok(self.n) } else { Err(BAD) }
    }
    pub fn round(self, places: i128, even: bool) -> Result<Self> {
        if self.d == 1 && places >= 0 {
            return Ok(self);
        }
        if !(-38..=38).contains(&places) {
            return Err(BAD);
        }
        let scale = 10i128.pow(places.unsigned_abs() as u32);
        let k = if places >= 0 {
            Self::ratio(scale, 1)?
        } else {
            Self::ratio(1, scale)?
        };
        let x = self.times(k)?;
        let mut n = x.floor().n;
        let r = x.n.rem_euclid(x.d);
        if r > x.d - r || (r == x.d - r && (!even || n % 2 != 0)) {
            n += 1
        }
        Self { n, d: 1 }.div(k)
    }
    pub fn compare(self, b: Self) -> Ordering {
        let mut a = self;
        let mut b = b;
        let mut reverse = false;
        loop {
            let ord = a.floor().n.cmp(&b.floor().n);
            let (r, s) = (a.n.rem_euclid(a.d), b.n.rem_euclid(b.d));
            if ord != Ordering::Equal || r == 0 || s == 0 {
                let result = ord.then_with(|| r.cmp(&s));
                return if reverse { result.reverse() } else { result };
            }
            a = Self { n: a.d, d: r };
            b = Self { n: b.d, d: s };
            reverse = !reverse;
        }
    }
    pub fn render(self) -> Result<alloc::string::String> {
        let mut x = self.abs();
        let mut s = alloc::format!("{}{}", if self.n < 0 { "-" } else { "" }, x.n / x.d);
        x.n %= x.d;
        if x.n != 0 {
            s.push('.')
        }
        for _ in 0..38 {
            if x.n == 0 {
                break;
            }
            let mut rem = 0;
            let mut digit = 0;
            for _ in 0..10 {
                if rem >= x.d - x.n {
                    rem -= x.d - x.n;
                    digit += 1
                } else {
                    rem += x.n
                }
            }
            x.n = rem;
            s.push((b'0' + digit) as char);
        }
        if x.n != 0 {
            return Err(BAD);
        }
        Ok(s)
    }
}

pub fn date(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let Some((y, rest)) = s.split_once('-') else {
        return false;
    };
    if y.len() < 4
        || y.len() > 4 && y.starts_with('0')
        || !y.bytes().all(|x| x.is_ascii_digit())
        || y.bytes().all(|x| x == b'0')
    {
        return false;
    }
    let Ok(y) = y[y.len() - 4..].parse::<u32>() else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let bytes = rest.as_bytes();
    let pair = |i: usize| -> u8 {
        match (bytes.get(i), bytes.get(i + 1)) {
            (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
                (a - b'0') * 10 + (b - b'0')
            }
            _ => 255,
        }
    };
    let limit = match pair(0) {
        2 => 28 + u8::from(leap),
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    if bytes.get(2) != Some(&b'-') || !(1..=limit).contains(&pair(3)) {
        return false;
    }
    match &bytes[5..] {
        [] | [b'Z'] => true,
        [b'+' | b'-', _, _, b':', _, _] => {
            pair(9) < 60 && (pair(6) < 14 || pair(6) == 14 && pair(9) == 0)
        }
        _ => false,
    }
}

pub fn date_minutes(s: &str) -> Result<i64> {
    let s = s.trim_matches(crate::xml::space);
    if !date(s) {
        return Err(BAD);
    }
    let (year, rest) = s
        .strip_prefix('-')
        .unwrap_or(s)
        .split_once('-')
        .ok_or(BAD)?;
    let mut y = year.parse::<i32>().map_err(|_| BAD)? as i64;
    if s.starts_with('-') {
        y = 1 - y
    }
    let read = |i: usize| rest[i..i + 2].parse::<i64>().map_err(|_| BAD);
    let m = read(0)?;
    let d = read(3)?;
    let offset = if rest.len() == 11 {
        let minutes = read(6)? * 60 + read(9)?;
        if rest.as_bytes()[5] == b'-' {
            -minutes
        } else {
            minutes
        }
    } else {
        0
    };
    let march_year = if m <= 2 { y - 1 } else { y };
    let month = (m + 9) % 12;
    let days = march_year * 365 + march_year.div_euclid(4) - march_year.div_euclid(100)
        + march_year.div_euclid(400)
        + (153 * month + 2) / 5
        + d
        - 1;
    Ok(days * 1440 - offset)
}
