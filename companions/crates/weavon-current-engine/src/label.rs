//! Labels that a legal text prints in front of its parts.

use std::cmp::Ordering;
use std::fmt;

/// A text that does not have the form that its type needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidName {
    expected: &'static str,
}

impl InvalidName {
    pub(crate) const fn expected(expected: &'static str) -> Self {
        InvalidName { expected }
    }
}

impl fmt::Display for InvalidName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Expected {}", self.expected)
    }
}

impl std::error::Error for InvalidName {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Numbering {
    LowerLetter,
    Digit,
    LowerRoman,
    UpperLetter,
    UpperRoman,
}

/// The text between the parentheses of a paragraph label, for example `iv`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParagraphLabel(String);

impl ParagraphLabel {
    /// Reads `text`, which is digits, letters or a Roman numeral.
    ///
    /// # Errors
    ///
    /// The text does not count anything, for example `see` or `0`.
    pub fn new(text: &str) -> Result<Self, InvalidName> {
        let label = ParagraphLabel(text.to_owned());
        if label.readings().next().is_none() {
            return Err(InvalidName::expected(
                "a paragraph label such as `a`, `1`, `iv` or `B`",
            ));
        }
        Ok(label)
    }

    /// Returns the text without its parentheses.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn readings(&self) -> impl Iterator<Item = (Numbering, u32)> {
        let text = self.0.as_str();
        let lower = text.to_ascii_lowercase();
        let by_case = if text.bytes().all(|b| b.is_ascii_lowercase()) {
            Some((Numbering::LowerLetter, Numbering::LowerRoman))
        } else if text.bytes().all(|b| b.is_ascii_uppercase()) {
            Some((Numbering::UpperLetter, Numbering::UpperRoman))
        } else {
            None
        };
        let lettered = by_case.map(|(letter, roman)| {
            [
                letter_position(&lower).map(|n| (letter, n)),
                roman_value(&lower).map(|n| (roman, n)),
            ]
        });
        digits_value(text)
            .map(|n| (Numbering::Digit, n))
            .into_iter()
            .chain(lettered.into_iter().flatten().flatten())
    }

    pub(crate) fn position_in(&self, numbering: Numbering) -> Option<u32> {
        self.readings()
            .find_map(|(kind, n)| (kind == numbering).then_some(n))
    }
}

impl fmt::Display for ParagraphLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({})", self.0)
    }
}

fn digits_value(text: &str) -> Option<u32> {
    let plain = (1..=4).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    if !plain || text.starts_with('0') {
        return None;
    }
    text.parse().ok()
}

fn letter_position(lower: &str) -> Option<u32> {
    let bytes = lower.as_bytes();
    let index = |b: u8| u32::from(b - b'a') + 1;
    match *bytes {
        [] => None,
        [b'a', second] if second != b'a' => Some(26 + index(second)),
        [first, ..] if bytes.len() <= 4 && bytes.iter().all(|b| *b == first) => {
            let rounds = u32::try_from(bytes.len() - 1).ok()?;
            Some(26 * rounds + index(first))
        }
        _ => None,
    }
}

fn roman_value(lower: &str) -> Option<u32> {
    let mut total = 0_i32;
    let mut previous = 0;
    for byte in lower.bytes().rev() {
        let value = match byte {
            b'i' => 1,
            b'v' => 5,
            b'x' => 10,
            b'l' => 50,
            b'c' => 100,
            _ => return None,
        };
        if value < previous {
            total -= value;
        } else {
            total += value;
            previous = value;
        }
    }
    let value = u32::try_from(total).ok()?;
    (value > 0 && roman_text(value) == lower).then_some(value)
}

fn roman_text(mut value: u32) -> String {
    const PARTS: [(u32, &str); 9] = [
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut text = String::new();
    for (part, letters) in PARTS {
        while value >= part {
            text.push_str(letters);
            value -= part;
        }
    }
    text
}

/// A section number, for example `2.3`, `14.1a` or `1831.205-70`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SectionNumber {
    text: String,
    parts: Vec<(u32, Option<char>)>,
}

impl SectionNumber {
    /// Reads a complete section number.
    ///
    /// # Errors
    ///
    /// The text is not groups of digits, joined by `.` or `-`, where each
    /// group can end in one lowercase letter.
    pub fn new(text: &str) -> Result<Self, InvalidName> {
        match Self::at_start(text) {
            Some((number, "")) => Ok(number),
            _ => Err(InvalidName::expected("a section number such as `2.3`")),
        }
    }

