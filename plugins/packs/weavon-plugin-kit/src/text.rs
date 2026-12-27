//! The text of a file, and the search in a long text.

use std::str::FromStr;

use weavon_core::DecodedText;
use weavon_plugin_sdk::{Failure, proceed};

use crate::doc::find_space;
use crate::work::{can_hold, check_fuel};

/// The number of bytes that a search reads between two questions to the host.
const PART: usize = 4 << 10;
/// The check of each character uses much more fuel, so its parts are shorter.
const CHARS_PART: usize = 1 << 10;
/// The number of bytes that a check of each character reads before its first question.
const WORD: usize = 64;

/// The first place at or after `at` where `text` has a character, or its end.
fn next_char(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

/// The place of the first byte that is one of `found`. This reads a group of bytes in one
/// step, because the check of each byte uses much more fuel.
fn find_bytes_in_part<const N: usize>(bytes: &[u8], found: [u8; N]) -> Option<usize> {
    const ONES: u64 = u64::MAX / 255;
    let first = |group: [u8; 8]| {
        let group = u64::from_le_bytes(group);
        let marks = found.map(|byte| {
            let other = group ^ (ONES * u64::from(byte));
            // The lowest set bit marks the first `byte`. A higher bit can be wrong.
            other.wrapping_sub(ONES) & !other & (ONES * 0x80)
        });
        let marks = marks.iter().fold(0, |all, marks| all | marks);
        (marks != 0).then_some(marks.trailing_zeros() as usize / 8)
    };
    let (groups, rest) = bytes.as_chunks();
    for (index, group) in groups.iter().enumerate() {
        if let Some(at) = first(*group) {
            return Some(index * 8 + at);
        }
    }
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    let at = first(last).filter(|&at| at < rest.len())?;
    Some(groups.len() * 8 + at)
}

/// The place that `find` gives in `bytes`, which it gets in short parts. This asks the host
/// before each part after the first one.
///
/// # Errors
///
/// [`Failure::Limit`] when the run has no more fuel.
fn find_in_parts(
    bytes: &[u8],
    find: impl Fn(&[u8]) -> Option<usize>,
) -> Result<Option<usize>, Failure> {
    let (mut rest, mut start) = (bytes, 0);
    loop {
        let (part, after) = rest.split_at(rest.len().min(PART));
        if let Some(at) = find(part) {
            return Ok(Some(start + at));
        }
        if after.is_empty() {
            return Ok(None);
        }
        if !proceed(0) {
            return Err(Failure::Limit);
        }
        (rest, start) = (after, start + PART);
    }
}

fn search_byte(bytes: &[u8], byte: u8) -> Result<Option<usize>, Failure> {
    find_in_parts(bytes, |part| find_bytes_in_part(part, [byte]))
}

/// The length of the text at the start of `text`, which ends before a tag or a reference.
///
/// # Errors
///
/// [`Failure::Limit`] when the run has no more fuel.
pub(crate) fn plain_len(text: &str) -> Result<usize, Failure> {
    let find_mark = |part: &[u8]| find_bytes_in_part(part, *b"<&");
    Ok(find_in_parts(text.as_bytes(), find_mark)?.unwrap_or(text.len()))
}

/// The place of the first `byte` in `bytes`, while the run has fuel. A caller that reads
/// many short texts asks the host for its own fuel.
pub fn find_byte(bytes: &[u8], byte: u8) -> Option<usize> {
    search_byte(bytes, byte).ok().flatten()
}

/// Tells whether `bytes` have `part` in them. Without the fuel for the search, this ends the
/// run as [`proceed`] does.
pub fn has_part(bytes: &[u8], part: &[u8]) -> bool {
    let first = part.first().copied().unwrap_or_default();
    let mut rest = bytes;
    while proceed(0) {
        let at = find_byte(rest, first).and_then(|at| rest.get(at..));
        let Some(found) = at else { return false };
        if found.starts_with(part) {
            return true;
        }
        rest = found.get(1..).unwrap_or_default();
    }
    false
}

/// The place of the first byte that `is_found` names, while the run has fuel. A caller that
/// reads many short texts asks the host for its own fuel.
pub fn position(bytes: &[u8], is_found: impl Fn(&u8) -> bool) -> Option<usize> {
    let place = find_in_parts(bytes, |part| part.iter().position(&is_found));
    place.ok().flatten()
}

/// The first word of `text`, and the text after it, while the run has fuel. The characters
/// of [`char::is_ascii_whitespace`] are between two words. A caller that reads many short
/// words asks the host for its own fuel.
pub fn next_word(text: &str) -> Option<(&str, &str)> {
    let is_in_word = |byte: &u8| !byte.is_ascii_whitespace();
    let start = find_in_parts(text.as_bytes(), |part| part.iter().position(is_in_word));
    let text = text.get(start.ok()??..)?;
    let end = find_in_parts(text.as_bytes(), find_space).ok()?;
    text.split_at_checked(end.unwrap_or(text.len()))
}

/// The number of base64 characters at the start of `bytes`. This reads a group of bytes in
/// one step, which uses much less fuel.
pub fn base64_chars(bytes: &[u8]) -> usize {
    const ONES: u64 = u64::MAX / 255;
    const HIGH: u64 = ONES * 0x80;
    let others = |group: &[u8; 8]| {
        let word = u64::from_le_bytes(*group);
        let low = word & !HIGH;
        let is_in = |low: u64, first: u8, last: u8| {
            (low + ONES * u64::from(0x80 - first)) & !(low + ONES * u64::from(0x7F - last))
        };
        let letters = is_in(low | (ONES * 0x20), b'a', b'z');
        let digits = is_in(low, b'/', b'9');
        let is_not_plus = (low ^ (ONES * u64::from(b'+'))) + !HIGH;
        (word | (!(letters | digits) & is_not_plus)) & HIGH
    };
    let (groups, rest) = bytes.as_chunks();
    for (index, group) in groups.iter().enumerate() {
        let others = others(group);
        if others != 0 {
            return index * 8 + others.trailing_zeros() as usize / 8;
        }
    }
    let is_other = |byte: &u8| !(byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'));
    let at = rest.iter().position(is_other).unwrap_or(rest.len());
    bytes.len() - rest.len() + at
}

/// The place of the first `pattern` in `text`. The search of the standard library first
/// examines the pattern, which uses more fuel than most texts, so this first looks at some
/// places of the first byte.
fn find_in_text(text: &str, pattern: &str) -> Option<usize> {
    const PLACES: usize = 16;
    let first = *pattern.as_bytes().first()?;
    let mut start = 0;
    for _ in 0..PLACES {
        let rest = text.as_bytes().get(start..)?;
        let at = start + find_bytes_in_part(rest, [first])?;
        if text.as_bytes().get(at..)?.starts_with(pattern.as_bytes()) {
            return Some(at);
        }
        start = at + 1;
    }
    let start = next_char(text, start);
    Some(start + text.get(start..)?.find(pattern)?)
}

/// The place of the first `pattern` in `text`.
///
/// # Errors
///
/// [`Failure::Limit`] when the run has no more fuel.
fn search(text: &str, pattern: &str) -> Result<Option<usize>, Failure> {
    const MORE_IN_CHAR: usize = 3;
    if let &[byte] = pattern.as_bytes() {
        if !proceed(0) {
            return Err(Failure::Limit);
        }
        return search_byte(text.as_bytes(), byte);
    }
    let mut start = 0;
    while proceed(0) {
        let rest = text.get(start..).unwrap_or_default();
        let end = next_char(rest, PART + MORE_IN_CHAR + pattern.len());
        let part = rest.get(..end).unwrap_or_default();
        let at = find_in_text(part, pattern);
        if at.is_some() || end == rest.len() {
            return Ok(at.map(|at| start + at));
        }
        start += next_char(rest, PART);
    }
    Err(Failure::Limit)
}

/// The place of the first `pattern` in `text`, while the run has fuel.
pub fn find(text: &str, pattern: &str) -> Option<usize> {
    search(text, pattern).ok().flatten()
}

/// The parts of `text` between the texts that are `pattern`, as [`str::split`] gives them,
/// while the run has fuel.
pub fn split<'t>(text: &'t str, pattern: &'static str) -> impl Iterator<Item = &'t str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest.take()?;
        let Some(at) = search(text, pattern).ok()? else {
            return Some(text);
        };
        rest = text.get(at + pattern.len()..);
        text.get(..at)
    })
}

