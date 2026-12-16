use super::{DateOrder, parse_date, weekday_number};

/// The days that a task duration skips.
#[derive(Debug, Clone, Default)]
pub(crate) struct Excludes {
    /// The excluded weekdays, 0 for Sunday.
    weekdays: [bool; 7],
    /// The excluded calendar days.
    days: std::collections::HashSet<i64>,
}

impl Excludes {
    /// Reads one `excludes` or `weekend` list: a weekday name, `weekends`,
    /// `weekdays`, a date, or `DATE to DATE`.
    pub(crate) fn add(&mut self, text: &str, order: DateOrder) -> crate::StrResult<()> {
        for item in text.split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if let Some((start, end)) = item.split_once(" to ") {
                let (Some(start), Some(end)) = (parse_date(start, order)?, parse_date(end, order)?)
                else {
                    continue;
                };
                for day in start as i64..=end as i64 {
                    self.days.insert(day);
                }
                continue;
            }
            match item.to_ascii_lowercase().as_str() {
                "weekends" => {
                    self.weekdays[0] = true;
                    self.weekdays[6] = true;
                }
                "weekdays" => {
                    for day in 1..=5 {
                        self.weekdays[day] = true;
                    }
                }
                word => {
                    if let Some(day) = weekday_number(word) {
                        self.weekdays[day] = true;
                    } else if let Some(day) = parse_date(item, order)? {
                        self.days.insert(day as i64);
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a day is skipped.
    fn is_excluded(&self, day: i64) -> bool {
        self.days.contains(&day) || self.weekdays[(day + 4).rem_euclid(7) as usize]
    }

    /// Returns the day after `duration` working days from `start`.
    pub(crate) fn advance(&self, start: f64, duration: f64) -> f64 {
        if self.weekdays.iter().all(|&on| !on) && self.days.is_empty() {
            return start + duration;
        }
        let mut day = start;
        let mut left = duration;
        // A calendar with no working day would never end.
        for _ in 0..100_000 {
            if left <= 0.0 {
                break;
            }
            day += 1.0;
            if !self.is_excluded(day as i64) {
                left -= 1.0;
            }
        }
        day
    }
}
