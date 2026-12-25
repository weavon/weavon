//! The text that a cell shows for a number format code (ECMA-376 18.8.30 and
//! 18.8.31).

use std::ops::Range;

use crate::gather::Gather as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::civil_date;
use weavon_data::{parse_f64, parse_usize, push_u64, push_u64_padded};

/// The largest length of a format code in Excel.
const MAX_CODE: usize = 255;
/// The day after 9999-12-31, the last date of Excel.
const END_OF_DATES: f64 = 2_958_466.0;
const DAYS_1904: i64 = 1462;
const NO_DATE: &str = "########";
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The code of a built-in format in the language en-US.
pub(super) fn builtin(id: usize) -> Option<&'static str> {
    Some(match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "$#,##0_);($#,##0)",
        6 => "$#,##0_);[Red]($#,##0)",
        7 => "$#,##0.00_);($#,##0.00)",
        8 => "$#,##0.00_);[Red]($#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 | 27..=36 | 50..=58 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)",
        42 => "_($* #,##0_);_($* (#,##0);_($* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)",
        44 => "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Token<'a> {
    Text(&'a str),
    /// One of `0`, `#`, `?`, `.`, `,`, `%` and `/`.
    Mark(char),
    /// `E+` or `E-`.
    Exponent {
        plus: bool,
    },
    General,
    /// `@`, the text of the cell.
    Cell,
    /// The letters of a date or a time, for example `mmm`.
    Date(char, usize),
    /// The letters of an elapsed time, for example `[hh]`.
    Elapsed(char, usize),
    HalfDay(&'a str),
}

impl Token<'_> {
    fn is_digit(&self) -> bool {
        matches!(self, Self::Mark('0' | '#' | '?'))
    }
}

/// One of the parts of a code that `;` separates.
#[derive(Default)]
struct Section<'a> {
    tokens: Vec<Token<'a>>,
    condition: Option<(&'a str, f64)>,
    color: Option<usize>,
}

impl<'a> Section<'a> {
    fn accepts(&self, value: f64) -> bool {
        self.condition
            .is_none_or(|(operator, limit)| match operator {
                "<" => value < limit,
                "<=" => value <= limit,
                ">" => value > limit,
                ">=" => value >= limit,
                "<>" => value != limit,
                _ => value == limit,
            })
    }

    /// The section is for negative numbers, so it shows no minus sign.
    fn only_negative(&self) -> bool {
        self.condition.is_some_and(|(operator, limit)| {
            operator == "<" && limit <= 0.0 || operator == "<=" && limit < 0.0
        })
    }

    fn bracket(&mut self, inner: &'a str) {
        let lower = inner.to_ascii_lowercase();
        let first = lower.chars().next().unwrap_or(' ');
        let color = weavon_ast::match_name! { lower.as_str(),
            "black" => Some(8),
            "white" => Some(9),
            "red" => Some(10),
            "green" => Some(11),
            "blue" => Some(12),
            "yellow" => Some(13),
            "magenta" => Some(14),
            "cyan" => Some(15),
            _ => lower
                .strip_prefix("color")
                .and_then(|n| parse_usize(n.trim()))
                .filter(|n| (1..=56).contains(n))
                .map(|n| n + 7),
        };
        if color.is_some() {
            self.color = color;
        } else if let Some(currency) = inner.strip_prefix('$') {
            let symbol = currency.split('-').next().unwrap_or_default();
            self.tokens.push(Token::Text(symbol));
        } else if matches!(first, 'h' | 'm' | 's') && lower.chars().all(|c| c == first) {
            self.tokens.push(Token::Elapsed(first, inner.len()));
        } else if matches!(first, '<' | '>' | '=') {
            let split = inner.trim_start_matches(['<', '>', '=']);
            let operator = inner.strip_suffix(split).unwrap_or_default();
            self.condition = parse_f64(split.trim()).map(|limit| (operator, limit));
        }
    }
}

fn sections(code: &str) -> Vec<Section<'_>> {
    let mut all = Vec::new();
    let mut section = Section::default();
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        let lower = c.to_ascii_lowercase();
        let after = rest.at(c.len_utf8()..);
        let starts = |word: &str| {
            rest.get(..word.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(word))
        };
        let one = rest.at(..c.len_utf8());
        let mut len = one.len();
        let token = match c {
            ';' => {
                all.push(std::mem::take(&mut section));
                rest = after;
                continue;
            }
            '"' => {
                let text = after.split('"').next().unwrap_or_default();
                len = (text.len() + 2).min(rest.len());
                Token::Text(text)
            }
            '\\' | '_' | '*' => {
                let next = after.chars().next().map_or(0, char::len_utf8);
                len += next;
                match c {
                    '\\' => Token::Text(after.at(..next)),
                    '_' => Token::Text(" "),
                    _ => Token::Text(""),
                }
            }
            '[' if after.contains(']') => {
                let inner = after.split(']').next().unwrap_or_default();
                section.bracket(inner);
                rest = after.at(inner.len() + 1..);
                continue;
            }
            '0' | '#' | '?' | '.' | ',' | '%' | '/' => Token::Mark(c),
            '@' => Token::Cell,
            'E' | 'e' if after.starts_with(['+', '-']) => {
                len = 2;
                Token::Exponent {
                    plus: after.starts_with('+'),
                }
            }
            _ if starts("general") => {
                len = "general".len();
                Token::General
            }
            _ if starts("am/pm") || starts("a/p") => {
                len = if starts("am/pm") { 5 } else { 3 };
                Token::HalfDay(rest.at(..len))
            }
            _ if matches!(lower, 'y' | 'm' | 'd' | 'h' | 's') => {
                len = rest.len()
                    - rest
                        .trim_start_matches([lower, lower.to_ascii_uppercase()])
                        .len();
                Token::Date(lower, len)
            }
            _ => Token::Text(one),
        };
        section.tokens.push(token);
        rest = rest.at(len..);
    }
    all.push(section);
    all
}

