//! The Mathematical Alphanumeric Symbols block (U+1D400 to U+1D7FF) and the
//! letters that Unicode encodes outside of it.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Alphabet {
    Bold,
    Italic,
    BoldItalic,
    Script,
    BoldScript,
    Fraktur,
    DoubleStruck,
    BoldFraktur,
    SansSerif,
    SansSerifBold,
    SansSerifItalic,
    SansSerifBoldItalic,
    Monospace,
}

use Alphabet::{
    Bold, BoldFraktur, BoldItalic, BoldScript, DoubleStruck, Fraktur, Italic, Monospace, SansSerif,
    SansSerifBold, SansSerifBoldItalic, SansSerifItalic, Script,
};

const LATIN_START: u32 = 0x1D400;
const LATIN: [Alphabet; 13] = [
    Bold,
    Italic,
    BoldItalic,
    Script,
    BoldScript,
    Fraktur,
    DoubleStruck,
    BoldFraktur,
    SansSerif,
    SansSerifBold,
    SansSerifItalic,
    SansSerifBoldItalic,
    Monospace,
];

const GREEK_START: u32 = 0x1D6A8;
const GREEK: [Alphabet; 5] = [Bold, Italic, BoldItalic, SansSerifBold, SansSerifBoldItalic];
/// The order of the characters in each Greek alphabet of the block.
const GREEK_ORDER: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";

const DIGIT_START: u32 = 0x1D7CE;
const DIGITS: [Alphabet; 5] = [Bold, DoubleStruck, SansSerif, SansSerifBold, Monospace];

const IRREGULAR: [(Alphabet, char, char); 26] = [
    (Italic, 'h', 'ℎ'),
    (Script, 'B', 'ℬ'),
    (Script, 'E', 'ℰ'),
    (Script, 'F', 'ℱ'),
    (Script, 'H', 'ℋ'),
    (Script, 'I', 'ℐ'),
    (Script, 'L', 'ℒ'),
    (Script, 'M', 'ℳ'),
    (Script, 'R', 'ℛ'),
    (Script, 'e', 'ℯ'),
    (Script, 'g', 'ℊ'),
    (Script, 'o', 'ℴ'),
    (Fraktur, 'C', 'ℭ'),
    (Fraktur, 'H', 'ℌ'),
    (Fraktur, 'I', 'ℑ'),
    (Fraktur, 'R', 'ℜ'),
    (Fraktur, 'Z', 'ℨ'),
    (DoubleStruck, 'C', 'ℂ'),
    (DoubleStruck, 'H', 'ℍ'),
    (DoubleStruck, 'N', 'ℕ'),
    (DoubleStruck, 'P', 'ℙ'),
    (DoubleStruck, 'Q', 'ℚ'),
    (DoubleStruck, 'R', 'ℝ'),
    (DoubleStruck, 'Z', 'ℤ'),
    (Italic, 'ı', '𝚤'),
    (Italic, 'ȷ', '𝚥'),
];

impl Alphabet {
    pub(crate) fn from_mathvariant(value: &str) -> Option<Self> {
        Some(match value {
            "bold" => Bold,
            "italic" => Italic,
            "bold-italic" => BoldItalic,
            "script" => Script,
            "bold-script" => BoldScript,
            "fraktur" => Fraktur,
            "double-struck" => DoubleStruck,
            "bold-fraktur" => BoldFraktur,
            "sans-serif" => SansSerif,
            "bold-sans-serif" => SansSerifBold,
            "sans-serif-italic" => SansSerifItalic,
            "sans-serif-bold-italic" => SansSerifBoldItalic,
            "monospace" => Monospace,
            _ => return None,
        })
    }

    pub(crate) fn bold(self) -> Self {
        match self {
            Italic => BoldItalic,
            Script => BoldScript,
            Fraktur => BoldFraktur,
            SansSerif => SansSerifBold,
            SansSerifItalic => SansSerifBoldItalic,
            other => other,
        }
    }

    /// The alphabet for digits, which have no italic form.
    fn upright(self) -> Self {
        match self {
            BoldItalic => Bold,
            SansSerifItalic => SansSerif,
            SansSerifBoldItalic => SansSerifBold,
            other => other,
        }
    }

    pub(crate) fn apply(self, ch: char) -> char {
        if let Some((_, _, styled)) = IRREGULAR
            .iter()
            .find(|(alphabet, plain, _)| *alphabet == self && *plain == ch)
        {
            return *styled;
        }
        let code = if let Some(letter) = letter_index(ch) {
            index_in(&LATIN, self).map(|row| LATIN_START + row * 52 + letter)
        } else if let Some(digit) = ch.to_digit(10) {
            index_in(&DIGITS, self.upright()).map(|row| DIGIT_START + row * 10 + digit)
        } else {
            index_in(&GREEK, self)
                .zip(greek_index(ch))
                .map(|(row, letter)| GREEK_START + row * 58 + letter)
        };
        code.and_then(char::from_u32).unwrap_or(ch)
    }
}

pub(crate) fn resolve(ch: char) -> Option<(Alphabet, char)> {
    if let Some((alphabet, plain, _)) = IRREGULAR.iter().find(|(_, _, styled)| *styled == ch) {
        return Some((*alphabet, *plain));
    }
    let code = u32::from(ch);
    match code {
        LATIN_START..0x1D6A4 => {
            let index = code - LATIN_START;
            let first = if index % 52 < 26 { 'A' } else { 'a' };
            let plain = char::from_u32(u32::from(first) + index % 26)?;
            Some((*LATIN.get(row(index, 52))?, plain))
        }
        GREEK_START..0x1D7CA => {
            let index = code - GREEK_START;
            let plain = GREEK_ORDER.chars().nth(row(index % 58, 1))?;
            Some((*GREEK.get(row(index, 58))?, plain))
        }
        DIGIT_START..=0x1D7FF => {
            let index = code - DIGIT_START;
            Some((
                *DIGITS.get(row(index, 10))?,
                char::from_digit(index % 10, 10)?,
            ))
        }
        _ => None,
    }
}

fn row(index: u32, size: u32) -> usize {
    (index / size) as usize
}

fn index_in(rows: &[Alphabet], alphabet: Alphabet) -> Option<u32> {
    (0..)
        .zip(rows)
        .find(|(_, row)| **row == alphabet)
        .map(|(index, _)| index)
}

fn letter_index(ch: char) -> Option<u32> {
    match ch {
        'A'..='Z' => Some(u32::from(ch) - u32::from('A')),
        'a'..='z' => Some(u32::from(ch) - u32::from('a') + 26),
        _ => None,
    }
}

fn greek_index(ch: char) -> Option<u32> {
    (0..)
        .zip(GREEK_ORDER.chars())
        .find(|(_, greek)| *greek == ch)
        .map(|(index, _)| index)
}