/// `text` with `to` at each place of `from`, which is not shorter than `to`. Without the
/// memory for it, this gives an empty text and ends the run as [`proceed`] does.
pub fn replace(text: &str, from: &str, to: &str) -> String {
    const LONG_BYTES: usize = 64 << 10;
    // The new text can need twice its length, and its old memory at the same time.
    if text.len() > LONG_BYTES && !can_hold(text.len() * 3) {
        return String::new();
    }
    text.replace(from, to)
}

/// The lines of `text`, as [`str::lines`] gives them, while the run has fuel.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let text = std::mem::take(&mut rest);
        if text.is_empty() {
            return None;
        }
        let Some(at) = search(text, "\n").ok()? else {
            return Some(text);
        };
        rest = text.get(at + 1..).unwrap_or_default();
        let line = text.get(..at)?;
        Some(line.strip_suffix('\r').unwrap_or(line))
    })
}

/// The parts of `text` before and after the first `pattern`, while the run has fuel.
pub fn split_once<'t>(text: &'t str, pattern: &str) -> Option<(&'t str, &'t str)> {
    let at = find(text, pattern)?;
    Some((text.get(..at)?, text.get(at + pattern.len()..)?))
}

/// The number that is in `text`. It can start with many zeros. Without the fuel for a long
/// number, this ends the run as [`proceed`] does.
pub fn parse_number<T: FromStr>(text: &str) -> Option<T> {
    /// The measured fuel to read one digit.
    const UNITS_PER_DIGIT: u64 = 150;
    const LONG_BYTES: usize = 1 << 10;
    let can_read = text.len() <= LONG_BYTES || proceed(text.len() as u64 * UNITS_PER_DIGIT);
    can_read.then(|| text.parse().ok()).flatten()
}