/// The text of a cell, and the index of the colour of the format in the
/// palette of the workbook.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Shown {
    pub(super) text: String,
    pub(super) color: Option<usize>,
}

/// The text of a number, a date or a time. `code` is `None` for the general
/// format.
pub(super) fn number(code: Option<&str>, value: f64, date1904: bool) -> Shown {
    let code = code.filter(|code| !code.is_empty() && code.len() <= MAX_CODE);
    let mut all = sections(code.unwrap_or("General"));
    all.truncate(3);
    let count = all.len();
    let conditional = all.iter().any(|section| section.condition.is_some());
    let chosen = if conditional {
        all.iter()
            .position(|section| section.accepts(value))
            .unwrap_or(count - 1)
    } else if value < 0.0 && count > 1 {
        1
    } else if value == 0.0 && count > 2 {
        2
    } else {
        0
    };
    let section = all.swap_remove(chosen);
    let tokens = section.tokens.as_slice();
    let signed = if conditional {
        !section.only_negative()
    } else {
        chosen == 0
    };
    let is_date = tokens.iter().any(|token| {
        matches!(
            token,
            Token::Date(..) | Token::Elapsed(..) | Token::HalfDay(_)
        )
    });
    let text = if is_date {
        date(tokens, value, date1904)
    } else {
        let mut out = String::new();
        if value < 0.0 && signed && !tokens.is_empty() {
            out.push('-');
        }
        if let Some(slash) = slash(tokens) {
            fraction(&mut out, tokens, slash, value.abs());
        } else {
            decimal(&mut out, tokens, value.abs());
        }
        out
    };
    Shown {
        text,
        color: section.color,
    }
}

/// The text of a text cell. The fourth part of a code applies to text, or the
/// last part when it has an `@`.
pub(super) fn text(code: Option<&str>, value: &str) -> Option<Shown> {
    let mut all = sections(code.filter(|code| code.len() <= MAX_CODE)?);
    let last = all.pop()?;
    if all.len() != 3 && !last.tokens.contains(&Token::Cell) {
        return None;
    }
    let mut out = String::new();
    for token in last.tokens {
        match token {
            Token::Cell => out.push_str(value),
            Token::Text(text) => out.push_str(text),
            _ => {}
        }
    }
    Some(Shown {
        text: out,
        color: last.color,
    })
}

/// The 15 significant decimal digits that Excel keeps of a number. The value
/// is `0.DIGITS` times ten to the power `point`.
struct Digits {
    digits: Vec<u8>,
    point: i32,
}

impl Digits {
    fn new(value: f64) -> Self {
        let text = format!("{value:.14e}");
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let mut new = Self {
            digits: mantissa
                .bytes()
                .filter(u8::is_ascii_digit)
                .map(|digit| digit - b'0')
                .gather(),
            point: weavon_data::parse_i32(exponent).unwrap_or(0) + 1,
        };
        new.trim();
        new
    }

