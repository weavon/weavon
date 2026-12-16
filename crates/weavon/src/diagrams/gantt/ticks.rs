//! The axis ticks of a Gantt chart: the `tickInterval` and `weekday`
//! settings, and the days that get a tick.

use super::{EPOCH_WEEKDAY, MAX_CIVIL_DAYS, civil_from_days, days_from_civil};

const MAX_TICKS: usize = 32;

/// The longest `tickInterval` in months. It is 10,000 years, the span of
/// `MAX_CIVIL_DAYS`.
const MAX_TICK_MONTHS: u32 = 120_000;

/// The step between axis ticks, from `tickInterval`. Each count is at
/// least 1 and at most 10,000 years.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TickInterval {
    Days(u32),
    Weeks(u32),
    Months(u32),
}

/// Reads a `tickInterval` value: a count and `day`, `week` or `month`, with
/// an optional plural `s`. A sub-day interval is not supported, because a
/// tick has no time of day.
pub(super) fn parse_tick_interval(text: &str) -> crate::StrResult<TickInterval> {
    let unsupported = || {
        format!("the tickInterval '{text}' is not N day, N week or N month of up to 10,000 years")
            .into()
    };
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(unsupported)?;
    let (count, unit) = text.split_at(split);
    let unit = unit.trim().to_ascii_lowercase();
    let (interval, max): (fn(u32) -> TickInterval, u32) =
        match unit.strip_suffix('s').unwrap_or(&unit) {
            "day" => (TickInterval::Days, MAX_CIVIL_DAYS as u32),
            "week" => (TickInterval::Weeks, MAX_CIVIL_DAYS as u32 / 7),
            "month" => (TickInterval::Months, MAX_TICK_MONTHS),
            _ => return Err(unsupported()),
        };
    match count.parse() {
        Ok(count) if (1..=max).contains(&count) => Ok(interval(count)),
        _ => Err(unsupported()),
    }
}

/// The number of a weekday name, 0 for Sunday.
pub(super) fn weekday_number(name: &str) -> Option<usize> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "sunday" => 0,
        "monday" => 1,
        "tuesday" => 2,
        "wednesday" => 3,
        "thursday" => 4,
        "friday" => 5,
        "saturday" => 6,
        _ => return None,
    })
}

/// The days of the axis ticks, from the interval or the span. An interval
/// tick is at midnight, on or after the first day of the timeline.
pub(super) fn tick_days(
    min_day: f64,
    max_day: f64,
    span: f64,
    interval: Option<TickInterval>,
    week_start: usize,
) -> Vec<f64> {
    let Some(interval) = interval else {
        let step = pick_tick_step(span);
        let mut ticks = Vec::new();
        let mut tick = (min_day / step).ceil() * step;
        while tick <= max_day + 1e-6 && ticks.len() < MAX_TICKS {
            ticks.push(tick);
            tick += step;
        }
        return ticks;
    };
    let first = min_day.ceil() as i64;
    let last = (max_day + 1e-6).floor() as i64;
    let days = |start: i64, step: u32| -> Vec<f64> {
        (start..=last)
            .step_by(step as usize)
            .take(MAX_TICKS)
            .map(|day| day as f64)
            .collect()
    };
    match interval {
        TickInterval::Days(count) => days(first, count),
        TickInterval::Weeks(count) => {
            let offset = (week_start as i64 - (first + EPOCH_WEEKDAY).rem_euclid(7)).rem_euclid(7);
            days(first + offset, 7 * count)
        }
        TickInterval::Months(count) => {
            let (year, month, day) = civil_from_days(first);
            let (last_year, last_month, _) = civil_from_days(last);
            let months = year * 12 + i64::from(month) - 1 + i64::from(day > 1)
                ..=last_year * 12 + i64::from(last_month) - 1;
            months
                .step_by(count as usize)
                .take(MAX_TICKS)
                .map(|index| {
                    days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1)
                        as f64
                })
                .collect()
        }
    }
}

fn pick_tick_step(span: f64) -> f64 {
    const STEPS: &[f64] = &[
        1.0, 2.0, 3.0, 5.0, 7.0, 14.0, 30.0, 60.0, 90.0, 180.0, 365.0,
    ];
    if !span.is_finite() || span <= 0.0 {
        return 1.0;
    }
    let target = (span / 6.0).max(1.0);
    for &s in STEPS {
        if s >= target {
            return s;
        }
    }
    ((target / 365.0).ceil() * 365.0).max(365.0)
}
