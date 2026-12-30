//! Reading of printed numbers.

use crate::fixed::Fixed;
use crate::unit::{CURRENCY_SIGNS, Currency};

const MAX_DIGITS: usize = 30;
const MAX_DECIMALS: usize = 20;

const DASHES: &[&str] = &["-", "–", "—", "−", "--"];
const MISSING_MARKS: &[&str] = &[
    "-", "–", "—", "−", "--", "---", "...", "…", "na", "n/a", "n.a.", "n.a", "nm", "n.m.", "nil",
    "(d)", "(s)", "(x)", "(z)", "(na)", "*", "**", "…", ":",
];

/// Scale words and letters. A longer word comes before a word that it ends with.
const SCALE_SUFFIXES: &[(&str, i32)] = &[
    ("thousand", 3),
    ("million", 6),
    ("billion", 9),
    ("trillion", 12),
    ("mn", 6),
    ("bn", 9),
    ("tn", 12),
    ("K", 3),
    ("k", 3),
    ("M", 6),
    ("m", 6),
    ("B", 9),
    ("T", 12),
];

const POINT_SUFFIXES: &[(&str, Mark)] = &[
    ("percentage points", Mark::PercentagePoints),
    ("percentage point", Mark::PercentagePoints),
    ("basis points", Mark::BasisPoints),
    ("basis point", Mark::BasisPoints),
    ("percent", Mark::Percent),
    ("ppts", Mark::PercentagePoints),
    ("ppt", Mark::PercentagePoints),
    ("bps", Mark::BasisPoints),
    ("bp", Mark::BasisPoints),
    ("pp", Mark::PercentagePoints),
    ("%", Mark::Percent),
    ("x", Mark::Multiple),
    ("×", Mark::Multiple),
];

/// The unit sign printed with a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A currency sign or code.
    Currency(Currency),
    /// `%` or `percent`.
    Percent,
    /// `pp` or `percentage points`.
    PercentagePoints,
    /// `bps` or `basis points`.
    BasisPoints,
    /// `x`, as in `1.4x`.
    Multiple,
}

/// How a document prints the sign of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignConvention {
    /// `-5` or an unsigned positive number.
    ExplicitSign,
    /// `(5)` for minus five.
    AccountingParens,
    /// An unsigned number that its label subtracts.
    UnsignedContra,
    /// `5 CR` or `5 DR`.
    DebitCreditSuffix,
}

/// A number as the document prints it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Printed {
    /// The value, with the scale word of the number itself applied.
    pub(crate) value: Fixed,
    /// Printed digits after the decimal sign.
    pub(crate) decimals: u32,
    /// The power of ten of a scale word next to the number.
    pub(crate) own_scale: Option<i32>,
    /// The unit sign.
    pub(crate) mark: Option<Mark>,
    /// How the sign is printed.
    pub(crate) sign: SignConvention,
    /// Whether the number has a thousands separator.
    pub(crate) grouped: bool,
}

/// The content of one table cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CellValue {
    /// Nothing is printed.
    Blank,
    /// A mark for a value that is not available, such as `–` or `(D)`.
    Missing,
    /// A dash, which stands for zero in some tables and for a missing number in
    /// others.
    Dash,
    /// Text, or more than one number.
    Opaque,
    /// One number.
    Number(Printed),
}

impl CellValue {
    /// The number, when the cell holds exactly one.
    pub(crate) fn number(self) -> Option<Printed> {
        match self {
            CellValue::Number(printed) => Some(printed),
            _ => None,
        }
    }
}

/// Which character separates the decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberStyle {
    /// `1,234.5`.
    Point,
    /// `1.234,5`.
    Comma,
}

/// Finds the number style of a column. Returns `None` when the cells
/// contradict each other, and `fallback` when no cell decides.
pub(crate) fn detect_style<'a>(
    cells: impl IntoIterator<Item = &'a str>,
    fallback: NumberStyle,
) -> Option<NumberStyle> {
    let (mut point, mut comma) = (false, false);
    for cell in cells {
        let as_point = parse_cell(cell, NumberStyle::Point).number().is_some();
        let as_comma = parse_cell(cell, NumberStyle::Comma).number().is_some();
        point |= as_point && !as_comma;
        comma |= as_comma && !as_point;
    }
    match (point, comma) {
        (true, true) => None,
        (true, false) => Some(NumberStyle::Point),
        (false, true) => Some(NumberStyle::Comma),
        (false, false) => Some(fallback),
    }
}

/// Returns `true` when `candidate` parses under the same decimal style as
/// `original` and its scaled value equals `expected`.
#[must_use]
pub fn parses_to(original: &str, candidate: &str, header_scale: i32, expected: Fixed) -> bool {
    let style = if parse_cell(original, NumberStyle::Point).number().is_some() {
        NumberStyle::Point
    } else if parse_cell(original, NumberStyle::Comma).number().is_some() {
        NumberStyle::Comma
    } else {
        return false;
    };
    let Some(printed) = parse_cell(candidate, style).number() else {
        return false;
    };
    let scaled = match printed.own_scale {
        Some(_) => Some(printed.value),
        None => printed.value.scaled(header_scale),
    };
    scaled == Some(expected)
}

/// Reads one cell. A cell with two numbers is [`CellValue::Opaque`].
pub(crate) fn parse_cell(text: &str, style: NumberStyle) -> CellValue {
    let text = text.trim().trim_end_matches(is_note_sign).trim_end();
    if text.is_empty() {
        return CellValue::Blank;
    }
    if DASHES.contains(&text) {
        return CellValue::Dash;
    }
    if MISSING_MARKS.contains(&text.to_lowercase().as_str()) {
        return CellValue::Missing;
    }
    Affixes::peel(text)
        .and_then(|affixes| affixes.finish(style))
        .map_or(CellValue::Opaque, CellValue::Number)
}

