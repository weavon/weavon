use std::ops::Range;

use super::vault::{Attribute, Fact};
use crate::date::CivilDate;
use crate::text::{find, has, split_words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Now,
    Before,
    Window(CivilDate, CivilDate),
    Unclear,
}

const MONTHS: [&str; 12] = [
    "jan|january",
    "feb|february",
    "mar|march",
    "apr|april",
    "may",
    "jun|june",
    "jul|july",
    "aug|august",
    "sep|sept|september",
    "oct|october",
    "nov|november",
    "dec|december",
];
const REVISION: &[&str] = &["rev|revised|revision", "edition"];
const OPEN_ENDED: &[&str] = &[
    "since",
    "until",
    "before",
    "after",
    "through",
    "prior to",
    "last|next|past|previous|prior year|month|quarter",
    "at|on the? time|date of",
    "when",
    "fy|ty #",
    "fiscal year",
];
const PRIOR: &[&str] = &["prior|previous|former", "old|last address"];
const CURRENT: &[&str] = &[
    "current|present",
    "new address",
    "today",
    "as of now",
    "permanent residence",
];
const TIME_WORDS: &[&str] = &[
    "prior|previous|former",
    "current|present",
    "during",
    "as of",
    "tax|calendar year #",
];

/// Returns the filing year in the header of a form.
///
/// Only a heading such as `Tax Year 2025` or `For the year 2025` states it. A
/// revision date such as `Rev. October 2021` does not.
///
/// ```
/// use weavon_resolve::binder::filing_year;
///
/// assert_eq!(filing_year("Form 1040. Tax Year 2025"), Some(2025));
/// assert_eq!(filing_year("Form W-8BEN (Rev. October 2021)"), None);
/// ```
pub fn filing_year(header: &str) -> Option<u16> {
    let words = without_revision(split_words(header));
    let named = find(&["tax|calendar year #"], &words).into_iter();
    let headed = find(&["for the year"], &words).into_iter();
    let named = named.filter_map(|range| year(&words[range.end - 1]));
    let headed = headed.filter_map(|range| words[range.end..].iter().take(6).find_map(|w| year(w)));
    named.chain(headed).next()
}

pub(super) fn without_revision(words: Vec<String>) -> Vec<String> {
    let mut kept = Vec::with_capacity(words.len());
    let mut index = 0;
    while index < words.len() {
        if !has(REVISION, &words[index..=index]) {
            kept.push(words[index].clone());
            index += 1;
            continue;
        }
        index += 1;
        while index < words.len() && (is_number(&words[index]) || month(&words[index]).is_some()) {
            index += 1;
        }
    }
    kept
}

pub(super) fn read(
    words: &[String],
    form_year: Option<u16>,
    today: CivilDate,
) -> (When, Vec<Range<usize>>) {
    if has(OPEN_ENDED, words) {
        return (When::Unclear, Vec::new());
    }
    let (stated, dates) = stated_window(words);
    let time_words = find(TIME_WORDS, words).into_iter().chain(dates).collect();
    let when = match (stated, has(PRIOR, words)) {
        (Stated::Window(..), true) | (Stated::Unclear, _) => When::Unclear,
        (Stated::Window(first, last), false) => When::Window(first, last),
        (Stated::Nothing, true) => When::Before,
        (Stated::Nothing, false)
            if has(CURRENT, words) && form_year.is_none_or(|year| year <= today.year()) =>
        {
            When::Now
        }
        (Stated::Nothing, false) => match form_year.filter(|year| *year != today.year()) {
            None => When::Now,
            Some(year) => CivilDate::year_window(year, year)
                .map_or(When::Unclear, |(first, last)| When::Window(first, last)),
        },
    };
    (when, time_words)
}

enum Stated {
    Nothing,
    Window(CivilDate, CivilDate),
    Unclear,
}

fn stated_window(words: &[String]) -> (Stated, Vec<Range<usize>>) {
    let mut dates = Vec::new();
    let mut window: Option<(CivilDate, CivilDate)> = None;
    let mut index = 0;
    while index < words.len() {
        if year(&words[index]).is_none() {
            index += 1;
            continue;
        }
        let Some((range, first, last)) = date_around(words, index) else {
            return (Stated::Unclear, dates);
        };
        index = range.end;
        dates.push(range);
        window = Some(match window {
            None => (first, last),
            Some((start, end)) => (start.min(first), end.max(last)),
        });
    }
    let stated = window.map_or(Stated::Nothing, |(first, last)| Stated::Window(first, last));
    (stated, dates)
}

