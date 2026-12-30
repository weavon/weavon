//! Number formats (`w:numFmt`, `w:pgNumType w:fmt` and the `\*` switches of fields).

use std::fmt::Write;

/// How a number is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberFormat {
    /// `1, 2, 3`
    #[default]
    Decimal,
    /// `01, 02, … 10, 11`
    DecimalZero,
    /// `a, b, … z, aa, bb`
    LowerLetter,
    /// `A, B, … Z, AA, BB`
    UpperLetter,
    /// `i, ii, iii`
    LowerRoman,
    /// `I, II, III`
    UpperRoman,
    /// `1st, 2nd, 3rd`
    Ordinal,
    /// `One, Two, Three`
    CardinalText,
    /// `First, Second, Third`
    OrdinalText,
    /// `- 1 -`
    NumberInDash,
    /// `*, †, ‡, §, **`
    Chicago,
    /// `1, … 9, A, B`
    Hex,
    /// A fixed character that the level text holds. The number is not written.
    Bullet,
    /// Nothing.
    None,
}

impl NumberFormat {
    /// The format of a value of `w:numFmt` or `w:fmt`. `None` for a format that this crate does
    /// not write; Word shows the decimal number for many of these.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "decimal" => Self::Decimal,
            "decimalZero" => Self::DecimalZero,
            "lowerLetter" => Self::LowerLetter,
            "upperLetter" => Self::UpperLetter,
            "lowerRoman" => Self::LowerRoman,
            "upperRoman" => Self::UpperRoman,
            "ordinal" => Self::Ordinal,
            "cardinalText" => Self::CardinalText,
            "ordinalText" => Self::OrdinalText,
            "numberInDash" => Self::NumberInDash,
            "chicago" => Self::Chicago,
            "hex" => Self::Hex,
            "bullet" => Self::Bullet,
            "none" => Self::None,
            _ => return None,
        })
    }

    /// Adds `number` to `out`. Letters, Roman numbers and marks have no zero and no negative
    /// numbers, and Word writes nothing for these.
    pub fn write(self, number: i64, out: &mut String) {
        match self {
            Self::Decimal => push(out, format_args!("{number}")),
            Self::DecimalZero => push(out, format_args!("{number:02}")),
            Self::LowerLetter => letters(number, b'a', out),
            Self::UpperLetter => letters(number, b'A', out),
            Self::LowerRoman => roman(number, false, out),
            Self::UpperRoman => roman(number, true, out),
            Self::Ordinal => push(out, format_args!("{number}{}", ordinal_suffix(number))),
            Self::CardinalText => sentence(&cardinal(number), out),
            Self::OrdinalText => sentence(&ordinal(number), out),
            Self::NumberInDash => push(out, format_args!("- {number} -")),
            Self::Chicago => marks(number, out),
            Self::Hex => push(out, format_args!("{number:X}")),
            Self::Bullet | Self::None => {}
        }
    }

    /// `number` in this format.
    #[must_use]
    pub fn format(self, number: i64) -> String {
        let mut out = String::new();
        self.write(number, &mut out);
        out
    }
}

/// Adds formatted text. A `String` takes every write.
fn push(out: &mut String, text: std::fmt::Arguments<'_>) {
    let _ = out.write_fmt(text);
}

/// One letter, repeated once more after each 26 numbers. Word starts again at `a` after 780.
fn letters(number: i64, first: u8, out: &mut String) {
    let Some(index) = usize::try_from(number).ok().and_then(|n| n.checked_sub(1)) else {
        return;
    };
    let index = index % 780;
    let letter = first + u8::try_from(index % 26).unwrap_or_default();
    out.extend(std::iter::repeat_n(char::from(letter), index / 26 + 1));
}

const ROMAN: [(i64, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

/// Word counts Roman numbers up to 32,767. A larger number gives nothing.
fn roman(number: i64, upper: bool, out: &mut String) {
    if number > i64::from(i16::MAX) {
        return;
    }
    let mut rest = number;
    for (value, digits) in ROMAN {
        while rest >= value {
            if upper {
                out.push_str(digits);
            } else {
                out.push_str(&digits.to_ascii_lowercase());
            }
            rest -= value;
        }
    }
}

fn marks(number: i64, out: &mut String) {
    let Some(index) = usize::try_from(number).ok().and_then(|n| n.checked_sub(1)) else {
        return;
    };
    let mark = ['*', '†', '‡', '§'].get(index % 4).copied().unwrap_or('*');
    out.extend(std::iter::repeat_n(mark, (index / 4).min(63) + 1));
}

pub(crate) fn ordinal_suffix(number: i64) -> &'static str {
    let number = number.unsigned_abs();
    match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}

const UNITS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "ten", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn word(list: &[&'static str], index: i64) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|index| list.get(index))
        .copied()
        .unwrap_or_default()
}

/// The number in English words, `one hundred twenty-three`. Word writes numbers up to 999,999.
pub(crate) fn cardinal(number: i64) -> String {
    match number {
        ..0 | 1_000_000.. => number.to_string(),
        0..20 => word(&UNITS, number).to_owned(),
        20..100 if number % 10 == 0 => word(&TENS, number / 10).to_owned(),
        20..100 => format!("{}-{}", word(&TENS, number / 10), word(&UNITS, number % 10)),
        100..1000 => joined(&cardinal(number / 100), "hundred", number % 100, cardinal),
        _ => joined(
            &cardinal(number / 1000),
            "thousand",
            number % 1000,
            cardinal,
        ),
    }
}

/// The number as an English ordinal, `one hundred twenty-third`.
pub(crate) fn ordinal(number: i64) -> String {
    match number {
        ..0 | 1_000_000.. => format!("{number}{}", ordinal_suffix(number)),
        0..20 => match number {
            1 => "first".to_owned(),
            2 => "second".to_owned(),
            3 => "third".to_owned(),
            5 => "fifth".to_owned(),
            8 => "eighth".to_owned(),
            9 => "ninth".to_owned(),
            12 => "twelfth".to_owned(),
            _ => format!("{}th", word(&UNITS, number)),
        },
        20..100 if number % 10 == 0 => {
            format!("{}ieth", word(&TENS, number / 10).trim_end_matches('y'))
        }
        20..100 => format!("{}-{}", word(&TENS, number / 10), ordinal(number % 10)),
        100..1000 if number % 100 == 0 => format!("{} hundredth", cardinal(number / 100)),
        100..1000 => joined(&cardinal(number / 100), "hundred", number % 100, ordinal),
        _ if number % 1000 == 0 => format!("{} thousandth", cardinal(number / 1000)),
        _ => joined(&cardinal(number / 1000), "thousand", number % 1000, ordinal),
    }
}

fn joined(count: &str, scale: &str, rest: i64, write: fn(i64) -> String) -> String {
    if rest == 0 {
        format!("{count} {scale}")
    } else {
        format!("{count} {scale} {}", write(rest))
    }
}

/// Adds `text` with a capital first letter.
fn sentence(text: &str, out: &mut String) {
    let mut letters = text.chars();
    out.extend(letters.next().map(|first| first.to_ascii_uppercase()));
    out.push_str(letters.as_str());
}
