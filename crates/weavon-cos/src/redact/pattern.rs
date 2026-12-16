//! The text that a redaction looks for. A match skips whitespace, so
//! `John Smith` matches `JohnSmith`, and text that a TJ kerning number
//! splits.

use std::ops::Range;

/// A text pattern with no whitespace, in lowercase when the match ignores
/// case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    chars: Vec<char>,
    ignore_case: bool,
}

impl Pattern {
    /// Returns `None` for text with no character other than whitespace.
    pub(crate) fn new(text: &str, ignore_case: bool) -> Option<Pattern> {
        let mut chars = Vec::new();
        push_folded(text, ignore_case, &mut chars);
        (!chars.is_empty()).then_some(Pattern { chars, ignore_case })
    }
}

fn push_folded(text: &str, ignore_case: bool, out: &mut Vec<char>) {
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if ignore_case {
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
}

/// Returns the ranges of units whose text holds a match of a pattern. A
/// unit is a glyph or a character, and its text can be empty or hold more
/// than one character.
pub(crate) fn find<'t>(
    patterns: &[Pattern],
    units: impl Iterator<Item = &'t str> + Clone,
) -> Vec<Range<usize>> {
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
        for (index, text) in units.clone().enumerate() {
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

/// Returns `true` when `text` holds a match of `pattern`.
pub(crate) fn contains(pattern: &Pattern, text: &str) -> bool {
    let mut chars = Vec::new();
    push_folded(text, pattern.ignore_case, &mut chars);
    chars
        .windows(pattern.chars.len())
        .any(|window| window == pattern.chars.as_slice())
}

/// Returns `true` when `data`, read as UTF-8 or as UTF-16BE from an even
/// or an odd byte, holds a match of `pattern`.
pub(crate) fn holds(pattern: &Pattern, data: &[u8]) -> bool {
    let wide = |data: &[u8]| -> String {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    contains(pattern, &String::from_utf8_lossy(data))
        || contains(pattern, &wide(data))
        || contains(pattern, &wide(data.get(1..).unwrap_or_default()))
}

/// Removes each match of a pattern from `text`, with the whitespace inside
/// the match. Returns `None` when `text` has no match.
pub(crate) fn scrub(patterns: &[Pattern], text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut units = [0u8; 4];
    let texts: Vec<String> = chars
        .iter()
        .map(|c| c.encode_utf8(&mut units).to_owned())
        .collect();
    let found = find(patterns, texts.iter().map(String::as_str));
    if found.is_empty() {
        return None;
    }
    let mut gone = vec![false; chars.len()];
    for range in found {
        gone[range].fill(true);
    }
    Some(
        chars
            .iter()
            .zip(gone)
            .filter(|(_, gone)| !gone)
            .map(|(c, _)| *c)
            .collect(),
    )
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
            ["Jo", "hn", " ", "Sm", "ith", "!"].into_iter(),
        );
        assert_eq!(found, vec![0..5]);
        assert!(find(&patterns(&[("john", false)]), ["John"].into_iter()).is_empty());
        assert_eq!(
            find(&patterns(&[("john", true)]), ["xJOHN"].into_iter()),
            vec![0..1]
        );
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
}
