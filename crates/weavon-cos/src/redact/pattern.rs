use std::collections::VecDeque;
use std::ops::Range;

use super::markup::{self, MARKUP_DIVIDER};
use crate::object::Name;
use crate::syntax::hex_digit;
use crate::text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    chars: Vec<char>,
    ignore_case: bool,
    spaced: bool,
}

impl Pattern {
    pub(crate) fn new(text: &str, ignore_case: bool) -> Option<Pattern> {
        let mut chars = Vec::new();
        push_folded(text, ignore_case, &mut chars);
        let spaced = text.trim().contains(char::is_whitespace);
        (!chars.is_empty()).then_some(Pattern {
            chars,
            ignore_case,
            spaced,
        })
    }
}

fn is_ignored(c: char) -> bool {
    c.is_whitespace() || c == MARKUP_DIVIDER
}

fn push_folded(text: &str, ignore_case: bool, out: &mut Vec<char>) {
    for c in text.chars().filter(|&c| !is_ignored(c)) {
        if ignore_case {
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
}

#[inline(never)]
pub(crate) fn find(patterns: &[Pattern], units: &[&str]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for ignore_case in [false, true] {
        if !patterns
            .iter()
            .any(|pattern| pattern.ignore_case == ignore_case)
        {
            continue;
        }
        let mut chars = Vec::new();
        let mut owners = Vec::new();
        for (index, &text) in units.iter().enumerate() {
            push_folded(text, ignore_case, &mut chars);
            owners.resize(chars.len(), index);
        }
        for pattern in patterns
            .iter()
            .filter(|pattern| pattern.ignore_case == ignore_case)
        {
            let len = pattern.chars.len();
            for start in 0..chars.len().saturating_sub(len - 1) {
                if chars[start..start + len] == pattern.chars[..] {
                    found.push(owners[start]..owners[start + len - 1] + 1);
                }
            }
        }
    }
    found
}

pub(crate) fn contains(pattern: &Pattern, text: &str) -> bool {
    holds_chars(pattern, &mut text.chars())
}

/// Matches `chars` with a window of the pattern length, so a long stream
/// needs no copy of its text.
#[inline(never)]
fn holds_chars(pattern: &Pattern, chars: &mut dyn Iterator<Item = char>) -> bool {
    let len = pattern.chars.len();
    let mut window = VecDeque::with_capacity(len);
    let mut push = |c: char| {
        if window.len() == len {
            window.pop_front();
        }
        window.push_back(c);
        window.len() == len && window.iter().eq(&pattern.chars)
    };
    for c in chars {
        if is_ignored(c) {
            continue;
        }
        let found = match pattern.ignore_case {
            true => c.to_lowercase().any(&mut push),
            false => push(c),
        };
        if found {
            return true;
        }
    }
    false
}

/// Matches `text` as it is, with its XML references read, and as a
/// reader of XML shows it.
#[inline(never)]
fn holds_text_str(pattern: &Pattern, text: &str) -> bool {
    if holds_chars(pattern, &mut text.chars()) {
        return true;
    }
    text.contains(['&', '<'])
        && (holds_chars(pattern, &mut xml_units(text).map(|(c, _)| c))
            || holds_chars(pattern, &mut markup::shown(text).text.chars()))
}

fn holds_text(pattern: &Pattern, chars: impl Iterator<Item = char> + Clone) -> bool {
    if holds_chars(pattern, &mut chars.clone()) {
        return true;
    }
    let is_xml = chars.clone().any(|c| matches!(c, '&' | '<'));
    is_xml && {
        let text: String = chars.collect();
        holds_chars(pattern, &mut xml_units(&text).map(|(c, _)| c))
            || holds_chars(pattern, &mut markup::shown(&text).text.chars())
    }
}

pub(crate) fn in_text(pattern: &Pattern, text: &str) -> bool {
    holds_text_str(pattern, text)
}

pub(crate) fn in_name(pattern: &Pattern, name: &Name) -> bool {
    let bytes = name.as_bytes();
    let no_space = pattern.spaced && bytes.iter().all(u8::is_ascii_graphic);
    !no_space && contains(pattern, &name_text(name))
}

pub(crate) fn name_text(name: &Name) -> String {
    std::str::from_utf8(name.as_bytes())
        .map_or_else(|_| text::decode(name.as_bytes()), str::to_owned)
}

pub(crate) fn in_bytes(pattern: &Pattern, data: &[u8]) -> bool {
    const REPLACEMENT: char = char::REPLACEMENT_CHARACTER;
    let bytes = |data: &[u8]| {
        let utf8 = data.utf8_chunks().flat_map(|chunk| {
            let bad = (!chunk.invalid().is_empty()).then_some(REPLACEMENT);
            chunk.valid().chars().chain(bad)
        });
        holds_text(pattern, utf8)
            || (!pattern.chars.iter().all(char::is_ascii)
                && holds_text(pattern, text::decode(data).chars()))
    };
    let utf16 = |data: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = data.as_chunks().0.iter().map(move |&pair| unit(pair));
        holds_text(
            pattern,
            char::decode_utf16(units).map(|c| c.unwrap_or(REPLACEMENT)),
        )
    };
    let utf32 = |data: &[u8], unit: fn([u8; 4]) -> u32| {
        let units = data.as_chunks().0.iter().map(move |&four| unit(four));
        holds_text(
            pattern,
            units.map(|code| char::from_u32(code).unwrap_or(REPLACEMENT)),
        )
    };
    let from = |start: usize| data.get(start..).unwrap_or_default();
    let zeros = data.windows(2).any(|pair| pair == [0, 0]);
    bytes(data)
        || (data.contains(&b'#') && bytes(&unescaped(data)))
        || (0..2).any(|start| {
            utf16(from(start), u16::from_be_bytes) || utf16(from(start), u16::from_le_bytes)
        })
        || (zeros
            && (0..4).any(|start| {
                utf32(from(start), u32::from_be_bytes) || utf32(from(start), u32::from_le_bytes)
            }))
}

fn unescaped(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data;
    while let [byte, tail @ ..] = rest {
        rest = tail;
        if let (b'#', [high, low, after @ ..]) = (byte, tail)
            && let (Some(high), Some(low)) = (hex_digit(*high), hex_digit(*low))
        {
            out.push(high << 4 | low);
            rest = after;
        } else {
            out.push(*byte);
        }
    }
    out
}

/// The encodings of XMP metadata (ISO 16684-1, 7.1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    Utf8,
    Utf16Be,
    Utf16Le,
    Utf32Be,
    Utf32Le,
}

