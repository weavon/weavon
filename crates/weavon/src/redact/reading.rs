//! Gives a text in the characters that the detectors and the terms use.
//!
//! A document can write one value in many ways. A Markdown reader puts a
//! no-break space after `Mr.`, a Word file keeps `123-45-6789` on one line with
//! no-break hyphens, and a PDF divides a number at the end of a line. The
//! search and the check of the output read the same forms from here, so the
//! check finds a value that the search misses.

use std::borrow::Cow;

use weavon_cos::should_dehyphenate_line_break;

use crate::shared::{str_from, str_to};

use super::pii::{SOFT_HYPHEN, plain};

/// How to read a word that has a space or a line break after a hyphen, for
/// example `555- 867-5309`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Divided {
    /// As two words.
    Apart,
    /// As one word with the hyphen.
    Joined,
    /// As one word without a hyphen that only divides it.
    Whole,
}

/// A text with the source of each of its bytes.
pub(super) struct Reading {
    pub(super) text: String,
    starts: Vec<usize>,
    ends: Vec<usize>,
}

impl Reading {
    /// Returns the readings that are different from `text`.
    pub(super) fn all(text: &str) -> impl Iterator<Item = Self> {
        let mut words = text.split_whitespace();
        let mut last = words.next().unwrap_or_default();
        let divides = words.any(|word| {
            std::mem::replace(&mut last, word)
                .chars()
                .next_back()
                .is_some_and(|ch| plain(ch) == Some('-') || ch == SOFT_HYPHEN)
        });
        let divided: &[Divided] = if divides {
            &[Divided::Apart, Divided::Joined, Divided::Whole]
        } else {
            &[Divided::Apart]
        };
        divided
            .iter()
            .filter_map(|&divided| Self::new(text, divided))
    }

    /// Returns `None` when the reading gives nothing that the text or a reading
    /// before it in [`Divided`] does not give.
    fn new(text: &str, divided: Divided) -> Option<Self> {
        if divided == Divided::Apart && text.is_ascii() {
            return None;
        }
        let mut out = Self {
            text: String::with_capacity(text.len()),
            starts: Vec::with_capacity(text.len()),
            ends: Vec::with_capacity(text.len()),
        };
        let mut is_new = false;
        let mut word = 0;
        let mut start = 0;
        while let Some(ch) = str_from(text, start).chars().next() {
            let rest = str_from(text, start);
            let next = rest.trim_start();
            let end = text.len() - next.len();
            if start == end {
                let end = start + ch.len_utf8();
                let plain = plain(ch);
                is_new |= divided == Divided::Apart && plain != Some(ch);
                if let Some(plain) = plain {
                    out.push(plain, start, end);
                }
                start = end;
                continue;
            }
            let space = str_to(rest, end - start);
            if divided != Divided::Apart && out.is_divided(str_to(text, start), next) {
                is_new |= match divided {
                    Divided::Whole => out.drop_dividing_hyphen(word, next),
                    _ => true,
                };
            } else if space.is_ascii() {
                for (at, ch) in space.char_indices() {
                    out.push(ch, start + at, start + at + 1);
                }
            } else {
                // A no-break space next to a space is one space on the page.
                is_new |= divided == Divided::Apart;
                out.push(' ', start, end);
            }
            word = out.text.len();
            start = end;
        }
        is_new.then_some(out)
    }

    /// Returns `true` if a hyphen at the end of `source`, which gave this
    /// reading, divides a word that goes on with `next`.
    fn is_divided(&self, source: &str, next: &str) -> bool {
        let stem = self.text.strip_suffix('-');
        (stem.is_some() || source.ends_with(SOFT_HYPHEN))
            && stem.unwrap_or(&self.text).ends_with(char::is_alphanumeric)
            && next.starts_with(char::is_alphanumeric)
    }

    /// Drops the hyphen at the end if it only divides the word at `word`.
    fn drop_dividing_hyphen(&mut self, word: usize, next: &str) -> bool {
        let drops = str_from(&self.text, word)
            .strip_suffix('-')
            .is_some_and(|stem| should_dehyphenate_line_break(stem, next));
        if drops {
            self.text.pop();
            self.starts.pop();
            self.ends.pop();
        }
        drops
    }

    fn push(&mut self, ch: char, start: usize, end: usize) {
        self.text.push(ch);
        self.starts.resize(self.text.len(), start);
        self.ends.resize(self.text.len(), end);
    }

    /// Returns the span of the source for a span of the reading.
    pub(super) fn source(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        Some((
            *self.starts.get(start)?,
            *self.ends.get(end.checked_sub(1)?)?,
        ))
    }
}

/// Returns a term or a token in the characters of a [`Reading`].
pub(super) fn plain_text(text: &str) -> Cow<'_, str> {
    Reading::new(text, Divided::Apart)
        .map_or(Cow::Borrowed(text), |reading| Cow::Owned(reading.text))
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
