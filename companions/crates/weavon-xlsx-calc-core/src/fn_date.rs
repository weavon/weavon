use std::collections::HashSet;

use crate::dates::{
    Date, date_to_day, day_to_date, is_leap, month_length, parse_date_time, time_of, weekday,
};
use crate::eval::{Eval, Stop, number};
use crate::operand::{Args, Operand};
use crate::value::{ExcelError, Value};

fn fails<T>(error: ExcelError) -> Eval<T> {
    Err(Stop::Error(error))
}

fn day_at(args: &Args<'_, '_>, index: usize) -> Eval<i64> {
    Ok(args.env.dates().day(args.num(index)?)?)
}

fn date_at(args: &Args<'_, '_>, index: usize) -> Eval<Date> {
    day_at(args, index).map(day_to_date)
}

fn day_result(args: &Args<'_, '_>, day: i64) -> Eval<Operand> {
    number(args.env.dates().serial(day)?)
}

/// Reads a count of days or months. A count that leaves the calendar is an error.
fn small(args: &Args<'_, '_>, index: usize) -> Eval<i64> {
    const LIMIT: i64 = 10_000_000;
    let count = args.int(index)?;
    if (-LIMIT..=LIMIT).contains(&count) {
        Ok(count)
    } else {
        fails(ExcelError::Num)
    }
}

pub(crate) fn date(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut year = small(args, 0)?;
    if (0..1900).contains(&year) {
        year += 1900;
    }
    if !(1900..10_000).contains(&year) {
        return fails(ExcelError::Num);
    }
    day_result(args, date_to_day(year, small(args, 1)?, small(args, 2)?))
}

pub(crate) fn date_value(args: &Args<'_, '_>) -> Eval<Operand> {
    match parse_date_time(&args.text(0)?, args.env.dates()) {
        Some(serial) => number(serial.floor()),
        None => fails(ExcelError::Value),
    }
}

pub(crate) fn time_value(args: &Args<'_, '_>) -> Eval<Operand> {
    match parse_date_time(&args.text(0)?, args.env.dates()) {
        Some(serial) => number(serial.fract()),
        None => fails(ExcelError::Value),
    }
}

pub(crate) fn time(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut seconds = 0;
    for (index, size) in [3_600, 60, 1].into_iter().enumerate() {
        let count = args.int(index)?;
        if !(-32_767..=32_767).contains(&count) {
            return fails(ExcelError::Num);
        }
        seconds += count * size;
    }
    if seconds < 0 {
        return fails(ExcelError::Num);
    }
    number((seconds % 86_400) as f64 / 86_400.0)
}

pub(crate) fn year(args: &Args<'_, '_>) -> Eval<Operand> {
    number(date_at(args, 0)?.year as f64)
}

pub(crate) fn month(args: &Args<'_, '_>) -> Eval<Operand> {
    number(date_at(args, 0)?.month as f64)
}

pub(crate) fn day(args: &Args<'_, '_>) -> Eval<Operand> {
    number(date_at(args, 0)?.day as f64)
}

fn clock(args: &Args<'_, '_>) -> Eval<(i64, i64, i64)> {
    day_at(args, 0)?;
    Ok(time_of(args.num(0)?))
}

pub(crate) fn hour(args: &Args<'_, '_>) -> Eval<Operand> {
    number(clock(args)?.0 as f64)
}

pub(crate) fn minute(args: &Args<'_, '_>) -> Eval<Operand> {
    number(clock(args)?.1 as f64)
}

pub(crate) fn second(args: &Args<'_, '_>) -> Eval<Operand> {
    number(clock(args)?.2 as f64)
}

pub(crate) fn add_months(args: &Args<'_, '_>) -> Eval<Operand> {
    let date = date_at(args, 0)?;
    let first = date_to_day(date.year, date.month + small(args, 1)?, 1);
    let target = day_to_date(first.max(0));
    let last = month_length(target.year, target.month);
    day_result(args, first + date.day.min(last) - 1)
}

pub(crate) fn end_of_month(args: &Args<'_, '_>) -> Eval<Operand> {
    let date = date_at(args, 0)?;
    day_result(
        args,
        date_to_day(date.year, date.month + small(args, 1)? + 1, 1) - 1,
    )
}

