//! Gives a text in the characters that the detectors and the terms use.
//!
//! A document can write one value in many ways. A Markdown reader puts a
//! no-break space after `Mr.`, a Word file keeps `123-45-6789` on one line with
//! no-break hyphens, and a PDF divides a number at the end of a line. The
//! search and the check of the output both read these forms from here.

use std::borrow::Cow;

use weavon_cos::should_dehyphenate_line_break;

use crate::shared::{str_from, str_range, str_to};

use super::pii::{SOFT_HYPHEN, percent_decoded, plain};

/// How to read a word that has a space or a line break after a hyphen, for
/// example `555- 867-5309`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Divided {
    Apart,
    Joined,
    Whole,
}

#[derive(Default)]
pub(super) struct Offsets(Vec<Change>);

struct Change {
    start: usize,
    end: usize,
    skipped: usize,
}

impl Offsets {
    pub(super) fn record(&mut self, start: usize, end: usize, source_end: usize) {
        if start == end {
            while self.0.last().is_some_and(|c| c.start >= start) {
                self.0.pop();
            }
        }
        self.0.push(Change {
            start,
            end,
            skipped: source_end - end,
        });
    }

    pub(super) fn source(&self, start: usize, end: usize) -> (usize, usize) {
        let before = self.0.partition_point(|change| change.end <= start);
        let through = self.0.partition_point(|change| change.start < end);
        let shift = |count: usize| {
            self.0
                .get(..count)
                .and_then(|s| s.last())
                .map_or(0, |c| c.skipped)
        };
        (start + shift(before), end + shift(through))
    }
}

pub(super) enum Source<'a> {
    Original(usize),
    Mapped(&'a Self, Offsets),
}

impl Source<'_> {
    pub(super) fn span(&self, start: usize, end: usize) -> (usize, usize) {
        match self {
            Self::Original(at) => (at + start, at + end),
            Self::Mapped(parent, offsets) => {
                let (start, end) = offsets.source(start, end);
                parent.span(start, end)
            }
        }
    }
}

type Visit<'a> = dyn FnMut(&str, &Source) -> bool + 'a;

/// Calls `visit` with each text that a part of `text` also stands for, and with
/// the spans of that text. The detectors are slow, so they get only the lines
/// that have another reading and the line before and after them a second time.
pub(super) fn any_reading(text: &str, visit: &mut Visit<'_>) -> bool {
    let (mut part, mut start, mut reads) = (0, 0, false);
    for line in text.split_inclusive('\n').chain([""]) {
        let end = start + line.len();
        if has_reading(line) {
            reads = true;
        } else if line.is_empty() || !line.trim_ascii().is_empty() {
            // Two rounds also decode a double-encoded value such as `%2540`.
            if reads
                && read_part(
                    str_range(text, part, end),
                    &Source::Original(part),
                    2,
                    visit,
                )
            {
                return true;
            }
            (part, reads) = (start, false);
        }
        start = end;
    }
    false
}

fn has_reading(line: &str) -> bool {
    let mut last = ' ';
    line.chars().any(|ch| {
        let is_divided = ch.is_whitespace() && last == '-';
        last = ch;
        is_divided || matches!(ch, '%' | '+') || plain(ch) != Some(ch)
    })
}

/// Reads `text` in plain characters, with each divided word as one word, and
/// percent-decoded, so `alice%40example.com` in a URL is found.
fn read_part(text: &str, source: &Source<'_>, rounds: u8, visit: &mut Visit<'_>) -> bool {
    for divided in [Divided::Apart, Divided::Joined, Divided::Whole] {
        if let Some((reading, offsets)) = read(text, divided) {
            if visit(&reading, &Source::Mapped(source, offsets)) {
                return true;
            }
        } else if divided == Divided::Joined {
            break;
        }
    }
    if rounds > 0
        && let Some((decoded, offsets)) = percent_decoded(text)
    {
        let source = Source::Mapped(source, offsets);
        return visit(&decoded, &source) || read_part(&decoded, &source, rounds - 1, visit);
    }
    false
}

/// Returns one reading of `text` with its spans, or `None` when a reading
/// before it in [`Divided`], or `text` itself, already gives the same.
fn read(text: &str, divided: Divided) -> Option<(String, Offsets)> {
    if text.is_ascii() && (divided == Divided::Apart || !text.contains('-')) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut offsets = Offsets::default();
    let mut is_new = false;
    let mut soft = false;
    let mut word = 0;
    let mut start = 0;
    while let Some(ch) = str_from(text, start).chars().next() {
        let before = out.len();
        if !ch.is_whitespace() {
            start += ch.len_utf8();
            let visible = plain(ch);
            if let Some(c) = visible {
                out.push(c);
                soft = false;
            } else {
                soft |= ch == SOFT_HYPHEN;
            }
            if visible != Some(ch) {
                offsets.record(before, out.len(), start);
                is_new |= divided == Divided::Apart;
            }
            continue;
        }
        let rest = str_from(text, start);
        let next = rest.trim_start();
        let end = text.len() - next.len();
        let space = str_to(rest, end - start);
        let stem = out.strip_suffix('-');
        let continuation = || {
            let next = next.trim_start_matches(|c: char| c.is_whitespace() || plain(c).is_none());
            next.starts_with(char::is_alphanumeric).then_some(next)
        };
        if divided != Divided::Apart
            && (stem.is_some() || soft)
            && stem.unwrap_or(&out).ends_with(char::is_alphanumeric)
            && let Some(next) = continuation()
        {
            let drops_hyphen = divided == Divided::Whole
                && str_from(&out, word)
                    .strip_suffix('-')
                    .is_some_and(|stem| should_dehyphenate_line_break(stem, next));
            if drops_hyphen {
                out.pop();
            }
            is_new |= drops_hyphen || divided == Divided::Joined;
            start = text.len() - next.len();
            offsets.record(out.len(), out.len(), start);
        } else {
            if space.is_ascii() {
                out.push_str(space);
            } else {
                // A no-break space next to a space is one space on the page.
                is_new |= divided == Divided::Apart;
                out.push(' ');
                offsets.record(before, out.len(), end);
            }
            start = end;
        }
        soft = false;
        word = out.len();
    }
    is_new.then_some((out, offsets))
}

pub(super) fn plain_text(text: &str) -> Cow<'_, str> {
    read(text, Divided::Apart).map_or(Cow::Borrowed(text), |(reading, _)| Cow::Owned(reading))
}

/// Returns the ASCII quotation mark for a curly one. Only the terms and the
/// patterns use it, because a detector reads `'` as a part of an e-mail address.
pub(super) fn straight_quote(ch: char) -> char {
    match ch {
        '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{2BC}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        _ => ch,
    }
}