    pub(crate) fn at_start(text: &str) -> Option<(Self, &str)> {
        let mut parts = Vec::new();
        let mut end = 0;
        loop {
            let from = if parts.is_empty() { 0 } else { end + 1 };
            let group = text.get(from..)?;
            let digits = group.bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=6).contains(&digits) {
                break;
            }
            let value = group[..digits].parse().ok()?;
            let mut after = group[digits..].chars();
            let letter = after
                .next()
                .filter(char::is_ascii_lowercase)
                .filter(|_| !after.next().is_some_and(char::is_alphanumeric));
            parts.push((value, letter));
            end = from + digits + usize::from(letter.is_some());
            if !text[end..].starts_with(['.', '-']) {
                break;
            }
        }
        (!parts.is_empty()).then(|| {
            let number = SectionNumber {
                text: text[..end].to_owned(),
                parts,
            };
            (number, &text[end..])
        })
    }

    /// Returns the number as the text prints it.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub(crate) fn groups(&self) -> usize {
        self.parts.len()
    }

    pub(crate) fn has_letter(&self) -> bool {
        self.parts.iter().any(|(_, letter)| letter.is_some())
    }

    pub(crate) fn is_inside(&self, outer: &Self) -> bool {
        self.parts.len() > outer.parts.len() && self.parts.starts_with(&outer.parts)
    }

    pub(crate) fn comes_after(&self, before: &Self) -> bool {
        let shared = self
            .parts
            .iter()
            .zip(&before.parts)
            .take_while(|(a, b)| a == b)
            .count();
        let (Some(new), Some(old)) = (self.parts.get(shared), before.parts.get(shared)) else {
            return false;
        };
        new.0 == old.0 + 1 && self.parts[shared + 1..].iter().all(|part| part.0 == 1)
    }

    pub(crate) fn is_sibling_of(&self, other: &Self) -> bool {
        let shared = self.parts.len() - 1;
        self.parts.len() == other.parts.len() && self.parts[..shared] == other.parts[..shared]
    }
}

impl PartialOrd for SectionNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SectionNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts
            .cmp(&other.parts)
            .then_with(|| self.text.cmp(&other.text))
    }
}

impl fmt::Display for SectionNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// The word in front of the label of a named part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    /// `Exhibit`.
    Exhibit,
    /// `Schedule`.
    Schedule,
    /// `Annex`.
    Annex,
    /// `Appendix`.
    Appendix,
    /// `Attachment`.
    Attachment,
    /// `Chapter`, which holds parts and articles.
    Chapter,
    /// `Part`, which holds subparts and sections.
    Part,
    /// `Subpart`, which holds sections.
    Subpart,
    /// `Article`, which holds sections.
    Article,
}

impl PartKind {
    const ALL: [(PartKind, &'static str); 9] = [
        (PartKind::Exhibit, "exhibit"),
        (PartKind::Schedule, "schedule"),
        (PartKind::Annex, "annex"),
        (PartKind::Appendix, "appendix"),
        (PartKind::Attachment, "attachment"),
        (PartKind::Chapter, "chapter"),
        (PartKind::Part, "part"),
        (PartKind::Subpart, "subpart"),
        (PartKind::Article, "article"),
    ];

    /// Tells if the part stands after the body, as an exhibit does.
    pub const fn is_attachment(self) -> bool {
        matches!(
            self,
            PartKind::Exhibit
                | PartKind::Schedule
                | PartKind::Annex
                | PartKind::Appendix
                | PartKind::Attachment
        )
    }

    pub(crate) fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find_map(|(kind, word)| (*kind == self).then_some(*word))
            .unwrap_or_default()
    }
}

/// The name of a part, for example `Exhibit D-1` or `Schedule 2.1`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartLabel {
    kind: PartKind,
    id: String,
}

impl PartLabel {
    /// Reads a complete name such as `Exhibit A`. The case does not matter.
    ///
    /// # Errors
    ///
    /// The text is not a known word and one label.
    pub fn new(text: &str) -> Result<Self, InvalidName> {
        match Self::at_start(text.trim()) {
            Some((label, id_end)) if id_end == text.trim().len() => Ok(label),
            _ => Err(InvalidName::expected("a part name such as `Exhibit A`")),
        }
    }

    /// Returns the kind of the part.
    pub const fn kind(&self) -> PartKind {
        self.kind
    }