pub(crate) fn date_difference(args: &Args<'_, '_>) -> Eval<Operand> {
    let (first_day, last_day) = (day_at(args, 0)?, day_at(args, 1)?);
    if first_day > last_day {
        return fails(ExcelError::Num);
    }
    let (first, last) = (day_to_date(first_day), day_to_date(last_day));
    let months =
        (last.year - first.year) * 12 + last.month - first.month - i64::from(last.day < first.day);
    let result = match args.text(2)?.to_ascii_uppercase().as_str() {
        "Y" => months / 12,
        "M" => months,
        "D" => last_day - first_day,
        "YM" => months % 12,
        "MD" if last.day >= first.day => last.day - first.day,
        "MD" => last_day - date_to_day(last.year, last.month - 1, first.day),
        "YD" => {
            let later = (last.month, last.day) >= (first.month, first.day);
            let year = first.year + i64::from(!later);
            date_to_day(year, last.month, last.day) - first_day
        }
        _ => return fails(ExcelError::Num),
    };
    number(result as f64)
}

pub(crate) fn days(args: &Args<'_, '_>) -> Eval<Operand> {
    number((day_at(args, 0)? - day_at(args, 1)?) as f64)
}

fn is_month_end(date: &Date) -> bool {
    date.day == month_length(date.year, date.month)
}

fn thirty_days(first: &Date, last: &Date, first_day: i64, last_day: i64) -> i64 {
    (last.year - first.year) * 360 + (last.month - first.month) * 30 + last_day - first_day
}

pub(crate) fn year_fraction(args: &Args<'_, '_>) -> Eval<Operand> {
    let (a, b) = (day_at(args, 0)?, day_at(args, 1)?);
    let (first_day, last_day) = (a.min(b), a.max(b));
    let (first, last) = (day_to_date(first_day), day_to_date(last_day));
    let days = (last_day - first_day) as f64;
    number(match args.int_or(2, 0)? {
        0 => {
            let february = |date: &Date| date.month == 2 && is_month_end(date);
            let (mut from, mut until) = (first.day, last.day);
            if february(&first) && february(&last) {
                until = 30;
            }
            if february(&first) {
                from = 30;
            }
            if until == 31 && from >= 30 {
                until = 30;
            }
            thirty_days(&first, &last, from.min(30), until) as f64 / 360.0
        }
        1 => days / mean_year(&first, &last),
        2 => days / 360.0,
        3 => days / 365.0,
        4 => thirty_days(&first, &last, first.day.min(30), last.day.min(30)) as f64 / 360.0,
        _ => return fails(ExcelError::Num),
    })
}

/// The length of a year between two dates, for the actual/actual basis.
fn mean_year(first: &Date, last: &Date) -> f64 {
    let anniversary = (last.month, last.day) <= (first.month, first.day);
    if first.year == last.year || (last.year == first.year + 1 && anniversary) {
        let leap_day = |year: i64| {
            let day = (year, 2, 29);
            is_leap(year)
                && (first.year, first.month, first.day) <= day
                && day <= (last.year, last.month, last.day)
        };
        let whole_leap_year = first.year == last.year && is_leap(first.year);
        let leap = whole_leap_year || leap_day(first.year) || leap_day(last.year);
        return 365.0 + f64::from(u8::from(leap));
    }
    let years = last.year - first.year + 1;
    let days = date_to_day(last.year + 1, 1, 1) - date_to_day(first.year, 1, 1);
    days as f64 / years as f64
}

pub(crate) fn day_of_week(args: &Args<'_, '_>) -> Eval<Operand> {
    let sunday = weekday(day_at(args, 0)?);
    number(match args.int_or(1, 1)? {
        1 => sunday,
        2 => (sunday + 5) % 7 + 1,
        3 => (sunday + 5) % 7,
        kind @ 11..=17 => (sunday + 16 - kind).rem_euclid(7) + 1,
        _ => return fails(ExcelError::Num),
    } as f64)
}

fn iso_week(day: i64) -> i64 {
    let thursday = day - (weekday(day) + 5) % 7 + 3;
    (thursday - date_to_day(day_to_date(thursday).year, 1, 1)) / 7 + 1
}

pub(crate) fn iso_week_number(args: &Args<'_, '_>) -> Eval<Operand> {
    number(iso_week(day_at(args, 0)?) as f64)
}

