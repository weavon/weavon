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

pub(super) fn shown(digits: &str) -> Option<String> {
    if digits.len() != 14 || !is_digits(digits) {
        return None;
    }
    let part = |start: usize, end: usize| digits.get(start..end)?.parse::<u32>().ok();
    let (year, month, day) = (part(0, 4)?, part(4, 6)?, part(6, 8)?);
    let (hour, minute, second) = (part(8, 10)?, part(10, 12)?, part(12, 14)?);
    let is_valid =
        (1..=days(year, month)).contains(&day) && hour < 24 && minute < 60 && second <= 60;
    is_valid.then(|| format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC"))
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
    let is_offset = |text: &str| {
        let hours = text
            .strip_prefix(['+', '-'])
            .and_then(|text| text.split_once(':'));
        hours.is_some_and(|(hour, minute)| {
            let is_below = |text: &str, end| {
                text.len() == 2 && is_digits(text) && text.parse().is_ok_and(|n: u8| n < end)
            };
            is_below(hour, 24) && is_below(minute, 60)
        })
    };
    let offset_at = text.len().saturating_sub(OFFSET_LEN);
    let time = text.strip_suffix('Z').or_else(|| {
        let (time, offset) = text.split_at_checked(offset_at)?;
        is_offset(offset).then_some(time)
    });
    let Some(time) = time.and_then(without_fraction) else {
        return false;
    };
    let has_marks = time.len() == LEN
        && [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')]
            .iter()
            .all(|(at, mark)| time.as_bytes().get(*at) == Some(mark));
    let digits: String = time.split(['-', 'T', ':']).collect();
    has_marks && shown(&digits).is_some()
}
