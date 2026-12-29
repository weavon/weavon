use crate::{Error, Result};
use core::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimestampSource {
    InternalModified,
    InternalCreated,
    CallerFallback,
    Absent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExternalTimestamp(pub Utc);

/// Calendar instant in UTC. A zone-free input retains its uncertainty in the metadata.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Utc {
    year: i32,
    month: i32,
    day: i32,
    seconds: i32,
    nanos: u32,
}

impl fmt::Display for Utc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.seconds;
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year,
            self.month,
            self.day,
            s / 3600,
            s / 60 % 60,
            s % 60
        )?;
        if self.nanos != 0 {
            let (mut n, mut width) = (self.nanos, 9);
            while n % 10 == 0 {
                n /= 10;
                width -= 1;
            }
            write!(f, ".{n:0width$}")?;
        }
        f.write_str("Z")
    }
}

fn digits(s: &mut &str, n: usize) -> Option<i32> {
    let (head, tail) = s.split_at_checked(n)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    *s = tail;
    head.parse().ok()
}

fn days(y: i32, m: i32) -> i32 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Utc {
    /// Parse a UTC or offset timestamp. Bare calendar dates use midnight UTC.
    pub fn parse(s: &str) -> Result<Self> {
        parse(s).map(|v| v.0).ok_or(Error::InvalidTimestamp)
    }
}

fn zone(mut s: &str, pdf: bool) -> Option<i32> {
    if matches!(s, "" | "Z" | "z") || pdf && s == "Z'" {
        return Some(0);
    }
    let sign = match s.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        b'Z' if pdf => 0,
        _ => return None,
    };
    s = &s[1..];
    let width = if !pdf && (s.len() == 1 || s.as_bytes().get(1) == Some(&b':')) {
        1
    } else {
        2
    };
    let hours = digits(&mut s, width)?;
    let minutes = if s.is_empty() || pdf && s == "'" {
        0
    } else {
        if s.starts_with(':') || pdf && s.starts_with('\'') {
            s = &s[1..];
        }
        let value = digits(&mut s, 2)?;
        if !(s.is_empty() || pdf && s == "'") {
            return None;
        }
        value
    };
    if hours > 23 || minutes > 59 || sign == 0 && (hours != 0 || minutes != 0) {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60))
}

pub(crate) fn parse(raw: &str) -> Option<(Utc, bool)> {
    let mut s = raw.trim();
    if s.len() > 48 || !s.is_ascii() {
        return None;
    }
    let pdf = s.starts_with("D:");
    if pdf {
        s = &s[2..];
    }
    let mut y = digits(&mut s, 4)?;
    let (mut m, mut d, mut hour, mut min, mut sec, mut nanos) = (1, 1, 0, 0, 0, 0);
    let mut coarse = false;
    if pdf {
        for field in [&mut m, &mut d, &mut hour, &mut min, &mut sec] {
            if !s.starts_with(|c: char| c.is_ascii_digit()) {
                coarse = true;
                break;
            }
            *field = digits(&mut s, 2)?;
        }
    } else {
        s = s.strip_prefix('-')?;
        m = digits(&mut s, 2)?;
        s = s.strip_prefix('-')?;
        d = digits(&mut s, 2)?;
        if !s.is_empty() {
            s = s.strip_prefix(['T', 't', ' '])?;
            hour = digits(&mut s, 2)?;
            s = s.strip_prefix(':')?;
            min = digits(&mut s, 2)?;
            if let Some(tail) = s.strip_prefix(':') {
                s = tail;
                sec = digits(&mut s, 2)?;
                if let Some(tail) = s.strip_prefix('.') {
                    s = tail;
                    let n = s.bytes().take_while(u8::is_ascii_digit).count();
                    if !(1..=9).contains(&n) {
                        return None;
                    }
                    nanos = digits(&mut s, n)? as u32 * 10_u32.pow(9 - n as u32);
                }
            }
        }
    }
    if y == 0
        || !(1..=12).contains(&m)
        || !(1..=days(y, m)).contains(&d)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    if !pdf {
        s = s.trim_start();
    }
    let uncertain = coarse || s.is_empty() || s == "-00:00";
    let offset = zone(s, pdf)?;
    let t = hour * 3600 + min * 60 + sec - offset;
    d += t.div_euclid(86400);
    if d == 0 {
        m -= 1;
        if m == 0 {
            m = 12;
            y -= 1;
        }
        d = days(y, m);
    } else if d > days(y, m) {
        d = 1;
        m += 1;
        if m == 13 {
            m = 1;
            y += 1;
        }
    }
    (1..=9999).contains(&y).then_some((
        Utc {
            year: y,
            month: m,
            day: d,
            seconds: t.rem_euclid(86400),
            nanos,
        },
        uncertain,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn rollover() -> Result<()> {
        for (raw, want) in [
            (
                "2024-03-01T01:00:00.00100+02:30",
                "2024-02-29T22:30:00.001Z",
            ),
            ("D:20231231233000-01'30'", "2024-01-01T01:00:00Z"),
            ("D:2020", "2020-01-01T00:00:00Z"),
            ("2000-01-01T00:00:00+0030", "1999-12-31T23:30:00Z"),
        ] {
            assert_eq!(Utc::parse(raw)?.to_string(), want);
        }
        Ok(())
    }

    #[test]
    fn invalid_dates() {
        for raw in [
            "1900-02-29",
            "2024-05-00",
            "D:202313",
            "2025-02-29",
            "9999-12-31T23:59:59-02:00",
            "0001-01-01T00:00:00+01:00",
            "2020-01-01T00:00:00+24:00",
            "D:20241231235960Z",
            "2021-01-01x",
            "2021-01-01T12:00:00.1234567890Z",
        ] {
            assert_eq!(Utc::parse(raw), Err(Error::InvalidTimestamp));
        }
    }
}
