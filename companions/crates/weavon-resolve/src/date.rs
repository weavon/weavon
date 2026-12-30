use std::fmt;
use std::str::FromStr;

use crate::names::InvalidText;

/// A day of the Gregorian calendar from year 1 to year 9999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    year: u16,
    month: u8,
    day: u8,
}

impl CivilDate {
    /// Returns the day, or `None` when the calendar does not have it.
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let last = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return None,
        };
        let valid = (1..=9999).contains(&year) && (1..=last).contains(&day);
        valid.then_some(CivilDate { year, month, day })
    }

    /// Returns the year.
    pub const fn year(self) -> u16 {
        self.year
    }

    pub(crate) fn month_window(year: u16, month: u8) -> Option<(Self, Self)> {
        let last = (28..=31)
            .rev()
            .find_map(|day| Self::new(year, month, day))?;
        Some((Self::new(year, month, 1)?, last))
    }

    pub(crate) fn year_window(first: u16, last: u16) -> Option<(Self, Self)> {
        Some((Self::new(first, 1, 1)?, Self::new(last, 12, 31)?))
    }
}

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for CivilDate {
    type Err = InvalidText;

    /// Reads `YYYY-MM-DD`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let read = || {
            let digits = |range: std::ops::Range<usize>| {
                let part = text.get(range)?;
                part.bytes().all(|b| b.is_ascii_digit()).then_some(part)
            };
            let marks = text.len() == 10 && text.get(4..5)? == "-" && text.get(7..8)? == "-";
            let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
            if !marks {
                return None;
            }
            Self::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
        };
        read().ok_or(InvalidText::expected("a date `YYYY-MM-DD`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_days_of_the_calendar_are_dates() {
        for good in ["2024-02-29", "2000-02-29", "2026-12-31", "0001-01-01"] {
            assert_eq!(
                good.parse::<CivilDate>()
                    .map(|day| day.to_string())
                    .as_deref(),
                Ok(good)
            );
        }
        for bad in [
            "2023-02-29",
            "1900-02-29",
            "2024-13-01",
            "2024-04-31",
            "2024-4-1",
            "2024/04/01",
            "+024-04-01",
            "2024-04-01\n",
            "0000-01-01",
            "é024-04-0",
        ] {
            assert!(bad.parse::<CivilDate>().is_err(), "{bad}");
        }
    }
}