    fn trim(&mut self) {
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.point = 0;
        }
    }

    fn round_half_up(&mut self, decimals: usize) {
        let keep = self.point.saturating_add(decimals as i32);
        let up = usize::try_from(keep)
            .ok()
            .and_then(|keep| self.digits.get(keep))
            .is_some_and(|digit| *digit >= 5);
        self.digits.truncate(keep.max(0) as usize);
        if up {
            while self.digits.last() == Some(&9) {
                self.digits.pop();
            }
            match self.digits.last_mut() {
                Some(digit) => *digit += 1,
                None => {
                    self.digits.push(1);
                    self.point += 1;
                }
            }
        }
        self.trim();
    }

    fn at(&self, place: i32) -> char {
        let index = usize::try_from(self.point - 1 - place).ok();
        let digit = index.and_then(|index| self.digits.get(index));
        char::from(b'0' + digit.copied().unwrap_or(0))
    }

    /// The number of digits after the decimal point. It is negative when the
    /// number ends in zeros before the point.
    fn decimals(&self) -> i32 {
        self.digits.len() as i32 - self.point
    }
}

/// A number in the general format, in the 11 characters of Excel.
fn general(out: &mut String, value: f64) {
    let mut digits = Digits::new(value);
    let code = if value != 0.0 && !(1e-4..1e11).contains(&value) {
        "0.#####E+00"
    } else {
        digits.round_half_up((10 - digits.point.max(1)).max(0) as usize);
        "0.#########"
    };
    let mut text = String::new();
    if let Some(section) = sections(code).first() {
        place(&mut text, &section.tokens, digits);
    }
    out.push_str(text.replace(".E", "E").trim_end_matches('.'));
}

fn decimal(out: &mut String, tokens: &[Token<'_>], value: f64) {
    if !tokens
        .iter()
        .any(|token| matches!(token, Token::General | Token::Cell))
    {
        return place(out, tokens, Digits::new(value));
    }
    for token in tokens {
        match token {
            Token::General | Token::Cell => general(out, value),
            Token::Text(text) => out.push_str(text),
            Token::Mark(mark) => out.push(*mark),
            _ => {}
        }
    }
}

fn place(out: &mut String, tokens: &[Token<'_>], mut digits: Digits) {
    let find = |wanted: fn(&Token<'_>) -> bool, end: usize| {
        tokens.iter().take(end).position(wanted).unwrap_or(end)
    };
    let end = find(
        |token| matches!(token, Token::Exponent { .. }),
        tokens.len(),
    );
    let point = find(|token| *token == Token::Mark('.'), end);
    let count = |range: Range<usize>| tokens.at(range).iter().filter(|t| t.is_digit()).count();
    let whole = count(0..point);
    let mut thousands = false;
    let mut shift = 0;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Mark('%') => shift += 2,
            Token::Mark(',') if at < point && count(at..point) > 0 => thousands = true,
            Token::Mark(',') if at < end => shift -= 3,
            _ => {}
        }
    }
    let mut exponent = 0;
    if !digits.digits.is_empty() {
        digits.point += shift;
        let step = whole.max(1) as i32;
        if end < tokens.len() {
            exponent = (digits.point - 1).div_euclid(step) * step;
            digits.point -= exponent;
        }
        digits.round_half_up(count(point..end));
        if end < tokens.len() && digits.point > step {
            exponent += step;
            digits.point -= step;
        }
    }
    let mut next = whole as i32;
    let mut top = digits.point.max(next);
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            Token::Text(text) => out.push_str(text),
            Token::Mark(mark @ ('0' | '#' | '?')) if at < end => {
                next -= 1;
                for place in (next..top.max(next + 1)).rev() {
                    let shown = if place < 0 {
                        -place <= digits.decimals()
                    } else {
                        place < digits.point
                    };
                    if shown || mark == '0' {
                        out.push(digits.at(place));
                        if thousands && place > 0 && place % 3 == 0 {
                            out.push(',');
                        }
                    } else if mark == '?' {
                        out.push(' ');
                    }
                }
                top = next;
            }
            Token::Mark('.') if at == point => {
                for place in (0..top).rev() {
                    out.push(digits.at(place));
                }
                top = 0;
                out.push('.');
            }
            Token::Exponent { plus } => {
                out.push('E');
                if exponent < 0 {
                    out.push('-');
                } else if plus {
                    out.push('+');
                }
                let width = count(at..tokens.len());
                push_u64_padded(out, u64::from(exponent.unsigned_abs()), width);
            }
            Token::Mark(mark @ ('.' | '%' | '/')) => out.push(mark),
            _ => {}
        }
    }
}