    /// Returns the label without its word, in uppercase.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn at_start(text: &str) -> Option<(Self, usize)> {
        let word_len = text.bytes().take_while(u8::is_ascii_alphabetic).count();
        let word = text[..word_len].to_ascii_lowercase();
        let kind = PartKind::ALL
            .iter()
            .find_map(|(kind, name)| (*name == word).then_some(*kind))?;
        let after = &text[word_len..];
        let id_start = text.len() - after.trim_start().len();
        if id_start == word_len {
            return None;
        }
        let opening = after
            .trim_start()
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\u{201c}'));
        let id_start = id_start + opening.map_or(0, char::len_utf8);
        let rest = &text[id_start..];
        let allowed = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-');
        let run = rest.bytes().take_while(allowed).count();
        let id = rest[..run].trim_end_matches(['.', '-']);
        let after_id = &rest[id.len()..];
        let closing = after_id
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\u{201d}'));
        let closing = closing.filter(|_| opening.is_some());
        let ends_clean = opening.is_some() == closing.is_some()
            && !after_id.starts_with(['\'', '\u{2019}', '_', '/']);
        (ends_clean && is_part_id(id)).then(|| {
            let label = PartLabel {
                kind,
                id: id.to_ascii_uppercase(),
            };
            (
                label,
                id_start + id.len() + closing.map_or(0, char::len_utf8),
            )
        })
    }
}

fn is_part_id(id: &str) -> bool {
    let first = id.split(['.', '-']).next().unwrap_or_default();
    let counted = first.bytes().all(|b| b.is_ascii_digit()) && first.len() <= 4;
    let letters = first.len() <= 2 && first.bytes().all(|b| b.is_ascii_uppercase());
    let numeral = first.bytes().all(|b| b.is_ascii_uppercase())
        && roman_value(&first.to_ascii_lowercase()).is_some();
    let letter_and_digits = first.starts_with(|c: char| c.is_ascii_uppercase())
        && first[1..].bytes().all(|b| b.is_ascii_digit());
    let digits_and_letter = first.ends_with(|c: char| c.is_ascii_uppercase())
        && first[..first.len() - 1].bytes().all(|b| b.is_ascii_digit());
    let groups_ok = id.split(['.', '-']).all(|group| {
        !group.is_empty() && group.len() <= 5 && !group.bytes().any(|b| b.is_ascii_lowercase())
    });
    !first.is_empty()
        && groups_ok
        && (counted || letters || numeral || letter_and_digits || digits_and_letter)
}

impl fmt::Display for PartLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.kind.word(), self.id.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readings(text: &str) -> Vec<(Numbering, u32)> {
        ParagraphLabel::new(text)
            .iter()
            .flat_map(ParagraphLabel::readings)
            .collect()
    }

    #[test]
    fn a_label_has_each_reading_that_a_drafter_can_mean() {
        assert_eq!(
            readings("i"),
            [(Numbering::LowerLetter, 9), (Numbering::LowerRoman, 1)]
        );
        assert_eq!(readings("xxxii"), [(Numbering::LowerRoman, 32)]);
        assert_eq!(readings("bb"), [(Numbering::LowerLetter, 28)]);
        assert_eq!(
            readings("C"),
            [(Numbering::UpperLetter, 3), (Numbering::UpperRoman, 100)]
        );
        assert_eq!(readings("12"), [(Numbering::Digit, 12)]);
    }

    #[test]
    fn a_word_in_parentheses_is_not_a_label() {
        for word in ["", "see", "iiv", "Authority", "or", "0", "01", "aB", "1a"] {
            assert!(ParagraphLabel::new(word).is_err(), "{word}");
        }
    }

    #[test]
    fn section_numbers_sort_by_value() -> Result<(), crate::InvalidName> {
        let mut numbers: Vec<_> = ["2.10", "2.9", "3a", "4", "3", "1831.205-70", "2"]
            .iter()
            .map(|text| SectionNumber::new(text))
            .collect::<Result<_, _>>()?;
        numbers.sort();
        let texts: Vec<_> = numbers.iter().map(SectionNumber::as_str).collect();
        assert_eq!(texts, ["2", "2.9", "2.10", "3", "3a", "4", "1831.205-70"]);
        for text in ["2.", "", "x", "2..3", "2 ", "1234567"] {
            assert!(SectionNumber::new(text).is_err(), "{text}");
        }
        Ok(())
    }

    #[test]
    fn part_names_need_a_label() -> Result<(), crate::InvalidName> {
        let read = |text: &str| PartLabel::new(text).map(|label| label.to_string());
        assert_eq!(read("Exhibit D-1")?, "exhibit-d-1");
        assert_eq!(read("SCHEDULE 2.1")?, "schedule-2.1");
        assert_eq!(read("Exhibit AA-4")?, "exhibit-aa-4");
        assert_eq!(read("Article XIV")?, "article-xiv");
        for text in [
            "Schedule of Fees",
            "Exhibit",
            "Exhibit to",
            "Exhibit A's",
            "Part TIME",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        Ok(())
    }
}