/// The place of the first character of `text` that `is_found` names, while the run has
/// fuel.
pub fn find_char(text: &str, is_found: impl Fn(char) -> bool) -> Option<usize> {
    let mut start = 0;
    loop {
        let rest = text.get(start..)?;
        let end = next_char(rest, if start == 0 { WORD } else { CHARS_PART });
        if let Some(at) = rest.get(..end)?.find(&is_found) {
            return Some(start + at);
        }
        if end == rest.len() || !proceed(0) {
            return None;
        }
        start += end;
    }
}

/// The text after its first characters that `is_skipped` names.
pub fn skip_chars(text: &str, is_skipped: impl Fn(char) -> bool) -> &str {
    let start = find_char(text, |c| !is_skipped(c));
    start.and_then(|at| text.get(at..)).unwrap_or_default()
}

/// `text` without the characters at its two ends that `is_trimmed` names. This is empty
/// when the run has no more fuel.
pub fn trim_chars(text: &str, is_trimmed: impl Fn(char) -> bool) -> &str {
    let mut text = skip_chars(text, &is_trimmed);
    let mut len = WORD;
    loop {
        let start = next_char(text, text.len().saturating_sub(len));
        let (before, part) = text.split_at(start);
        let end = part.trim_end_matches(&is_trimmed).len();
        if end > 0 || before.is_empty() {
            return text.get(..start + end).unwrap_or_default();
        }
        if !proceed(0) {
            return "";
        }
        text = before;
        len = CHARS_PART;
    }
}

/// `text` without the white space at its two ends, as [`str::trim`] gives it. This is empty
/// when the run has no more fuel.
pub fn trim(text: &str) -> &str {
    trim_chars(text, char::is_whitespace)
}

