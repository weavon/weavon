//! Text in vertical lines (tategaki). UAX #50 gives the direction of each
//! character. A short number stands upright in one cell (tate-chu-yoko,
//! JLReq §3.2.5).

use std::ops::Range;

use super::{CjkClass, classify_char, is_unambiguous_cjk};
use crate::cold_tables;

mod paper;

pub(crate) use paper::UprightGraphics;

/// The top of a glyph cell above the baseline, in em. It is the vertical
/// origin that a PDF reader takes for a font without `/DW2`.
pub(crate) const CELL_TOP: f64 = 0.88;

/// The distance from the baseline of a line to the center line of the glyph
/// cells, in em.
pub(crate) const CELL_CENTER: f64 = CELL_TOP - 0.5;

const MAX_CELL_DIGITS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Orientation {
    Upright,
    Sideways,
    FormOrUpright,
    FormOrSideways,
}

/// Returns the `Vertical_Orientation` property of a character. Unicode turns
/// a dash and an ellipsis, but a CJK font has a vertical form of them.
pub(crate) fn orientation(c: char) -> Orientation {
    match cold_tables::class(cold_tables::ORIENTATIONS, c) {
        Some(0 | SMALL_KANA) => Orientation::FormOrUpright,
        Some(2) => Orientation::FormOrSideways,
        Some(_) => Orientation::Upright,
        None => Orientation::Sideways,
    }
}

/// Returns the direction of `c` after the character `before` of the same text.
/// Unicode turns a tone mark, but a turned fourth tone of a Bopomofo syllable
/// looks like the second tone.
pub(crate) fn orientation_after(before: Option<char>, c: char) -> Orientation {
    let bopomofo = |c| matches!(c, '\u{3105}'..='\u{312F}' | '\u{31A0}'..='\u{31BF}');
    match c {
        'ˇ' | 'ˊ' | 'ˋ' if before.is_none_or(bopomofo) => Orientation::Upright,
        _ => orientation(c),
    }
}

const SMALL_KANA: u8 = 1;

pub(crate) fn is_small_kana(c: char) -> bool {
    cold_tables::class(cold_tables::ORIENTATIONS, c) == Some(SMALL_KANA)
}

pub(crate) fn fits_in_a_cell(text: &str) -> bool {
    (1..=MAX_CELL_DIGITS).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Before {
    pub(crate) character: Option<char>,
    pub(crate) space_after: bool,
}

/// Returns the place of the first number of `text` that gets its own cell. A
/// CJK character touches the number, and the characters around it belong to no
/// different script.
pub(crate) fn digit_cell(text: &str, before: Before) -> Option<Range<usize>> {
    let is_digit = |c: char| c.is_ascii_digit();
    let mut from = 0;
    while let Some(start) = text.get(from..)?.find(is_digit).map(|at| from + at) {
        let tail = text.get(start..)?;
        let len = tail.find(|c| !is_digit(c)).unwrap_or(tail.len());
        let inside = text.get(..start)?.chars().next_back();
        let left = inside.or(before.character);
        let right = tail.get(len..)?.chars().next();
        let touches =
            left.is_some() && !(inside.is_none() && before.space_after) || right.is_some();
        if len <= MAX_CELL_DIGITS && touches && left.into_iter().chain(right).all(is_cjk_side) {
            return Some(start..start + len);
        }
        from = start + len;
    }
    None
}

fn is_cjk_side(c: char) -> bool {
    is_unambiguous_cjk(c) || classify_char(c) == CjkClass::MiddleDot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_have_the_orientation_of_unicode() {
        for (chars, expected) in [
            ("日あア한①〒々！％℃☎😀", Orientation::Upright),
            ("Aa1 .-(→∑ﾊ", Orientation::Sideways),
            ("、。，．？っゃァヶ", Orientation::FormOrUpright),
            ("「」（）〔〕ー：“”〜…—", Orientation::FormOrSideways),
        ] {
            for c in chars.chars().filter(|&c| c != '！') {
                assert_eq!(orientation(c), expected, "{c}");
            }
        }
        assert_eq!(orientation('！'), Orientation::FormOrUpright);
    }

    #[test]
    fn a_short_number_next_to_cjk_text_gets_a_cell() {
        for (text, before, cell) in [
            ("第12章", "", Some("12")),
            ("5月", "", Some("5")),
            ("7", "第", Some("7")),
            ("1998年3月", "", Some("3")),
            ("3・11", "", Some("3")),
            ("12日", "と ", Some("12")),
            ("7", "", None),
            ("7", "約 ", None),
            ("15、", "iPhone ", None),
            ("1998年", "", None),
            ("約3.14倍", "", None),
            ("A4版", "", None),
            ("第5th", "", None),
        ] {
            let end = Before {
                character: before.trim_end().chars().next_back(),
                space_after: before.ends_with(' '),
            };
            let found = digit_cell(text, end).and_then(|range| text.get(range));
            assert_eq!(found, cell, "{before}{text}");
        }
    }
}
