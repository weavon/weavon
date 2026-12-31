use crate::value::ExcelError;
use crate::workbook::DateSystem;

/// The serial number of 31 December 9999 in the 1900 system.
const LAST_DAY: i64 = 2_958_465;
/// The days between day 0 of the 1900 system and day 0 of the 1904 system.
const OFFSET_1904: i64 = 1_462;
/// 29 February 1900, which exists only in the 1900 system.
const LEAP_BUG: i64 = 60;

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// A calendar date. Day 0 of January 1900 is a valid date in Excel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Date {
    pub(crate) year: i64,
    pub(crate) month: i64,
    pub(crate) day: i64,
}

pub(crate) fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub(crate) fn month_length(year: i64, month: i64) -> i64 {
    match month {
        2 => 28 + i64::from(year == 1900 || is_leap(year)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The days from 1 January 1970, in the proleptic Gregorian calendar.
fn civil_to_days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days_to_civil(days: i64) -> Date {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    Date {
        year: year_of_era + era * 400 + i64::from(month <= 2),
        month,
        day: day_of_year - (153 * shifted + 2) / 5 + 1,
    }
}

impl DateSystem {
    fn offset(self) -> i64 {
        match self {
            Self::Excel1900 => 0,
            Self::Excel1904 => OFFSET_1904,
        }
    }

    /// Returns the day of a serial number in the 1900 system.
    pub(crate) fn day(self, serial: f64) -> Result<i64, ExcelError> {
        let day = serial.floor();
        let last = LAST_DAY - self.offset();
        if day >= 0.0 && day <= last as f64 {
            Ok(day as i64 + self.offset())
        } else {
            Err(ExcelError::Num)
        }
    }

    /// Returns the serial number of a day of the 1900 system.
    pub(crate) fn serial(self, day: i64) -> Result<f64, ExcelError> {
        if (self.offset()..=LAST_DAY).contains(&day) {
            Ok((day - self.offset()) as f64)
        } else {
            Err(ExcelError::Num)
        }
    }
}

pub(crate) fn day_to_date(day: i64) -> Date {
    match day {
        0 => Date {
            year: 1900,
            month: 1,
            day: 0,
        },
        LEAP_BUG => Date {
            year: 1900,
            month: 2,
            day: 29,
        },
        _ => days_to_civil(day - 25_569 + i64::from(day < LEAP_BUG)),
    }
}

/// Returns the day in the 1900 system. A month outside 1 to 12 moves the year,
/// and a day outside the month moves the month.
pub(crate) fn date_to_day(year: i64, month: i64, day: i64) -> i64 {
    let months = year * 12 + month - 1;
    let first = civil_to_days(months.div_euclid(12), months.rem_euclid(12) + 1, 1) + 25_569;
    first - i64::from(first <= LEAP_BUG) + day - 1
}

/// The hour, the minute and the second of a serial number, to the nearest second.
pub(crate) fn time_of(serial: f64) -> (i64, i64, i64) {
    let seconds = ((serial - serial.floor()) * 86_400.0).round() as i64 % 86_400;
    (seconds / 3_600, seconds / 60 % 60, seconds % 60)
}

/// 1 for Sunday to 7 for Saturday.
pub(crate) fn weekday(day: i64) -> i64 {
    (day - 1).rem_euclid(7) + 1
}

pub(crate) fn month_name(month: i64) -> &'static str {
    MONTHS.get(month as usize - 1).copied().unwrap_or("")
}

fn find_month(word: &str) -> Option<i64> {
    let word = word.trim_end_matches('.').to_ascii_lowercase();
    let known = |name: &&str| **name == word || (word.len() == 3 && name.starts_with(&word));
    Some(MONTHS.iter().position(known)? as i64 + 1)
}

fn whole(text: &str) -> Option<i64> {
    let digits = !text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// Two digits stand for 1930 to 2029.
fn full_year(text: &str) -> Option<i64> {
    let year = whole(text)?;
    match (text.len(), year) {
        (1 | 2, 0..=29) => Some(year + 2000),
        (1 | 2, _) => Some(year + 1900),
        (4, 1900..) => Some(year),
        _ => None,
    }
}

/// Reads a time such as `9:30`, `21:30:15.5` or `9 PM`.
fn parse_time(text: &str) -> Option<f64> {
    let upper = text.trim().to_ascii_uppercase();
    let halves = [("AM", 0.0), ("PM", 12.0)];
    let half = halves
        .iter()
        .find_map(|(mark, hours)| Some((upper.strip_suffix(mark)?.trim_end(), *hours)));
    let (clock, noon) = half.map_or((upper.as_str(), None), |(rest, hours)| (rest, Some(hours)));
    let mut parts = clock.split(':');
    let mut hours = whole(parts.next()?)? as f64;
    let minutes = parts.next();
    if minutes.is_none() && noon.is_none() {
        return None;
    }
    let minutes = minutes.map_or(Some(0), whole)? as f64;
    let seconds = parts.next().unwrap_or("0");
    let plain = seconds.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let seconds = seconds.parse::<f64>().ok().filter(|_| plain)?;
    if parts.next().is_some() || minutes >= 60.0 || seconds >= 60.0 {
        return None;
    }
    if let Some(noon) = noon {
        if !(1.0..=12.0).contains(&hours) {
            return None;
        }
        hours = hours % 12.0 + noon;
    }
    Some((hours * 3_600.0 + minutes * 60.0 + seconds) / 86_400.0)
}

/// Reads a date with the order of the US English locale.
fn parse_day(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text
        .split(['/', '-', ' ', ','])
        .filter(|part| !part.is_empty())
        .collect();
    let month_at = parts.iter().position(|part| find_month(part).is_some());
    let named = |at: usize| parts.get(at).and_then(|part| find_month(part));
    let (year, month, day) = match (parts.as_slice(), month_at) {
        ([year, month, day], None) if year.len() == 4 => {
            (full_year(year)?, whole(month)?, whole(day)?)
        }
        ([month, day, year], None) => (full_year(year)?, whole(month)?, whole(day)?),
        ([day, _, year], Some(1)) => (full_year(year)?, named(1)?, whole(day)?),
        ([_, day, year], Some(0)) => (full_year(year)?, named(0)?, whole(day)?),
        ([_, year], Some(0)) => (full_year(year).filter(|_| year.len() == 4)?, named(0)?, 1),
        _ => return None,
    };
    let valid = (1..=12).contains(&month) && (1..=month_length(year, month)).contains(&day);
    valid.then(|| date_to_day(year, month, day))
}

/// Reads a date, a time, or a date and a time as a serial number.
pub(crate) fn parse_date_time(text: &str, dates: DateSystem) -> Option<f64> {
    let text = text.trim();
    if text.len() > 64 {
        return None;
    }
    if let Some(time) = parse_time(text) {
        return Some(time);
    }
    if let Some(day) = parse_day(text) {
        return dates.serial(day).ok();
    }
    let split = text.find(':').and_then(|colon| {
        let head = text.get(..colon)?;
        head.rfind([' ', 'T'])
    })?;
    let day = parse_day(text.get(..split)?)?;
    Some(dates.serial(day).ok()? + parse_time(text.get(split + 1..)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lotus_leap_day_exists() {
        let date = |day| {
            let date = day_to_date(day);
            (date.year, date.month, date.day)
        };
        assert_eq!(date(1), (1900, 1, 1));
        assert_eq!(date(59), (1900, 2, 28));
        assert_eq!(date(60), (1900, 2, 29));
        assert_eq!(date(61), (1900, 3, 1));
        assert_eq!(date(45_658), (2025, 1, 1));
        assert_eq!(date(LAST_DAY), (9999, 12, 31));
    }

    #[test]
    fn each_day_converts_back() {
        for day in 1..=LAST_DAY {
            let date = day_to_date(day);
            assert_eq!(date_to_day(date.year, date.month, date.day), day);
        }
    }
}
