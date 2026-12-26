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

use super::pii::{SOFT_HYPHEN, percent_decoded, plain};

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

/// The start and the end of the part of a text that one byte of a reading stands for.
pub(super) type Span = (usize, usize);

/// Calls `visit` with each text that `text` also stands for. These are the text
/// in plain characters, the text with each divided word as one word, and the
/// percent-decoded text, so `alice%40example.com` in a URL is found.
pub(super) fn each_reading(text: &str, visit: &mut dyn FnMut(&str, &[Span])) {
    let mut decoded = (
        text.to_owned(),
        (0..text.len()).map(|at| (at, at + 1)).collect::<Vec<_>>(),
    );
    let mut rounds = 0;
    loop {
        for divided in [Divided::Apart, Divided::Joined, Divided::Whole] {
            if let Some((reading, mut spans)) = read(&decoded.0, divided) {
                rebase(&mut spans, &decoded.1);
                visit(&reading, &spans);
            }
        }
        // Two rounds also decode a double-encoded value such as `%2540`.
        rounds += 1;
        let Some((next, mut spans)) = percent_decoded(&decoded.0).filter(|_| rounds < 3) else {
            return;
        };
        rebase(&mut spans, &decoded.1);
        visit(&next, &spans);
        decoded = (next, spans);
    }
}

fn rebase(spans: &mut [Span], source: &[Span]) {
    for span in spans {
        *span = source_of(source, *span);
    }
}

/// Returns the part of the source for a part of the reading with `spans`.
pub(super) fn source_of(spans: &[Span], (start, end): Span) -> Span {
    let part = spans.get(start..end).unwrap_or_default();
    (
        part.first().map_or(0, |span| span.0),
        part.last().map_or(0, |span| span.1),
    )
}

/// Returns one reading of `text` with its spans, or `None` when a reading
/// before it in [`Divided`], or `text` itself, already gives the same.
fn read(text: &str, divided: Divided) -> Option<(String, Vec<Span>)> {
    if text.is_ascii() && (divided == Divided::Apart || !text.contains('-')) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::with_capacity(text.len());
    let mut is_new = false;
    let mut word = 0;
    let mut start = 0;
    while let Some(ch) = str_from(text, start).chars().next() {
        let rest = str_from(text, start);
        let next = rest.trim_start();
        let end = text.len() - next.len();
        let space = str_to(rest, end - start);
        if space.is_empty() {
            let plain = plain(ch);
            is_new |= divided == Divided::Apart && plain != Some(ch);
            let end = start + ch.len_utf8();
            if let Some(plain) = plain {
                out.push(plain);
                spans.resize(out.len(), (start, end));
            }
            start = end;
            continue;
        }
        if divided != Divided::Apart && is_divided(&out, str_to(text, start), next) {
            let drops_hyphen = divided == Divided::Whole
                && str_from(&out, word)
                    .strip_suffix('-')
                    .is_some_and(|stem| should_dehyphenate_line_break(stem, next));
            if drops_hyphen {
                out.pop();
                spans.pop();
            }
            is_new |= drops_hyphen || divided == Divided::Joined;
        } else if space.is_ascii() {
            out.push_str(space);
            spans.extend((start..end).map(|at| (at, at + 1)));
        } else {
            // A no-break space next to a space is one space on the page.
            is_new |= divided == Divided::Apart;
            out.push(' ');
            spans.push((start, end));
        }
        word = out.len();
        start = end;
    }
    is_new.then_some((out, spans))
}

/// Returns `true` if a hyphen at the end of `source`, which gave `reading`,
/// divides a word that goes on with `next`.
fn is_divided(reading: &str, source: &str, next: &str) -> bool {
    let stem = reading.strip_suffix('-');
    (stem.is_some() || source.ends_with(SOFT_HYPHEN))
        && stem.unwrap_or(reading).ends_with(char::is_alphanumeric)
        && next.starts_with(char::is_alphanumeric)
}

/// Returns a term or a token in the characters of a reading.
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