/// The number of `bytes` that are not ASCII, and the number of groups that they make. This
/// reads a group of bytes in one step.
pub(crate) fn wide_bytes(bytes: &[u8]) -> (u64, u64) {
    const HIGH: u64 = u64::MAX / 255 * 0x80;
    let (parts, rest) = bytes.as_chunks::<8>();
    let mut last = [0; 8];
    last.iter_mut().zip(rest).for_each(|(to, byte)| *to = *byte);
    let (mut wide, mut groups, mut before) = (0, 0, 0);
    for part in parts.iter().chain([&last]) {
        let marks = u64::from_le_bytes(*part) & HIGH;
        let starts = marks & !(marks << 8 | before);
        wide += u64::from(marks.count_ones());
        groups += u64::from(starts.count_ones());
        before = marks >> 56;
    }
    (wide, groups)
}

/// Tells whether the run has the fuel to look up each character of `text` in a table of
/// Unicode, for example with [`char::is_alphanumeric`]. Without it, this ends the run as
/// [`proceed`] does.
pub fn can_look_up(text: &str) -> bool {
    const UNITS_PER_BYTE: u64 = 80;
    /// The measured fuel of the character with the longest search.
    const UNITS_PER_WIDE_BYTE: u64 = 2_600;
    can_read(text, UNITS_PER_BYTE, UNITS_PER_WIDE_BYTE)
}

/// Asks for `units` of fuel for each byte of `text`, and for `wide_units` more for each byte
/// that is not ASCII.
fn can_read(text: &str, units: u64, wide_units: u64) -> bool {
    let units = text.len() as u64 * units;
    if !proceed(units) {
        return false;
    }
    let (wide, _) = wide_bytes(text.as_bytes());
    wide == 0 || proceed(units + wide * wide_units)
}

/// `text` in lower case. This is empty when the run has no more fuel or memory.
pub fn lower_case(text: &str) -> String {
    change_case(text, str::to_lowercase)
}

/// `text` in upper case. This is empty when the run has no more fuel or memory.
pub fn upper_case(text: &str) -> String {
    change_case(text, str::to_uppercase)
}

fn change_case(text: &str, change: impl Fn(&str) -> String) -> String {
    const UNITS_PER_BYTE: u64 = 60;
    const UNITS_PER_WIDE_BYTE: u64 = 320;
    /// One letter can change to three letters.
    const MEMORY_PER_BYTE: usize = 6;
    let has_fuel = can_read(text, UNITS_PER_BYTE, UNITS_PER_WIDE_BYTE);
    if has_fuel && can_hold(text.len() * MEMORY_PER_BYTE) {
        change(text)
    } else {
        String::new()
    }
}

/// Tells whether the run has the fuel to check two times that `bytes` are a text in UTF-8.
/// Without it, this ends the run as [`proceed`] does.
pub fn can_check_utf8(bytes: &[u8]) -> bool {
    /// The measured fuel to check a byte two times.
    const UNITS_PER_BYTE: u64 = 17;
    /// The fuel to check a byte that is not ASCII, and to check each byte near a group of
    /// them, above the usual units.
    const UNITS_PER_WIDE_BYTE: u64 = 50;
    const UNITS_PER_WIDE_GROUP: u64 = 300;
    let units = (bytes.len() as u64).saturating_mul(UNITS_PER_BYTE);
    if !proceed(units) {
        return false;
    }
    let (wide, groups) = wide_bytes(bytes);
    proceed(units + wide * UNITS_PER_WIDE_BYTE + groups * UNITS_PER_WIDE_GROUP)
}

/// Tells whether two names are the same without the case of their ASCII letters, while the
/// run has fuel.
pub fn is_same_name(name: &str, other: &str) -> bool {
    const UNITS_PER_BYTE: u64 = 20;
    name.len() == other.len()
        && proceed(name.len() as u64 * UNITS_PER_BYTE)
        && name.eq_ignore_ascii_case(other)
}

