use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    chars: Vec<char>,
    ignore_case: bool,
}

impl Pattern {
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

pub(crate) fn contains(pattern: &Pattern, text: &str) -> bool {
    let mut chars = Vec::new();
    push_folded(text, pattern.ignore_case, &mut chars);
    chars
        .windows(pattern.chars.len())
        .any(|window| window == pattern.chars.as_slice())
}

/// Tells whether `data` holds the text of `pattern` as UTF-8, as XML text
/// with character references, or as UTF-16BE.
pub(crate) fn in_bytes(pattern: &Pattern, data: &[u8]) -> bool {
    let wide = |data: &[u8]| -> String {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_be_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let utf8 = String::from_utf8_lossy(data);
    contains(pattern, &utf8)
        || (utf8.contains('&')
            && contains(
                pattern,
                &xml_units(&utf8).map(|(c, _)| c).collect::<String>(),
            ))
        || contains(pattern, &wide(data))
        || contains(pattern, &wide(data.get(1..).unwrap_or_default()))
}

/// Removes each match of `patterns` from `text`.
pub(crate) fn scrub(patterns: &[Pattern], text: &str) -> Option<String> {
    let mut rest = text;
    scrub_units(
        patterns,
        std::iter::from_fn(|| {
            let c = rest.chars().next()?;
            let (unit, tail) = rest.split_at(c.len_utf8());
            rest = tail;
            Some((c, unit))
        }),
    )
}

/// Removes each match of `patterns` from the XML text `text`. A match sees
/// the character that a reference such as `&amp;` stands for, and removes
/// the whole reference.
pub(crate) fn scrub_xml(patterns: &[Pattern], text: &str) -> Option<String> {
    scrub_units(patterns, xml_units(text))
}

fn scrub_units<'t>(
    patterns: &[Pattern],
    units: impl Iterator<Item = (char, &'t str)>,
) -> Option<String> {
    let units: Vec<(String, &str)> = units.map(|(c, raw)| (c.to_string(), raw)).collect();
    let found = find(patterns, units.iter().map(|(text, _)| text.as_str()));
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
            .map(|((_, raw), _)| *raw)
            .collect(),
    )
}

/// Splits XML text into characters. A character reference or a reference
/// to a predefined entity is one character (XML 1.0, 4.1 and 4.6).
fn xml_units(text: &str) -> impl Iterator<Item = (char, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let c = rest.chars().next()?;
        let (c, len) = match c {
            '&' => reference(rest).unwrap_or((c, 1)),
            _ => (c, c.len_utf8()),
        };
        let (unit, tail) = rest.split_at(len);
        rest = tail;
        Some((c, unit))
    })
}

/// Returns the character of the reference at the start of `text`, and the
/// length of the reference.
fn reference(text: &str) -> Option<(char, usize)> {
    let end = text.bytes().take(12).position(|byte| byte == b';')?;
    let c = match &text[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        name => {
            let number = name.strip_prefix('#')?;
            let value = match number.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(value)?
        }
    };
    Some((c, end + 1))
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