fn date_around(words: &[String], at: usize) -> Option<(Range<usize>, CivilDate, CivilDate)> {
    let year = year(&words[at])?;
    let number = |index: Option<usize>| words.get(index?)?.parse::<u8>().ok();
    let named = |index: Option<usize>| month(words.get(index?)?);
    let day = |range, month, day| {
        let day = CivilDate::new(year, month, day)?;
        Some((range, day, day))
    };
    let (one, two) = (at.checked_sub(1), at.checked_sub(2));
    if let (Some(month), Some(date)) = (number(Some(at + 1)), number(Some(at + 2))) {
        return day(at..at + 3, month, date);
    }
    if let (Some(month), Some(date)) = (named(two), number(one)) {
        return day(at - 2..at + 1, month, date);
    }
    if let (Some(date), Some(month)) = (number(two), named(one)) {
        return day(at - 2..at + 1, month, date);
    }
    if let Some(month) = named(one) {
        let (first, last) = CivilDate::month_window(year, month)?;
        return Some((at - 1..at + 1, first, last));
    }
    let (first_day, last_day) = CivilDate::year_window(year, year)?;
    if let (Some(a), Some(b)) = (number(two), number(one)) {
        let range = at - 2..at + 1;
        let is_month_first = b > 12 || a == b;
        let is_day_first = a > 12;
        return match (is_month_first, is_day_first) {
            (true, _) => day(range, a, b),
            (_, true) => day(range, b, a),
            _ => Some((range, first_day, last_day)),
        };
    }
    Some((at..at + 1, first_day, last_day))
}

fn year(word: &str) -> Option<u16> {
    let four_digits = word.len() == 4 && is_number(word);
    let year = four_digits.then(|| word.parse().ok()).flatten()?;
    (1900..=2099).contains(&year).then_some(year)
}

fn is_number(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_digit())
}

fn month(word: &str) -> Option<u8> {
    let index = MONTHS
        .iter()
        .position(|names| names.split('|').any(|name| name == word))?;
    u8::try_from(index + 1).ok()
}

#[derive(Debug, PartialEq)]
pub(super) enum InTime<'v> {
    One(&'v Fact),
    Several(Vec<&'v Fact>),
    OutsideWindow(Vec<&'v Fact>),
    None(String),
}

pub(super) fn select<'v>(
    facts: Vec<&'v Fact>,
    attribute: Attribute,
    when: When,
    today: CivilDate,
) -> InTime<'v> {
    let noun = attribute.noun();
    if facts.is_empty() {
        return InTime::None(format!("The answer folder has no {noun}"));
    }
    let (first, last) = match when {
        When::Unclear => {
            return InTime::None(format!(
                "The label asks for the {noun} at a time that is not a date"
            ));
        }
        When::Before if !attribute.varies_with_time() => {
            return InTime::None(format!("The answer folder has no earlier {noun}"));
        }
        When::Before => {
            let expired = facts
                .into_iter()
                .filter(|fact| fact.validity.ends_before(today));
            return distinct(expired.collect(), || {
                format!("The answer folder has no {noun} that ended before {today}")
            });
        }
        When::Now => (today, today),
        When::Window(first, last) => (first, last),
    };
    if facts.iter().all(|fact| fact.validity.ends_before(first))
        || facts.iter().all(|fact| fact.validity.from() > last)
    {
        return InTime::OutsideWindow(facts);
    }
    let valid: Vec<&Fact> = facts
        .into_iter()
        .filter(|fact| fact.validity.overlaps(first, last))
        .collect();
    let days = if first == last {
        first.to_string()
    } else {
        format!("{first} to {last}")
    };
    match distinct(valid, || {
        format!("No {noun} in the answer folder is valid on {days}")
    }) {
        InTime::One(fact) if attribute.varies_with_time() && !fact.validity.covers(first, last) => {
            InTime::None(format!(
                "The {noun} in the answer folder is not valid for all of {days}"
            ))
        }
        selected => selected,
    }
}

fn distinct<'v>(facts: Vec<&'v Fact>, none: impl FnOnce() -> String) -> InTime<'v> {
    let mut values: Vec<&Fact> = Vec::new();
    for fact in facts {
        if values.iter().all(|known| known.value != fact.value) {
            values.push(fact);
        }
    }
    match values.as_slice() {
        [] => InTime::None(none()),
        [one] => InTime::One(one),
        _ => InTime::Several(values),
    }
}
