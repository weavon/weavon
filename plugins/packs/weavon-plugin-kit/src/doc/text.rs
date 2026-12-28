//! The inlines of a plain text, which the reader makes in short parts.

use weavon_ast::{Attr, Inline, MetaValue, Text};
use weavon_plugin_sdk::{Failure, fueled, has_room, proceed};

use super::PART_BYTES;
use crate::work::{abandon, can_hold, check_fuel, has_places};

pub(super) fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

/// The position of the first white space in `text`. This reads a group of bytes in one
/// step, because the check of each byte uses much more fuel.
pub(crate) fn find_space(text: &[u8]) -> Option<usize> {
    const ONES: u64 = u64::MAX / 255;
    let (words, rest) = text.as_chunks();
    for (at, word) in words.iter().enumerate() {
        let bytes = u64::from_le_bytes(*word);
        // The lowest set bit marks the first control character or space. A higher bit
        // can be wrong.
        let low = bytes.wrapping_sub(ONES * 0x21) & !bytes & (ONES * 0x80);
        let first = low.trailing_zeros() as usize / 8;
        if let Some(found) = (first..8).find(|&at| is_space_byte(word[at])) {
            return Some(at * 8 + found);
        }
    }
    let found = rest.iter().position(|&byte| is_space_byte(byte))?;
    Some(text.len() - rest.len() + found)
}

/// Appends the words of `text` to `inlines`, with one `Space` for each run
/// of white space between words. Without the fuel or the memory for a part of the text,
/// this ends the run as [`proceed`] does.
pub fn push_words(inlines: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let (part, after) = split_part(rest);
        if !proceed(0) || !has_places(inlines, part.len()) {
            return;
        }
        push_part(inlines, part);
        rest = after;
    }
}

fn push_part(inlines: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let word_end = find_space(rest.as_bytes()).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(word_end);
        if !word.is_empty() {
            match inlines.last_mut() {
                Some(Inline::Str(last)) => push_word(last, word),
                _ => inlines.push(Inline::Str(word.into())),
            }
        }
        let space_end = tail
            .bytes()
            .position(|byte| !is_space_byte(byte))
            .unwrap_or(tail.len());
        if space_end > 0 && !matches!(inlines.last(), None | Some(Inline::Space)) {
            inlines.push(Inline::Space);
        }
        rest = tail.get(space_end..).unwrap_or_default();
    }
}

/// Adds `more` to `word` when the run has the memory for it. A long text can have only one
/// word.
pub fn push_word(word: &mut Text, more: &str) {
    const LONG_BYTES: usize = 64 << 10;
    let len = word.len() + more.len();
    let is_large = len > LONG_BYTES && len > word.capacity();
    if !is_large || can_hold(len * 2) {
        word.push_str(more);
    }
}

/// Appends the words of a text of any length, as [`push_words`] does. After a failure the
/// run ends, so this uses no fuel to release the inlines.
///
/// # Errors
///
/// [`Failure::Limit`] when the host does not have the fuel or the memory for the text.
pub fn push_long_text(inlines: &mut Vec<Inline>, text: &str) -> Result<(), Failure> {
    push_words(inlines, text);
    check_fuel(0).inspect_err(|_| abandon(std::mem::take(inlines)))
}

/// Gives `text` in short parts while the run has the fuel for a part. A reader of each
/// character of a long text uses this. A caller that reads many short texts asks the host
/// for its own fuel.
pub fn parts(text: &str) -> impl Iterator<Item = &str> {
    const SHORT_BYTES: usize = 64;
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() || (rest.len() > SHORT_BYTES && !proceed(0)) {
            return None;
        }
        let (part, after) = split_part(rest);
        rest = after;
        Some(part)
    })
}

/// The texts of `parts` as one text. Without the memory for it, this gives an empty text
/// and ends the run as [`proceed`] does.
pub fn concat(parts: &[&str]) -> String {
    let len = parts.iter().map(|part| part.len()).sum();
    let mut text = String::new();
    if proceed(len as u64) && has_room(text.try_reserve_exact(len)) {
        text.extend(parts.iter().copied());
    }
    text
}

/// The texts of `parts` with `separator` between them. Without the fuel or the memory for
/// it, this ends the run as [`proceed`] does.
pub fn join<T: AsRef<str>>(parts: &[T], separator: &str) -> String {
    let mut text = String::new();
    for (at, part) in fueled(parts).enumerate() {
        let part = part.as_ref();
        let separator = if at > 0 { separator } else { "" };
        if !has_room(text.try_reserve(separator.len() + part.len())) {
            break;
        }
        text.push_str(separator);
        text.push_str(part);
    }
    text
}

/// A copy of `text`, as [`concat()`] makes it.
pub fn copy(text: &str) -> String {
    concat(&[text])
}

/// `text` as inline code.
pub fn code(text: &str) -> Inline {
    Inline::code(Attr::default(), copy(text).into())
}

/// Splits `text` after at most [`PART_BYTES`] bytes.
pub(super) fn split_part(text: &str) -> (&str, &str) {
    let is_end = |at: &usize| text.is_char_boundary(*at);
    let end = (0..=PART_BYTES.min(text.len())).rev().find(is_end);
    text.split_at(end.unwrap_or_default())
}

/// The words of `text`, with no space at the end.
pub fn words(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    push_words(&mut inlines, text);
    trim_end(&mut inlines);
    inlines
}

/// Removes the spaces and breaks at the end of `inlines`.
pub fn trim_end(inlines: &mut Vec<Inline>) {
    const UNITS_PER_BREAK: u64 = 30;
    let is_break = |inline: &Inline| {
        matches!(
            inline,
            Inline::Space | Inline::SoftBreak | Inline::LineBreak
        )
    };
    if inlines.last().is_some_and(is_break) && proceed(inlines.len() as u64 * UNITS_PER_BREAK) {
        while inlines.last().is_some_and(is_break) {
            inlines.pop();
        }
    }
}

/// The words of `text` as a metadata value, or `None` when `text` has no
/// word.
pub fn meta_text(text: &str) -> Option<MetaValue> {
    let inlines = words(text);
    (!inlines.is_empty()).then_some(MetaValue::MetaInlines(inlines))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_white_space_is_at_each_position_of_a_text() {
        for space in [" ", "\t", "\n", "\r", "\u{C}"] {
            for other in ["a", "é", "\0", "\u{1F}", "!", "\u{80}"] {
                for len in 0..20 {
                    let word = other.repeat(len);
                    assert_eq!(find_space(word.as_bytes()), None);
                    let text = format!("{word}{space}b c");
                    assert_eq!(find_space(text.as_bytes()), Some(word.len()));
                }
            }
        }
    }

    #[test]
    fn joined_parts_have_the_text_of_the_standard_library() {
        let parts = ["", "a", "", "\u{E9}b"];
        for count in 0..=parts.len() {
            let parts = parts.get(..count).unwrap_or_default();
            assert_eq!(join(parts, ", "), parts.join(", "));
            assert_eq!(concat(parts), parts.concat());
        }
    }

    #[test]
    fn white_space_becomes_one_space_between_words() {
        assert_eq!(
            words("  one \n\t two  "),
            [
                Inline::Str("one".into()),
                Inline::Space,
                Inline::Str("two".into())
            ]
        );
        let mut inlines = vec![Inline::Str("a".into())];
        push_words(&mut inlines, "b c");
        assert_eq!(inlines[0], Inline::Str("ab".into()));
    }
}