fn is_note_sign(c: char) -> bool {
    matches!(
        c,
        '†' | '‡' | '§' | '¹' | '²' | '³' | '⁰' | '⁴'..='⁹' | 'ᵖ' | 'ʳ'
    )
}

struct Affixes<'a> {
    digits: &'a str,
    minus: bool,
    parens: bool,
    credit: Option<bool>,
    mark: Option<Mark>,
    scale: Option<i32>,
}

impl<'a> Affixes<'a> {
    fn peel(text: &'a str) -> Option<Self> {
        let mut found = Self {
            digits: text,
            minus: false,
            parens: false,
            credit: None,
            mark: None,
            scale: None,
        };
        let mut plus = false;
        let mut open = false;
        let mut closed = false;
        loop {
            let rest = found.digits.trim();
            found.digits = rest;
            if let Some(inner) = rest.strip_prefix('(').filter(|_| !open) {
                (found.digits, open) = (inner, true);
            } else if let Some(inner) = rest.strip_suffix(')').filter(|_| !closed) {
                (found.digits, closed) = (inner, true);
            } else if let Some(inner) = rest.strip_prefix(['-', '−', '–']).filter(|_| !found.minus)
            {
                (found.digits, found.minus) = (inner, true);
            } else if let Some(inner) = rest.strip_prefix('+').filter(|_| !plus) {
                plus = true;
                found.digits = inner;
            } else if let Some((inner, currency)) = strip_currency(rest) {
                found.set_mark(Mark::Currency(currency))?;
                found.digits = inner;
            } else if let Some((inner, mark)) = strip_suffix(rest, POINT_SUFFIXES) {
                found.set_mark(mark)?;
                found.digits = inner;
            } else if let Some((inner, scale)) = strip_suffix(rest, SCALE_SUFFIXES) {
                if found.scale.replace(scale).is_some() {
                    return None;
                }
                found.digits = inner;
            } else if let Some((inner, credit)) = strip_suffix(
                rest,
                &[("CR", true), ("DR", false), ("Cr", true), ("Dr", false)],
            ) {
                (found.digits, found.credit) = (inner, Some(credit));
            } else if let Some(inner) = rest.strip_suffix(['p', 'r', 'e', '*']) {
                found.digits = inner;
            } else if let Some(inner) = rest.strip_suffix(['-', '−']).filter(|_| !found.minus) {
                (found.digits, found.minus) = (inner, true);
            } else {
                break;
            }
        }
        found.parens = open;
        let signs = [plus, found.minus, found.parens, found.credit.is_some()];
        (open == closed && signs.into_iter().filter(|sign| *sign).count() <= 1).then_some(found)
    }

    fn set_mark(&mut self, mark: Mark) -> Option<()> {
        self.mark.replace(mark).is_none().then_some(())
    }

    fn finish(self, style: NumberStyle) -> Option<Printed> {
        let (magnitude, decimals, grouped) = parse_digits(self.digits, style)?;
        let negative = self.minus || self.parens || self.credit == Some(true);
        let units = if negative { -magnitude } else { magnitude };
        let exponent = self.scale.unwrap_or(0) - i32::try_from(decimals).ok()?;
        Some(Printed {
            value: Fixed::new(units, exponent),
            decimals,
            own_scale: self.scale,
            mark: self.mark,
            sign: if self.credit.is_some() {
                SignConvention::DebitCreditSuffix
            } else if self.parens {
                SignConvention::AccountingParens
            } else {
                SignConvention::ExplicitSign
            },
            grouped,
        })
    }
}

fn strip_currency(text: &str) -> Option<(&str, Currency)> {
    CURRENCY_SIGNS.iter().find_map(|(sign, currency)| {
        let inner = text
            .strip_prefix(sign)
            .or_else(|| text.strip_suffix(sign))?;
        Some((inner, *currency))
    })
}

fn strip_suffix<'a, T: Copy>(text: &'a str, suffixes: &[(&str, T)]) -> Option<(&'a str, T)> {
    suffixes.iter().find_map(|(suffix, value)| {
        let inner = text.strip_suffix(suffix)?.trim_end();
        inner
            .ends_with(|c: char| c.is_ascii_digit() || c == ')')
            .then_some((inner, *value))
    })
}

fn parse_digits(text: &str, style: NumberStyle) -> Option<(i128, u32, bool)> {
    let (group_sign, decimal_sign) = match style {
        NumberStyle::Point => (',', '.'),
        NumberStyle::Comma => ('.', ','),
    };
    let (whole, decimals) = match text.split_once(decimal_sign) {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (text, ""),
    };
    let is_group_sign =
        |c: char| c == group_sign || matches!(c, '\'' | '\u{a0}' | '\u{202f}' | '\u{2009}');
    let mut groups = whole.split(is_group_sign);
    let first = groups.next()?;
    let mut digits = first.to_owned();
    let mut grouped = false;
    for group in groups {
        if group.len() != 3 || !(1..=3).contains(&first.len()) {
            return None;
        }
        digits.push_str(group);
        grouped = true;
    }
    let has_code_zero = digits.len() > 1 && digits.starts_with('0');
    digits.push_str(decimals);
    let valid = !digits.is_empty()
        && digits.len() <= MAX_DIGITS
        && decimals.len() <= MAX_DECIMALS
        && !has_code_zero
        && digits.bytes().all(|byte| byte.is_ascii_digit());
    if !valid {
        return None;
    }
    Some((
        digits.parse().ok()?,
        u32::try_from(decimals.len()).ok()?,
        grouped,
    ))
}