impl Encoding {
    pub(super) fn is_utf16(self) -> bool {
        matches!(self, Encoding::Utf16Be | Encoding::Utf16Le)
    }

    /// Reads the encoding from a byte order mark or from the zero bytes of
    /// the first character, which is ASCII (XML 1.0, Appendix F).
    pub(super) fn of_xml(data: &[u8]) -> Encoding {
        match data {
            [0, 0, 0xFE, 0xFF, ..] | [0, 0, 0, _, ..] => Encoding::Utf32Be,
            [0xFF, 0xFE, 0, 0, ..] | [_, 0, 0, 0, ..] => Encoding::Utf32Le,
            [0xFE, 0xFF, ..] | [0, _, ..] => Encoding::Utf16Be,
            [0xFF, 0xFE, ..] | [_, 0, ..] => Encoding::Utf16Le,
            _ => Encoding::Utf8,
        }
    }

    pub(super) fn decode(self, data: &[u8]) -> String {
        let wide = |unit: fn([u8; 2]) -> u16| {
            let units: Vec<u16> = data.as_chunks().0.iter().map(|&pair| unit(pair)).collect();
            String::from_utf16_lossy(&units)
        };
        let full = |unit: fn([u8; 4]) -> u32| {
            let units = data
                .as_chunks()
                .0
                .iter()
                .map(|&unit_bytes| unit(unit_bytes));
            units
                .map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        };
        match self {
            Encoding::Utf8 => String::from_utf8_lossy(data).into_owned(),
            Encoding::Utf16Be => wide(u16::from_be_bytes),
            Encoding::Utf16Le => wide(u16::from_le_bytes),
            Encoding::Utf32Be => full(u32::from_be_bytes),
            Encoding::Utf32Le => full(u32::from_le_bytes),
        }
    }

    pub(super) fn encode(self, text: &str) -> Vec<u8> {
        let full = |bytes: fn(u32) -> [u8; 4]| text.chars().flat_map(|c| bytes(c.into())).collect();
        match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Encoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf32Be => full(u32::to_be_bytes),
            Encoding::Utf32Le => full(u32::to_le_bytes),
        }
    }
}