pub(crate) fn week_number(args: &Args<'_, '_>) -> Eval<Operand> {
    let day = day_at(args, 0)?;
    // The first day of the week, where Sunday is 1.
    let start = match args.int_or(1, 1)? {
        1 | 17 => 1,
        2 => 2,
        kind @ 11..=16 => kind - 9,
        21 => return number(iso_week(day) as f64),
        _ => return fails(ExcelError::Num),
    };
    let new_year = date_to_day(day_to_date(day).year, 1, 1);
    let offset = (weekday(new_year) - start).rem_euclid(7);
    number(((day - new_year + offset) / 7 + 1) as f64)
}

/// The days that `NETWORKDAYS` and `WORKDAY` do not count.
struct DaysOff {
    /// Monday to Sunday.
    weekend: [bool; 7],
    holidays: HashSet<i64>,
}

impl DaysOff {
    /// Reads the weekend from the argument `weekend`, when the function has one,
    /// and the holidays from the argument `holidays`.
    fn new(args: &Args<'_, '_>, weekend: Option<usize>, holidays: usize) -> Eval<Self> {
        let weekend = match weekend.filter(|index| args.given(*index)) {
            Some(index) => read_weekend(args, index)?,
            None => [false, false, false, false, false, true, true],
        };
        let mut days = HashSet::new();
        if args.given(holidays) {
            args.numbers(args.operand(holidays), &mut |serial, _| {
                days.insert(args.env.dates().day(serial)?);
                Ok(())
            })?;
        }
        Ok(Self {
            weekend,
            holidays: days,
        })
    }

    fn is_weekend(&self, day: i64) -> bool {
        self.weekend[((weekday(day) + 5) % 7) as usize]
    }

    fn works(&self, day: i64) -> bool {
        !self.is_weekend(day) && !self.holidays.contains(&day)
    }
}

fn read_weekend(args: &Args<'_, '_>, index: usize) -> Eval<[bool; 7]> {
    if let Value::Text(mask) = args.value(index) {
        let mut weekend = [false; 7];
        if mask.len() != 7 {
            return fails(ExcelError::Value);
        }
        for (day, symbol) in weekend.iter_mut().zip(mask.bytes()) {
            *day = match symbol {
                b'0' => false,
                b'1' => true,
                _ => return fails(ExcelError::Value),
            };
        }
        return Ok(weekend);
    }
    let kind = args.int(index)?;
    let (first, length) = match kind {
        1..=7 => (kind + 4, 2),
        11..=17 => (kind - 5, 1),
        _ => return fails(ExcelError::Num),
    };
    let mut weekend = [false; 7];
    for day in first..first + length {
        weekend[(day % 7) as usize] = true;
    }
    Ok(weekend)
}

fn count_workdays(args: &Args<'_, '_>, weekend: Option<usize>, holidays: usize) -> Eval<Operand> {
    let (a, b) = (day_at(args, 0)?, day_at(args, 1)?);
    let (first, last) = (a.min(b), a.max(b));
    let off = DaysOff::new(args, weekend, holidays)?;
    let weeks = (last - first + 1) / 7;
    let work_in_week = off.weekend.iter().filter(|day| !**day).count() as i64;
    let rest = (first + weeks * 7..=last)
        .filter(|day| !off.is_weekend(*day))
        .count() as i64;
    let holidays = off.holidays.iter();
    let lost = holidays.filter(|day| (first..=last).contains(*day) && !off.is_weekend(**day));
    let count = weeks * work_in_week + rest - lost.count() as i64;
    number(if a <= b { count } else { -count } as f64)
}

pub(crate) fn network_days(args: &Args<'_, '_>) -> Eval<Operand> {
    count_workdays(args, None, 2)
}

pub(crate) fn network_days_intl(args: &Args<'_, '_>) -> Eval<Operand> {
    count_workdays(args, Some(2), 3)
}

fn add_workdays(args: &Args<'_, '_>, weekend: Option<usize>, holidays: usize) -> Eval<Operand> {
    let mut day = day_at(args, 0)?;
    let mut left = small(args, 1)?;
    let off = DaysOff::new(args, weekend, holidays)?;
    if off.weekend == [true; 7] {
        return fails(ExcelError::Value);
    }
    let step = left.signum();
    while left != 0 {
        args.env.spend(1)?;
        day += step;
        if off.works(day) {
            left -= step;
        }
        args.env.dates().serial(day)?;
    }
    day_result(args, day)
}

pub(crate) fn workday(args: &Args<'_, '_>) -> Eval<Operand> {
    add_workdays(args, None, 2)
}

pub(crate) fn workday_intl(args: &Args<'_, '_>) -> Eval<Operand> {
    add_workdays(args, Some(2), 3)
}
