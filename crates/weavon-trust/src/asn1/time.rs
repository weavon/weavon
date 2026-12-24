use super::{DerError, GENERALIZED_TIME, Result, Tlv, UTC_TIME};

const DAY: i64 = 86_400;
const WHOLE_SECONDS: usize = b"YYYYMMDDHHMMSS".len();

const INVALID: DerError =
    DerError(&"a time does not have the form YYMMDDHHMMSSZ or YYYYMMDDHHMMSSZ");

/// Reads a UTCTime or a GeneralizedTime in the form of RFC 5280 (4.1.2.5), as
/// seconds after 1970-01-01T00:00:00Z.
pub(crate) fn read_time(value: Tlv<'_>) -> Result<i64> {
    seconds(value.tag, value.value.strip_suffix(b"Z").ok_or(INVALID)?)
}

/// Reads a GeneralizedTime with the fraction of a second that RFC 3161
/// (2.4.2) permits, and leaves the fraction out.
pub(crate) fn read_stamp_time(value: &[u8]) -> Result<i64> {
    let text = value.strip_suffix(b"Z").ok_or(INVALID)?;
    let whole = match text.split_at_checked(WHOLE_SECONDS) {
        Some((whole, [b'.', fraction @ ..]))
            if !fraction.is_empty() && fraction.iter().all(u8::is_ascii_digit) =>
        {
            whole
        }
        _ => text,
    };
    seconds(GENERALIZED_TIME, whole)
}

fn seconds(tag: u8, digits: &[u8]) -> Result<i64> {
    if !digits.iter().all(u8::is_ascii_digit) {
        return Err(INVALID);
    }
    let pair = |at: usize| i64::from(digits[at] - b'0') * 10 + i64::from(digits[at + 1] - b'0');
    let (year, at) = match (tag, digits.len()) {
        (UTC_TIME, 12) => (pair(0) + if pair(0) < 50 { 2000 } else { 1900 }, 2),
        (GENERALIZED_TIME, WHOLE_SECONDS) => (pair(0) * 100 + pair(2), 4),
        _ => return Err(INVALID),
    };
    let [month, day, hour, minute, second] = [0, 2, 4, 6, 8].map(|step| pair(at + step));
    let in_range = (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    if !in_range {
        return Err(INVALID);
    }
    Ok(days_from_epoch(year, month, day) * DAY + hour * 3600 + minute * 60 + second)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days_from_epoch(next_year, next_month, 1) - days_from_epoch(year, month, 1)
}

fn days_from_epoch(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    year * 365 + leap_days + day_of_year - 719_468
}

/// Writes a time after 1970 as the date string of ISO 32000-2 (7.9.4), in
/// UTC.
pub(crate) fn write_pdf_time(time: i64) -> String {
    let (days, seconds) = (time / DAY, time % DAY);
    let mut year = 1970 + days / 366;
    while days_from_epoch(year + 1, 1, 1) <= days {
        year += 1;
    }
    let mut month = 1;
    while month < 12 && days_from_epoch(year, month + 1, 1) <= days {
        month += 1;
    }
    let day = days - days_from_epoch(year, month, 1) + 1;
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(tag: u8, text: &str) -> Option<i64> {
        let value = text.as_bytes();
        read_time(Tlv {
            tag,
            value,
            whole: value,
        })
        .ok()
    }

    #[test]
    fn a_time_is_the_seconds_after_1970() {
        assert_eq!(read(UTC_TIME, "700101000000Z"), Some(0));
        assert_eq!(read(UTC_TIME, "491231235959Z"), Some(2_524_607_999));
        assert_eq!(read(UTC_TIME, "500101000000Z"), Some(-631_152_000));
        assert_eq!(
            read(GENERALIZED_TIME, "20240229120000Z"),
            Some(1_709_208_000)
        );
        assert_eq!(read_stamp_time(b"20240229120000.5Z"), Ok(1_709_208_000));
    }

    #[test]
    fn a_written_time_reads_as_the_same_time() {
        assert_eq!(write_pdf_time(0), "D:19700101000000Z");
        assert_eq!(write_pdf_time(1_709_208_000), "D:20240229120000Z");
        for day in 0..60_000 {
            let time = day * DAY + day * 7_919 % DAY;
            let text = write_pdf_time(time);
            assert_eq!(read(GENERALIZED_TIME, &text[2..]), Some(time), "{text}");
        }
    }

    #[test]
    fn a_time_out_of_the_calendar_is_an_error() {
        for text in [
            "20230229120000Z",
            "20240230120000Z",
            "20241301000000Z",
            "20240001000000Z",
            "20240101240000Z",
            "20240101000000",
            "202401010000Z",
            "2024010100000aZ",
            "20240101000060Z",
            "20240101000000.5Z",
        ] {
            assert_eq!(read(GENERALIZED_TIME, text), None, "{text}");
        }
    }
}