/// Decodes `bytes` when the host has the fuel and the memory for the text.
///
/// # Errors
///
/// [`Failure::Limit`] without this fuel or memory, and `not_text` for bytes that are not
/// text.
pub fn decode_text(bytes: Vec<u8>, not_text: Failure) -> Result<DecodedText, Failure> {
    /// The measured fuel to decode a byte of a different text.
    const UNITS_PER_DECODED_BYTE: u64 = 110;
    /// The new text doubles its memory when it is full, and a byte can become a longer
    /// character.
    const MEMORY_PER_DECODED_BYTE: usize = 7;
    let len = bytes.len();
    if !can_check_utf8(&bytes) {
        return Err(Failure::Limit);
    }
    let is_utf8 = !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok();
    if !is_utf8 {
        check_fuel((len as u64).saturating_mul(UNITS_PER_DECODED_BYTE))?;
        if !can_hold(len.saturating_mul(MEMORY_PER_DECODED_BYTE)) {
            return Err(Failure::Limit);
        }
    }
    weavon_core::decode_text(bytes).map_err(|_| not_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_bytes_counts_the_groups_at_each_place() {
        for start in 0..18 {
            for gap in 1..18 {
                let text = format!(
                    "{}\u{20AC}{}\u{E9}\u{E9}",
                    "a".repeat(start),
                    "a".repeat(gap)
                );
                assert_eq!(wide_bytes(text.as_bytes()), (7, 2), "{start} {gap}");
            }
        }
        assert_eq!(wide_bytes(b""), (0, 0));
    }

    #[test]
    fn a_part_is_found_at_each_place() {
        for at in 0..20 {
            let bytes = [&b"<Bat".repeat(at)[..], b"<Batch>"].concat();
            assert!(has_part(&bytes, b"<Batch"), "{at}");
            assert!(!has_part(&bytes, b"<Batches"), "{at}");
        }
        assert!(!has_part(b"", b"<Batch"));
    }

    #[test]
    fn a_search_finds_a_text_at_the_end_of_a_part() {
        for len in PART - 4..PART + 8 {
            for start in ["", "a", "\u{E9}", "\u{1F600}"] {
                let text = format!("{start}{}*/ end", "\u{E9}".repeat(len / 2));
                assert_eq!(find(&text, "*/"), text.find("*/"), "{len}");
                assert_eq!(find_char(&text, |c| c == '/'), text.find('/'), "{len}");
                assert_eq!(find_byte(text.as_bytes(), b'*'), text.find('*'), "{len}");
                assert_eq!(split_once(&text, "*/"), text.split_once("*/"), "{len}");
                assert_eq!(skip_chars(&text, |c| c != ' '), " end", "{len}");
                let is_trimmed = |c| c == '\u{E9}';
                let trimmed = format!("{text}{}", "\u{E9}".repeat(len / 2));
                let expected = trimmed.trim_matches(is_trimmed);
                assert_eq!(trim_chars(&trimmed, is_trimmed), expected, "{len}");
                assert_eq!(find(&text, "*//"), None, "{len}");
            }
        }
    }

    #[test]
    fn find_byte_gives_the_first_match_at_each_place() {
        for len in (0..24).chain(PART - 1..PART + 10) {
            for at in len.saturating_sub(24)..len {
                let mut bytes = vec![b'a'; len];
                bytes[at..].fill(b'<');
                assert_eq!(find_byte(&bytes, b'<'), Some(at), "{len} {at}");
                assert_eq!(position(&bytes, |&byte| byte == b'<'), Some(at));
            }
            assert_eq!(find_byte(&vec![0xFF; len], 0x7F), None);
        }
        assert_eq!(find_byte("\u{E9}&".as_bytes(), b'&'), Some(2));
    }

    #[test]
    fn a_search_finds_a_text_after_many_places_of_its_first_byte() {
        for count in 0..40 {
            let text = format!("{}-->", "-\u{E9}".repeat(count));
            for pattern in ["-->", "->", "-\u{E9}-->", "--\u{E9}"] {
                assert_eq!(
                    find(&text, pattern),
                    text.find(pattern),
                    "{pattern} {count}"
                );
            }
        }
    }

    #[test]
    fn a_plain_text_ends_at_a_tag_or_a_reference() {
        for text in [
            "",
            "a",
            "<",
            "&lt;<",
            "a\u{E9}&<",
            "seven b<&",
            "eight by&",
            "\0\0",
        ] {
            for start in 0..12 {
                let text = format!("{}{text}", "=".repeat(start));
                let expected = text.find(['<', '&']).unwrap_or(text.len());
                assert_eq!(plain_len(&text), Ok(expected), "{text:?}");
            }
        }
    }

    #[test]
    fn a_word_ends_at_white_space() {
        let long = "\u{E9}".repeat(PART);
        for text in [
            "",
            " ",
            "a",
            "\t a\r\nbc \x0C\u{A0}d ",
            &long,
            &" ".repeat(PART + 1),
        ] {
            let text = format!("{text}{text} e");
            let mut rest = text.as_str();
            let words = std::iter::from_fn(|| {
                let (word, after) = next_word(rest)?;
                rest = after;
                Some(word)
            });
            assert!(words.eq(text.split_ascii_whitespace()), "{text:?}");
        }
    }

    #[test]
    fn each_byte_that_is_not_base64_ends_the_characters() {
        let is_base64 = |byte: u8| byte.is_ascii_alphanumeric() || b"+/".contains(&byte);
        for byte in 0..=u8::MAX {
            for at in 0..20 {
                let mut bytes = b"QUJDRAz0/9+Zabcdefgh".to_vec();
                bytes[at] = byte;
                let expected = if is_base64(byte) { bytes.len() } else { at };
                assert_eq!(base64_chars(&bytes), expected, "{byte} at {at}");
            }
        }
    }

    #[test]
    fn parts_and_lines_are_those_of_the_standard_library() {
        let long = "\u{E9}".repeat(PART);
        for text in [
            "",
            "a",
            "\n",
            "a\n",
            "a\r\nb\r",
            "\n\na\n\n\nb",
            "\r\n\r\n",
            &long,
        ] {
            let text = format!("{text}{text}");
            assert!(lines(&text).eq(text.lines()), "{text:?}");
            assert!(split(&text, "\n").eq(text.split('\n')), "{text:?}");
            assert!(split(&text, "\n\n").eq(text.split("\n\n")), "{text:?}");
        }
    }

    #[test]
    fn a_text_of_each_length_has_the_new_part_at_each_place() {
        for count in [0, 1, 40_000] {
            let text = "a&amp;\u{E9}".repeat(count);
            assert_eq!(replace(&text, "&amp;", "&"), text.replace("&amp;", "&"));
        }
    }

    #[test]
    fn each_byte_that_is_not_ascii_is_in_the_count() {
        let text = "a\u{E9}\u{1F600}b".repeat(5);
        for len in 0..text.len() {
            let bytes = &text.as_bytes()[..len];
            let count = bytes.iter().filter(|byte| !byte.is_ascii()).count();
            assert_eq!(wide_bytes(bytes).0, count as u64, "{len}");
        }
    }

    #[test]
    fn bytes_that_are_not_text_give_the_failure_of_the_caller() {
        let text = |bytes: &[u8]| {
            let decoded = decode_text(bytes.to_vec(), Failure::UnknownFormat);
            decoded.map(|decoded| decoded.text)
        };
        assert_eq!(text(b"caf\xC3\xA9"), Ok("caf\u{E9}".to_owned()));
        assert_eq!(text(b"caf\xE9"), Ok("caf\u{E9}".to_owned()));
        assert_eq!(text(b"H\0i\0"), Ok("Hi".to_owned()));
        assert_eq!(text(b"\x7FELF\xFF\0"), Err(Failure::UnknownFormat));
    }
}
