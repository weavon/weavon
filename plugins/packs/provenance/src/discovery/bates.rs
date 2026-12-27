//! Bates numbers, the page identifiers of a production.

use std::fmt;

use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::work::{add, sort_by_name_and};

use crate::names::can_compare;

/// A Bates number, such as `ABC-000123`. It has a prefix and a decimal
/// number at its end.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Bates {
    prefix: String,
    number: u64,
    width: usize,
}

const MAX_DIGITS: usize = 18;

impl Bates {
    /// Makes a Bates number that has at least `width` digits. It gives `None`
    /// when `width` is more than 18, when `number` has more than 18 digits, or
    /// when `prefix` ends with a digit.
    pub fn new(prefix: impl Into<String>, number: u64, width: usize) -> Option<Bates> {
        let prefix = prefix.into();
        let is_valid = width <= MAX_DIGITS
            && number < 10u64.pow(MAX_DIGITS as u32)
            && !prefix.ends_with(|c: char| c.is_ascii_digit());
        is_valid.then_some(Bates {
            prefix,
            number,
            width,
        })
    }

    /// Reads a Bates number. It gives `None` for a text that does not end with
    /// 1 to 18 digits.
    pub fn parse(text: &str) -> Option<Bates> {
        let text = text.trim();
        let prefix = text.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = text.get(prefix.len()..)?;
        if digits.is_empty() || digits.len() > MAX_DIGITS {
            return None;
        }
        Bates::new(copy(prefix), digits.parse().ok()?, digits.len())
    }

    /// The text before the number.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The decimal number at the end.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// The Bates number `pages` pages after this one, or `None` when it needs
    /// more than 18 digits.
    pub fn after(&self, pages: u64) -> Option<Bates> {
        let number = self.number.checked_add(pages)?;
        Bates::new(copy(&self.prefix), number, self.width)
    }

    /// The text of the number, as [`concat()`] makes it. The prefix can be long.
    pub(super) fn text(&self) -> String {
        let number = format!("{:0width$}", self.number, width = self.width);
        concat(&[&self.prefix, &number])
    }
}

impl fmt::Display for Bates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{:0width$}",
            self.prefix,
            self.number,
            width = self.width
        )
    }
}

/// The Bates numbers of the pages of one document or family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    first: Bates,
    last: u64,
}

impl Range {
    /// The range from `first` to `last`. It gives `None` when the prefixes are
    /// different or `last` is before `first`.
    pub fn new(first: Bates, last: &Bates) -> Option<Range> {
        let is_valid = first.prefix == last.prefix && first.number <= last.number;
        is_valid.then_some(Range {
            first,
            last: last.number,
        })
    }

    /// The first Bates number.
    pub fn first(&self) -> &Bates {
        &self.first
    }

    /// The last Bates number.
    pub fn last(&self) -> Bates {
        Bates {
            prefix: copy(&self.first.prefix),
            number: self.last,
            width: self.first.width,
        }
    }

    /// The number of pages.
    pub fn pages(&self) -> u64 {
        self.last - self.first.number + 1
    }

    /// Tells whether each page of `other` is in this range.
    pub fn contains(&self, other: &Range) -> bool {
        self.first.prefix == other.first.prefix
            && self.first.number <= other.first.number
            && other.last <= self.last
    }
}

/// A place where two ranges do not follow each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Break {
    /// The second range has a page of the first range.
    Overlap(Range, Range),
    /// No range has the numbers between the two ranges.
    Gap(Range, Range),
}

/// Compares each range with the range before it that ends last, and gives the
/// overlaps and the gaps. Ranges with different prefixes do not have a relation
/// to each other.
pub fn breaks(ranges: impl IntoIterator<Item = Range>) -> Vec<Break> {
    let mut ranges: Vec<Range> = ranges.into_iter().collect();
    let key = |range: &Range| (range.first.number, range.last);
    sort_by_name_and(&mut ranges, |range| &range.first.prefix, key);
    let mut breaks = Vec::new();
    let mut ranges = ranges.into_iter();
    let Some(mut widest) = ranges.next() else {
        return breaks;
    };
    for range in ranges {
        if !can_compare(&[&range.first.prefix]) {
            break;
        }
        if range.first.prefix == widest.first.prefix {
            if range.first.number <= widest.last {
                add(&mut breaks, Break::Overlap(widest.clone(), range.clone()));
            } else if range.first.number - widest.last > 1 {
                add(&mut breaks, Break::Gap(widest.clone(), range.clone()));
            }
            if range.last <= widest.last {
                continue;
            }
        }
        widest = range;
    }
    breaks
}
