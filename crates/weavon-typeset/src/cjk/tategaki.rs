//! Text in vertical lines (tategaki): the direction of each character (UAX
//! #50), the short numbers that stand upright in one cell (tate-chu-yoko,
//! JLReq §3.2.5), and the axes of the paper.

use std::ops::Range;

use super::{CjkClass, classify_char, is_unambiguous_cjk};

mod paper;

pub(crate) use paper::UprightGraphics;

/// The distance from the baseline of a line to the center line of the glyph
/// cells, in em. A CJK glyph goes from 0.12 em under the baseline to 0.88 em
/// above it.
pub(crate) const CELL_CENTER: f64 = 0.38;

/// The most digits that share one cell.
const CELL_DIGITS: usize = 2;

/// The direction of a character in a vertical line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Orientation {
    /// Upright.
    Upright,
    /// Turned by 90 degrees to the right.
    Sideways,
    /// The vertical form of the font, or else upright.
    FormOrUpright,
    /// The vertical form of the font, or else turned.
    FormOrSideways,
}

/// Returns the `Vertical_Orientation` property of a character. Unicode turns
/// a dash and an ellipsis, but a CJK font has a vertical form of them.
pub(crate) fn orientation(c: char) -> Orientation {
    match c {
        '\u{3001}'
        | '\u{3002}'
        | '\u{309B}'
        | '\u{309C}'
        | '\u{32FF}'..='\u{3357}'
        | '\u{337B}'..='\u{337F}'
        | '\u{FE50}'..='\u{FE52}'
        | '！'
        | '，'
        | '．'
        | '？'
        | '\u{1F200}'
        | '\u{1F201}' => Orientation::FormOrUpright,
        _ if is_small_kana(c) => Orientation::FormOrUpright,
        '—'
        | '―'
        | '…'
        | '‥'
        | '‘'
        | '’'
        | '“'
        | '”'
        | '\u{2329}'
        | '\u{232A}'
        | '〈'..='】'
        | '〔'..='〟'
        | '〰'
        | '゠'
        | 'ー'
        | '\u{FE59}'..='\u{FE5E}'
        | '（'
        | '）'
        | '：'
        | '；'
        | '［'
        | '］'
        | '＿'
        | '｛'..='｠'
        | '￣' => Orientation::FormOrSideways,
        '␣'
        | '\u{218A}'
        | '\u{218B}'
        | '\u{FE58}'
        | '\u{FE63}'..='\u{FE66}'
        | '－'
        | '＜'..='＞' => Orientation::Sideways,
        '§'
        | '©'
        | '®'
        | '±'
        | '¼'..='¾'
        | '×'
        | '÷'
        | '\u{2EA}'
        | '\u{2EB}'
        | '\u{1100}'..='\u{11FF}'
        | '\u{1401}'..='\u{167F}'
        | '\u{18B0}'..='\u{18FF}'
        | '‖'
        | '†'
        | '‡'
        | '‰'
        | '‱'
        | '※'
        | '‼'
        | '⁂'
        | '⁇'..='⁉'
        | '⁑'
        | '\u{20DD}'..='\u{20E0}'
        | '\u{20E2}'..='\u{20E4}'
        | '℀'
        | '℁'
        | '℃'..='℉'
        | 'ℏ'
        | 'ℓ'
        | '℔'
        | '№'
        | '℗'
        | '℞'..='℣'
        | '℥'
        | '℧'
        | '℩'
        | '℮'
        | 'ℵ'..='ℿ'
        | 'ⅅ'..='⅊'
        | '⅌'
        | '⅍'
        | '⅏'..='\u{218F}'
        | '∞'
        | '∴'
        | '∵'
        | '⌀'..='⌇'
        | '⌌'..='⌟'
        | '⌤'..='⌨'
        | '⌫'
        | '\u{237D}'..='\u{239A}'
        | '\u{23BE}'..='\u{23CD}'
        | '⏏'
        | '\u{23D1}'..='\u{23DB}'
        | '⏢'..='\u{24FF}'
        | '■'..='☙'
        | '☠'..='❧'
        | '❶'..='➓'
        | '⬒'..='⬯'
        | '⭐'..='⭙'
        | '\u{2B97}'
        | '\u{2BB8}'..='\u{2BD1}'
        | '\u{2BD3}'..='\u{2BEB}'
        | '\u{2BF0}'..='\u{2BFF}'
        | '\u{2E50}'
        | '\u{2E51}'
        | '\u{2E80}'..='\u{A4CF}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7FF}'
        | '\u{E000}'..='\u{FAFF}'
        | '\u{FE10}'..='\u{FE1F}'
        | '\u{FE30}'..='\u{FE48}'
        | '\u{FE53}'..='\u{FE6F}'
        | '\u{FF01}'..='\u{FF60}'
        | '\u{FFE0}'..='\u{FFE7}'
        | '\u{FFFC}'
        | '\u{FFFD}'
        | '\u{10980}'..='\u{1099F}'
        | '\u{11580}'..='\u{115FF}'
        | '\u{11A00}'..='\u{11ABF}'
        | '\u{13000}'..='\u{1467F}'
        | '\u{16FE0}'..='\u{191DF}'
        | '\u{1AFF0}'..='\u{1B2FF}'
        | '\u{1CEC0}'..='\u{1CEDC}'
        | '\u{1CEE0}'..='\u{1CEF0}'
        | '\u{1CF00}'..='\u{1CFCF}'
        | '\u{1D000}'..='\u{1D1FF}'
        | '\u{1D2E0}'..='\u{1D37F}'
        | '\u{1D800}'..='\u{1DAAF}'
        | '\u{1F000}'..='\u{1F7FF}'
        | '\u{1F900}'..='\u{1FAFF}'
        | '\u{20000}'..='\u{3FFFD}'
        | '\u{F0000}'..='\u{10FFFD}' => Orientation::Upright,
        _ => Orientation::Sideways,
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

/// Returns `true` for a kana that is smaller than its cell.
pub(crate) fn is_small_kana(c: char) -> bool {
    matches!(
        c,
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ'
            | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ'
            | 'ヶ' | '\u{3127}' | '\u{31B4}'..='\u{31B7}' | '\u{31BB}'
            | '\u{31F0}'..='\u{31FF}' | '\u{1B132}' | '\u{1B150}'..='\u{1B152}'
            | '\u{1B155}' | '\u{1B164}'..='\u{1B168}'
    )
}

/// Returns `true` when `text` is a number that fits in one cell.
pub(crate) fn fits_in_a_cell(text: &str) -> bool {
    (1..=CELL_DIGITS).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The end of the content before a text.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Before {
    /// The last character that is not a space.
    pub(crate) last: Option<char>,
    /// `true` when a space follows it.
    pub(crate) space: bool,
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
        let left = inside.or(before.last);
        let right = tail.get(len..)?.chars().next();
        let touches = left.is_some() && !(inside.is_none() && before.space) || right.is_some();
        if len <= CELL_DIGITS && touches && left.into_iter().chain(right).all(is_cjk_side) {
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
                last: before.trim_end().chars().next_back(),
                space: before.ends_with(' '),
            };
            let found = digit_cell(text, end).and_then(|range| text.get(range));
            assert_eq!(found, cell, "{before}{text}");
        }
    }
}