fn slash(tokens: &[Token<'_>]) -> Option<usize> {
    let before = tokens.windows(3).position(|three| {
        three.at(0).is_digit()
            && *three.at(1) == Token::Mark('/')
            && (three.at(2).is_digit() || fixed_digit(three.at(2)).is_some())
    })?;
    Some(before + 1)
}

fn fixed_digit(token: &Token<'_>) -> Option<u32> {
    match token {
        Token::Mark('0') => Some(0),
        Token::Text(text) => weavon_data::parse_u32(text).filter(|&n| n <= 255),
        _ => None,
    }
}

fn fraction(out: &mut String, tokens: &[Token<'_>], slash: usize, value: f64) {
    let run = |tokens: &mut dyn Iterator<Item = &Token<'_>>| {
        tokens.take_while(|token| token.is_digit()).count()
    };
    let start = slash - run(&mut tokens.at(..slash).iter().rev());
    let after = tokens.at(slash + 1..);
    let fixed = after
        .iter()
        .map_while(fixed_digit)
        .take(6)
        .fold((0, 0), |(n, len), digit| (n * 10 + digit, len + 1));
    let has_whole = tokens.at(..start).iter().any(Token::is_digit);
    let mut whole = if has_whole { value.floor() } else { 0.0 };
    let (mut top, bottom, width) = if fixed.0 > 0 {
        let bottom = f64::from(fixed.0);
        (((value - whole) * bottom).round(), bottom, fixed.1)
    } else {
        let width = run(&mut after.iter());
        let limit = [9.0, 99.0, 999.0].at(width.clamp(1, 3) - 1);
        let (top, bottom) = nearest_fraction(value - whole, *limit);
        (top, bottom, width)
    };
    if has_whole && top == bottom {
        whole += 1.0;
        top = 0.0;
    }
    let before = tokens.at(..start);
    if has_whole && whole == 0.0 && top == 0.0 && !before.contains(&Token::Mark('0')) {
        out.push('0');
    }
    place(out, before, Digits::new(whole));
    if has_whole && top == 0.0 {
        out.extend(std::iter::repeat_n(' ', slash - start + 1 + width));
    } else {
        place(out, tokens.at(start..slash), Digits::new(top));
        out.push('/');
        let from = out.len();
        push_u64(out, bottom as u64);
        out.extend(std::iter::repeat_n(
            ' ',
            (from + width).saturating_sub(out.len()),
        ));
    }
    place(out, after.at(width..), Digits::new(0.0));
}

/// The fraction with the smallest distance to `value` and a denominator up to
/// `limit`, from the continued fraction of `value`.
fn nearest_fraction(value: f64, limit: f64) -> (f64, f64) {
    let (mut before, mut last) = ((0.0, 1.0), (1.0, 0.0));
    let mut rest = value;
    loop {
        let whole = rest.floor();
        let next = (before.0 + whole * last.0, before.1 + whole * last.1);
        if next.1 > limit {
            break;
        }
        (before, last) = (last, next);
        if rest - whole < 1e-10 {
            return last;
        }
        rest = 1.0 / (rest - whole);
    }
    let steps = ((limit - before.1) / last.1).floor();
    let other = (before.0 + steps * last.0, before.1 + steps * last.1);
    let distance = |(top, bottom): (f64, f64)| (top / bottom - value).abs();
    if distance(other) < distance(last) {
        other
    } else {
        last
    }
}

fn date(tokens: &[Token<'_>], value: f64, date1904: bool) -> String {
    let start = if date1904 { DAYS_1904 } else { 0 };
    if value < 0.0 || value + start as f64 >= END_OF_DATES {
        return NO_DATE.to_owned();
    }
    let is_zero = |token: &&Token<'_>| **token == Token::Mark('0');
    let point = tokens
        .windows(2)
        .position(|two| *two.at(0) == Token::Mark('.') && is_zero(&two.at(1)))
        .unwrap_or(tokens.len());
    let decimals = tokens
        .iter()
        .skip(point + 1)
        .take(3)
        .take_while(is_zero)
        .count();
    let ticks = 10u64.pow(decimals as u32);
    let total = (value * 86_400.0 * ticks as f64).round() as u64;
    let seconds = total / ticks;
    let days = (seconds / 86_400) as i64 + start;
    let (year, month, day) = match days {
        0 => (1900, 1, 0),
        60 => (1900, 2, 29),
        1..60 => civil_date(days - 25_568),
        _ => civil_date(days - 25_569),
    };
    let month_name = *MONTHS.at(usize::from(month.clamp(1, 12)) - 1);
    let weekday = *WEEKDAYS.at((days + 6).rem_euclid(7) as usize);
    let hour = seconds / 3600 % 24;
    let half_days = tokens.iter().any(|t| matches!(t, Token::HalfDay(_)));
    let hour_shown = if half_days {
        (hour + 11) % 12 + 1
    } else {
        hour
    };
    let unit = |token: &Token<'_>| match token {
        Token::Date(unit, _) | Token::Elapsed(unit, _) => Some(*unit),
        _ => None,
    };
    let mut before = ' ';
    let mut out = String::new();
    for (at, token) in tokens.iter().enumerate() {
        let (number, width) = match *token {
            Token::Text(text) => {
                out.push_str(text);
                continue;
            }
            Token::HalfDay(text) => {
                let (am, pm) = text.split_once('/').unwrap_or_default();
                out.push_str(if hour < 12 { am } else { pm });
                continue;
            }
            Token::Mark(mark) => {
                if at <= point || at > point + decimals {
                    out.push(mark);
                }
                if at == point {
                    push_u64_padded(&mut out, total % ticks, decimals);
                }
                continue;
            }
            Token::Date('y', 1..=2) => (year as u64 % 100, 2),
            Token::Date('y', _) => (year as u64, 4),
            Token::Date('m', len)
                if len < 3
                    && (before == 'h'
                        || tokens.iter().skip(at + 1).find_map(unit) == Some('s')) =>
            {
                (seconds / 60 % 60, len)
            }
            Token::Date(kind @ ('m' | 'd'), len) if len > 2 => {
                let name = if kind == 'm' { month_name } else { weekday };
                out.push_str(match len {
                    3 => name.at(..3),
                    5 if kind == 'm' => name.at(..1),
                    _ => name,
                });
                (0, 0)
            }
            Token::Date('m', len) => (u64::from(month), len),
            Token::Date('d', len) => (u64::from(day), len),
            Token::Date('h', len) => (hour_shown, len.min(2)),
            Token::Date(_, len) => (seconds % 60, len.min(2)),
            Token::Elapsed('h', len) => (seconds / 3600, len),
            Token::Elapsed('m', len) => (seconds / 60, len),
            Token::Elapsed(_, len) => (seconds, len),
            Token::Exponent { .. } | Token::General | Token::Cell => continue,
        };
        if width > 0 {
            push_u64_padded(&mut out, number, width);
        }
        before = unit(token).unwrap_or(before);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(code: &str, value: f64) -> String {
        number(Some(code), value, false).text
    }

    #[test]
    fn the_general_format_uses_eleven_characters() {
        for (value, text) in [
            (0.0, "0"),
            (-12.5, "-12.5"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.333333333"),
            (12_345_678_901.0, "12345678901"),
            (1_234_567_890.6, "1234567891"),
            (123_456_789_012.0, "1.23457E+11"),
            (0.000_01, "1E-05"),
            (0.000_123_456_789, "0.000123457"),
            (9_999_999_999.9, "10000000000"),
        ] {
            assert_eq!(number(None, value, false).text, text, "{value}");
        }
    }

    #[test]
    fn the_examples_of_the_standard() {
        for (code, value, text) in [
            ("####.#", 1234.59, "1234.6"),
            ("#.000", 8.9, "8.900"),
            ("0.#", 0.631, "0.6"),
            ("#.0#", 12.0, "12.0"),
            ("#.0#", 1234.568, "1234.57"),
            ("???.???", 44.398, " 44.398"),
            ("???.???", 2.8, "  2.8  "),
            ("# ???/???", 5.25, "5   1/4  "),
            ("# ???/???", 5.3, "5   3/10 "),
            ("#,###", 12_000.0, "12,000"),
            ("#,", 12_000.0, "12"),
            ("0.0,,", 12_200_000.0, "12.2"),
            (
                "$0.00\" Surplus\";$-0.00\" Shortage\"",
                -125.74,
                "$-125.74 Shortage",
            ),
            ("$#,##0.00_);[Red]($#,##0.00)", 1234.5, "$1,234.50 "),
        ] {
            assert_eq!(shown(code, value), text, "{code}");
        }
    }

    #[test]
    fn numbers_with_percent_exponent_and_literals() {
        for (code, value, text) in [
            ("0%", 0.125, "13%"),
            ("0.00%", -0.0725, "-7.25%"),
            ("0.00E+00", 12_345.0, "1.23E+04"),
            ("##0.0E+0", 12_345.0, "12.3E+3"),
            ("##0.0E+0", 999_960.0, "1.0E+6"),
            ("0.00E+00", 0.0, "0.00E+00"),
            ("000-00-0000", 123_456_789.0, "123-45-6789"),
            ("000,000", 1234.0, "001,234"),
            (".00", 1.5, "1.50"),
            ("0.00", 1.005, "1.01"),
            ("0.00", 999.999, "1000.00"),
            ("#,##0", 1e15, "1,000,000,000,000,000"),
            ("# ?/16", 0.5, " 8/16"),
            ("# ?/?", 3.0, "3    "),
            ("# ?/?", 0.0, "0    "),
            ("?/?", 3.5, "7/2"),
            ("# ?/?", 0.999, "1    "),
            ("[$€-407] 0", 5.0, "€ 5"),
            ("0.0 \\k\\g", 2.0, "2.0 kg"),
            ("[<1]0.00;[>=100]0;0.0", 250.4, "250"),
            ("[<1]0.00;[>=100]0;0.0", 50.0, "50.0"),
            (";;;", 7.0, ""),
            ("@", 7.0, "7"),
            ("0 /", 7.0, "7 /"),
        ] {
            assert_eq!(shown(code, value), text, "{code} {value}");
        }
    }

    #[test]
    fn dates_and_times() {
        // 2024-02-05 13:04:09.5, a Monday.
        let at = 45_327.0 + (13.0 * 3600.0 + 4.0 * 60.0 + 9.5) / 86_400.0;
        for (code, value, text) in [
            ("m/d/yyyy", at, "2/5/2024"),
            ("yyyy\\-mm\\-dd", at, "2024-02-05"),
            ("[$-409]dddd, mmmm d, yyyy", at, "Monday, February 5, 2024"),
            ("ddd d-mmm-yy", at, "Mon 5-Feb-24"),
            ("mmmmm", at, "F"),
            ("h:mm AM/PM", at, "1:04 PM"),
            ("h AM/PM", 0.0, "12 AM"),
            ("hh:mm:ss.0", at, "13:04:09.5"),
            ("mm:ss", at, "04:10"),
            ("dd/mm/yyyy h:mm", at, "05/02/2024 13:04"),
            ("[h]:mm:ss", 1.5, "36:00:00"),
            ("[mm]:ss", 0.5, "720:00"),
            ("m/d/yyyy", 60.0, "2/29/1900"),
            ("m/d/yyyy", 1.0, "1/1/1900"),
            ("m/d/yyyy", 61.0, "3/1/1900"),
            ("m/d/yyyy", 2_958_465.0, "12/31/9999"),
            ("m/d/yyyy", 2_958_466.0, "########"),
            ("m/d/yyyy", -1.0, "########"),
        ] {
            assert_eq!(shown(code, value), text, "{code} {value}");
        }
        assert_eq!(number(Some("yyyy"), 0.0, true).text, "1904");
    }

    #[test]
    fn a_code_gives_a_colour_and_a_text_part() {
        let red = number(builtin(6), -1234.0, false);
        assert_eq!((red.text.as_str(), red.color), ("($1,234)", Some(10)));
        assert_eq!(number(Some("[Color 5]0"), 1.0, false).color, Some(12));
        let named = text(Some("0;-0;0;[Blue]\"Name: \"@"), "Ada").unwrap();
        assert_eq!((named.text.as_str(), named.color), ("Name: Ada", Some(12)));
        assert_eq!(text(Some("0.00"), "Ada"), None);
        assert_eq!(text(Some("@"), "Ada").unwrap().text, "Ada");
    }

    #[test]
    fn each_builtin_format_shows_each_number() {
        for id in 0..=60 {
            for value in [
                0.0,
                1.0,
                -1.0,
                0.5,
                1e300,
                -1e300,
                1e-300,
                f64::MAX,
                f64::MIN_POSITIVE,
            ] {
                number(builtin(id), value, false);
            }
        }
        for code in [
            "", ";", "[", "[]", "\"", "\\", "_", "*", "E+", "/", "0/0", "?/0", "%%%", ",,", ".",
            "é",
        ] {
            for value in [0.0, 1.5, -1e300] {
                number(Some(code), value, true);
                text(Some(code), "é");
            }
        }
    }
}
