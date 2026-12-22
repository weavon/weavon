use std::num::NonZeroU32;

use super::super::svg::{Anchor, FONT_SIZE, Svg, text_width};
use super::{
    AXIS_FONT, Axis, HEADER_H, MAX_CIVIL_DAYS, Timeline, civil_from_days, days_from_civil,
    format_tick_day, weekday_of,
};

const MAX_TICKS: usize = 32;

const MAX_TICK_MONTHS: u32 = 12 * 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TickInterval {
    Days(NonZeroU32),
    Weeks(NonZeroU32),
    Months(NonZeroU32),
}

pub(super) fn parse_tick_interval(text: &str) -> crate::StrResult<TickInterval> {
    let unsupported = || {
        weavon_ast::join_text!(
            "the tickInterval '",
            text,
            "' is not N day, N week or N month of up to 10,000 years"
        )
        .into()
    };
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(unsupported)?;
    let (count, unit) = text.split_at(split);
    let unit = unit.trim().to_ascii_lowercase();
    let (interval, max): (fn(NonZeroU32) -> TickInterval, u32) = weavon_ast::match_name! { unit.strip_suffix('s').unwrap_or(&unit),
        "day" => (TickInterval::Days, MAX_CIVIL_DAYS as u32),
        "week" => (TickInterval::Weeks, MAX_CIVIL_DAYS as u32 / 7),
        "month" => (TickInterval::Months, MAX_TICK_MONTHS),
        _ => return Err(unsupported()),
    };
    match count.parse::<NonZeroU32>() {
        Ok(count) if count.get() <= max => Ok(interval(count)),
        _ => Err(unsupported()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefaultInterval {
    Days(i64),
    Weeks,
    Months(i64),
    Years(i64),
}

/// Chooses the default tick interval the way Mermaid 12.4.1 does through d3
/// scale time ticks with a count of ten.
fn pick_default_interval(span: f64) -> DefaultInterval {
    const DURATIONS: [f64; 6] = [1.0, 2.0, 7.0, 30.0, 90.0, 365.0];
    let target = (span / 10.0).max(f64::MIN_POSITIVE);
    for index in 0..DURATIONS.len() - 1 {
        let boundary = (DURATIONS[index] * DURATIONS[index + 1]).sqrt();
        if target <= boundary {
            return match index {
                0 => DefaultInterval::Days(1),
                1 => DefaultInterval::Days(2),
                2 => DefaultInterval::Weeks,
                3 => DefaultInterval::Months(1),
                _ => DefaultInterval::Months(3),
            };
        }
    }
    let years = (target / 365.0).max(1.0);
    let exponent = years.log10().floor();
    let base = 10f64.powf(exponent);
    let fraction = years / base;
    let multiplier = if fraction <= (1.0_f64 * 2.0).sqrt() {
        1.0
    } else if fraction <= (2.0_f64 * 5.0).sqrt() {
        2.0
    } else if fraction <= (5.0_f64 * 10.0).sqrt() {
        5.0
    } else {
        10.0
    };
    DefaultInterval::Years((multiplier * base).round().max(1.0) as i64)
}

pub(super) fn tick_days(
    min_day: f64,
    max_day: f64,
    span: f64,
    interval: Option<TickInterval>,
    week_start: usize,
    is_calendar: bool,
) -> Vec<i64> {
    let first = min_day.ceil() as i64;
    let last = (max_day + 1e-6).floor() as i64;
    let days = |start: i64, step: u32| -> Vec<i64> {
        (start..=last)
            .step_by(step as usize)
            .take(MAX_TICKS)
            .collect()
    };
    match interval {
        None if is_calendar => default_calendar_ticks(min_day, max_day),
        None => {
            let step = pick_tick_step(span);
            days(((min_day / step).ceil() * step) as i64, step as u32)
        }
        Some(TickInterval::Days(count)) => days(first, count.get()),
        Some(TickInterval::Weeks(count)) => {
            let offset = (week_start as i64 - weekday_of(first) as i64).rem_euclid(7);
            days(first + offset, 7 * count.get())
        }
        Some(TickInterval::Months(count)) => {
            let (year, month, day) = civil_from_days(first);
            let (last_year, last_month, _) = civil_from_days(last);
            let months = year * 12 + i64::from(month) - 1 + i64::from(day > 1)
                ..=last_year * 12 + i64::from(last_month) - 1;
            months
                .step_by(count.get() as usize)
                .take(MAX_TICKS)
                .map(|index| {
                    days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1)
                })
                .collect()
        }
    }
}

pub(super) fn draw_ticks(svg: &mut Svg, timeline: &Timeline, is_calendar: bool, axis: Axis<'_>) {
    let theme = svg.theme();
    let &Timeline {
        min_day,
        max_day,
        raw_max_day,
        span,
        label_col_w,
        total_w,
        top_y,
        grid_top,
        grid_bottom,
        ..
    } = timeline;
    let tick_max = if axis.interval.is_none() {
        raw_max_day
    } else {
        max_day
    };
    let ticks = tick_days(
        min_day,
        tick_max,
        span,
        axis.interval,
        axis.week_start,
        is_calendar,
    );
    let mut label_end = f64::NEG_INFINITY;
    for day in ticks {
        let tick = day as f64;
        let x = timeline.day_to_x(tick);
        svg.line_styled((x, grid_top), (x, grid_bottom), theme.grid, false);
        let text = format_tick_day(tick, is_calendar, axis.format);
        let label_w = text_width(&text) * (AXIS_FONT / FONT_SIZE);
        let (label_x, anchor) = if x - label_w / 2.0 < label_col_w + 4.0 {
            (label_col_w + 4.0, Anchor::Start)
        } else if x + label_w / 2.0 > total_w - 4.0 {
            (total_w - 4.0, Anchor::End)
        } else {
            (x, Anchor::Middle)
        };
        let left = match anchor {
            Anchor::Start => label_x,
            Anchor::Middle => label_x - label_w / 2.0,
            Anchor::End => label_x - label_w,
        };
        // A label that has no room is left out, but its grid line stays.
        if left < label_end + 6.0 {
            continue;
        }
        label_end = left + label_w;
        svg.text_styled(
            label_x,
            top_y + HEADER_H / 2.0,
            &text,
            anchor,
            AXIS_FONT,
            theme.muted,
            false,
            false,
        );
    }
}

fn default_calendar_ticks(min_day: f64, max_day: f64) -> Vec<i64> {
    let first = min_day.ceil() as i64;
    let last = (max_day + 1e-6).floor() as i64;
    if first > last {
        return Vec::new();
    }
    let span = (max_day - min_day).max(0.0);
    let mut ticks = Vec::new();
    match pick_default_interval(span) {
        DefaultInterval::Days(step) => {
            let mut day = first;
            while day <= last && ticks.len() < MAX_TICKS {
                let (_, _, date) = civil_from_days(day);
                if (i64::from(date) - 1).rem_euclid(step) == 0 {
                    ticks.push(day);
                }
                day += 1;
            }
        }
        DefaultInterval::Weeks => {
            let offset = (0i64 - weekday_of(first) as i64).rem_euclid(7);
            let mut day = first + offset;
            while day <= last && ticks.len() < MAX_TICKS {
                ticks.push(day);
                day += 7;
            }
        }
        DefaultInterval::Months(step) => {
            let (year, month, _) = civil_from_days(first);
            let mut index = year * 12 + i64::from(month) - 1;
            let mut day =
                days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1);
            if day < first {
                index += 1;
                day = days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1);
            }
            while index.rem_euclid(12).rem_euclid(step) != 0 {
                index += 1;
                day = days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1);
            }
            while day <= last && ticks.len() < MAX_TICKS {
                ticks.push(day);
                index += step;
                day = days_from_civil(index.div_euclid(12), (index.rem_euclid(12) + 1) as u32, 1);
            }
        }
        DefaultInterval::Years(step) => {
            let (year, _, _) = civil_from_days(first);
            let mut year = year;
            let mut day = days_from_civil(year, 1, 1);
            if day < first {
                year += 1;
                day = days_from_civil(year, 1, 1);
            }
            let remainder = year.rem_euclid(step);
            if remainder != 0 {
                year += step - remainder;
                day = days_from_civil(year, 1, 1);
            }
            while day <= last && ticks.len() < MAX_TICKS {
                ticks.push(day);
                year += step;
                day = days_from_civil(year, 1, 1);
            }
        }
    }
    ticks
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