pub(crate) fn scrub(patterns: &[Pattern], text: &str) -> Option<String> {
    let mut units = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let (unit, tail) = rest.split_at(c.len_utf8());
        rest = tail;
        units.push((c, unit));
    }
    scrub_units(patterns, &units)
}

pub(crate) fn scrub_xml(patterns: &[Pattern], text: &str) -> Option<String> {
    let units: Vec<(char, &str)> = xml_units(text).collect();
    scrub_units(patterns, &units)
}

#[inline(never)]
fn scrub_units(patterns: &[Pattern], units: &[(char, &str)]) -> Option<String> {
    let strings: Vec<String> = units.iter().map(|&(c, _)| c.to_string()).collect();
    let slices: Vec<&str> = strings.iter().map(String::as_str).collect();
    let found = find(patterns, &slices);
    if found.is_empty() {
        return None;
    }
    let mut gone = vec![false; units.len()];
    for range in found {
        gone[range].fill(true);
    }
    Some(
        units
            .iter()
            .zip(gone)
            .filter(|(_, gone)| !gone)
            .map(|(&(_, raw), _)| raw)
            .collect(),
    )
}

pub(super) struct XmlUnits<'t> {
    rest: &'t str,
}

impl<'t> Iterator for XmlUnits<'t> {
    type Item = (char, &'t str);

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        let c = self.rest.chars().next()?;
        let (c, len) = match c {
            '&' => reference(self.rest).unwrap_or((c, 1)),
            _ => (c, c.len_utf8()),
        };
        let (unit, tail) = self.rest.split_at(len);
        self.rest = tail;
        Some((c, unit))
    }
}

/// Splits XML text into characters. A character reference or a reference
/// to a predefined entity is one character (XML 1.0, 4.1 and 4.6).
pub(super) fn xml_units(text: &str) -> XmlUnits<'_> {
    XmlUnits { rest: text }
}

fn reference(text: &str) -> Option<(char, usize)> {
    let Some(number) = text.strip_prefix("&#") else {
        let end = text.bytes().take(6).position(|byte| byte == b';')?;
        let c = match &text[1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => return None,
        };
        return Some((c, end + 1));
    };
    let (radix, digits) = match number.strip_prefix('x') {
        Some(hex) => (16, hex),
        None => (10, number),
    };
    let zeros = digits.bytes().take_while(|&byte| byte == b'0').count();
    let significant = &digits[zeros..];
    let len = significant
        .bytes()
        .take(8)
        .take_while(|&byte| char::from(byte).is_digit(radix))
        .count();
    if zeros + len == 0 || significant.as_bytes().get(len) != Some(&b';') {
        return None;
    }
    let value = match len {
        0 => 0,
        _ => u32::from_str_radix(&significant[..len], radix).ok()?,
    };
    Some((
        char::from_u32(value)?,
        text.len() - significant.len() + len + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns(texts: &[(&str, bool)]) -> Vec<Pattern> {
        texts
            .iter()
            .filter_map(|&(text, fold)| Pattern::new(text, fold))
            .collect()
    }

    #[test]
    fn a_match_skips_whitespace_and_spans_units() {
        let found = find(
            &patterns(&[("John Smith", false)]),
            &["Jo", "hn", " ", "Sm", "ith", "!"],
        );
        assert_eq!(found, vec![0..5]);
        assert!(find(&patterns(&[("john", false)]), &["John"]).is_empty());
        assert_eq!(find(&patterns(&[("john", true)]), &["xJOHN"]), vec![0..1]);
        assert!(Pattern::new(" \t", true).is_none());
    }

    #[test]
    fn a_scrub_removes_each_match_and_keeps_the_rest() {
        let all = patterns(&[("John Smith", true), ("555-0100", false)]);
        assert_eq!(
            scrub(&all, "Report on JOHN  SMITH, tel 555-0100.").as_deref(),
            Some("Report on , tel .")
        );
        assert_eq!(scrub(&all, "nothing here"), None);
    }

    #[test]
    fn an_xml_scrub_removes_the_whole_reference_of_a_matched_character() {
        let all = patterns(&[("R&D", true), ("<b>", false)]);
        assert_eq!(
            scrub_xml(&all, "x R&#38;D &#x52;&amp;d &lt;b&gt; &bogus; &").as_deref(),
            Some("x    &bogus; &")
        );
        assert!(in_bytes(&all[0], b"r&#x26;D"));
        assert!(!in_bytes(&all[0], b"r&#x27;D"));
    }
}
