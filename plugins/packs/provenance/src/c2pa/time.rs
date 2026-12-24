use std::fmt;

const MAX_FRACTION: usize = 9;

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn days(year: u32, month: u32) -> u32 {
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}

/// A time that exists, with the text `2026-12-22 08:30:00 UTC`.
#[derive(Clone, Copy)]
pub(super) struct Time {
    year: u32,
    /// The month, the day, the hour, the minute, and the second.
    parts: [u32; 5],
}

impl Time {
    /// Reads digits such as `20261222083000`.
    pub(super) fn parse(digits: &[u8]) -> Option<Time> {
        Self::parse_with_offset(digits, 0)
    }

    fn parse_with_offset(digits: &[u8], offset: i64) -> Option<Time> {
        let (year, parts) = digits.split_first_chunk::<4>()?;
        let year = number(year)?;
        Self::with_year(year, parts, offset)
    }

    /// Reads digits such as `261222083000`. The year is in 1950 to 2049 (RFC 5280,
    /// section 4.1.2.5.1).
    pub(super) fn parse_short(digits: &[u8]) -> Option<Time> {
        let (year, parts) = digits.split_first_chunk::<2>()?;
        let year = number(year)?;
        let century = if year < 50 { 2000 } else { 1900 };
        Self::with_year(century + year, parts, 0)
    }

    /// `offset` is the number of minutes from UTC to the time. Only the last minute
    /// of a month in UTC can have a leap second (RFC 3339, section 5.7).
    fn with_year(year: u32, digits: &[u8], offset: i64) -> Option<Time> {
        const LAST_MINUTE: i64 = 24 * 60 - 1;
        const LAST_MINUTE_OF_NEXT_DAY: i64 = LAST_MINUTE + 24 * 60;
        let digits: &[u8; 10] = digits.try_into().ok()?;
        let mut parts = [0; 5];
        for (part, pair) in parts.iter_mut().zip(digits.as_chunks::<2>().0) {
            *part = number(pair)?;
        }
        let [month, day, hour, minute, second] = parts;
        let last_day = days(year, month);
        let has_leap_second = match i64::from(hour * 60 + minute) - offset {
            -1 => day == 1,
            LAST_MINUTE => day == last_day,
            LAST_MINUTE_OF_NEXT_DAY => day + 1 == last_day,
            _ => false,
        };
        let is_valid = (1..=last_day).contains(&day)
            && hour < 24
            && minute < 60
            && (second < 60 || (second == 60 && has_leap_second));
        is_valid.then_some(Time { year, parts })
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Time {
            year,
            parts: [month, day, hour, minute, second],
        } = self;
        write!(
            f,
            "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC"
        )
    }
}

fn number(digits: &[u8]) -> Option<u32> {
    digits.iter().try_fold(0, |number, digit| {
        let digit = digit.is_ascii_digit().then(|| u32::from(digit - b'0'))?;
        Some(number * 10 + digit)
    })
}

pub(super) fn without_fraction(text: &str) -> Option<&str> {
    let Some((whole, fraction)) = text.split_once('.') else {
        return Some(text);
    };
    (is_digits(fraction) && fraction.len() <= MAX_FRACTION).then_some(whole)
}

/// Tells whether `text` is a time of RFC 3339, section 5.6, such as
/// `2026-12-22T08:30:00.25+01:00`.
pub(super) fn is_rfc_3339(text: &str) -> bool {
    const LEN: usize = "2026-12-22T08:30:00".len();
    const OFFSET_LEN: usize = "+01:00".len();
    let minutes = |text: &str| {
        let (sign, text) = match text.strip_prefix('-') {
            Some(text) => (-1, text),
            None => (1, text.strip_prefix('+')?),
        };
        let (hour, minute) = text.split_once(':')?;
        let below = |text: &str, end| {
            let number = (text.len() == 2).then(|| number(text.as_bytes()))?;
            number.filter(|number| *number < end).map(i64::from)
        };
        Some(sign * (below(hour, 24)? * 60 + below(minute, 60)?))
    };
    let offset_at = text.len().saturating_sub(OFFSET_LEN);
    let parts = match text.strip_suffix('Z') {
        Some(time) => Some((time, 0)),
        None => text
            .split_at_checked(offset_at)
            .and_then(|(time, offset)| Some((time, minutes(offset)?))),
    };
    let time = parts.and_then(|(time, offset)| Some((without_fraction(time)?, offset)));
    let Some((time, offset)) = time else {
        return false;
    };
    let has_marks = time.len() == LEN
        && [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')]
            .iter()
            .all(|(at, mark)| time.as_bytes().get(*at) == Some(mark));
    let digits: String = time.split(['-', 'T', ':']).collect();
    has_marks && Time::parse_with_offset(digits.as_bytes(), offset).is_some()
}
