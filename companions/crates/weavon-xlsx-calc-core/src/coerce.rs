use std::borrow::Cow;
use std::cmp::Ordering;

use crate::dates::parse_date_time;
use crate::value::{ExcelError, Value};
use crate::workbook::DateSystem;

/// Converts a value to a number, as an arithmetic operator does.
pub(crate) fn to_number(value: &Value, dates: DateSystem) -> Result<f64, ExcelError> {
    match value {
        Value::Empty => Ok(0.0),
        Value::Number(number) => Ok(*number),
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Text(text) => parse_number(text, dates).ok_or(ExcelError::Value),
        Value::Error(error) => Err(*error),
        Value::Array(_) => Err(ExcelError::Value),
    }
}

/// Converts a value to text, as `&` does.
pub(crate) fn to_text(value: &Value) -> Result<Cow<'_, str>, ExcelError> {
    match value {
        Value::Empty => Ok(Cow::Borrowed("")),
        Value::Number(number) => Ok(Cow::Owned(general(*number))),
        Value::Bool(flag) => Ok(Cow::Borrowed(if *flag { "TRUE" } else { "FALSE" })),
        Value::Text(text) => Ok(Cow::Borrowed(text)),
        Value::Error(error) => Err(*error),
        Value::Array(_) => Err(ExcelError::Value),
    }
}

/// Converts a value to a condition, as the first argument of `IF`.
pub(crate) fn to_bool(value: &Value) -> Result<bool, ExcelError> {
    match value {
        Value::Empty => Ok(false),
        Value::Number(number) => Ok(*number != 0.0),
        Value::Bool(flag) => Ok(*flag),
        Value::Text(text) => parse_bool(text).ok_or(ExcelError::Value),
        Value::Error(error) => Err(*error),
        Value::Array(_) => Err(ExcelError::Value),
    }
}

pub(crate) fn parse_bool(text: &str) -> Option<bool> {
    match text {
        _ if text.eq_ignore_ascii_case("TRUE") => Some(true),
        _ if text.eq_ignore_ascii_case("FALSE") => Some(false),
        _ => None,
    }
}

/// Reads a number as Excel does when a text stands where a number is necessary.
/// It accepts a currency sign, thousands separators, `%`, an accounting
/// negative in parentheses, an exponent, a date and a time.
pub(crate) fn parse_number(text: &str, dates: DateSystem) -> Option<f64> {
    parse_plain(text.trim_matches(' '), '.', ',').or_else(|| parse_date_time(text, dates))
}

/// Reads a number with the given decimal separator and group separator.
pub(crate) fn parse_plain(text: &str, decimal: char, group: char) -> Option<f64> {
    let mut rest = text;
    let mut negative = false;
    let mut scale = 1.0;
    if let Some(inner) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        negative = true;
        rest = inner.trim_matches(' ');
    }
    while let Some(inner) = rest.strip_suffix('%') {
        scale /= 100.0;
        rest = inner.trim_end_matches(' ');
    }
    let mut signed = false;
    let mut currency = false;
    loop {
        rest = match rest.chars().next()? {
            '-' | '+' if !signed => {
                signed = true;
                negative ^= rest.starts_with('-');
                rest.get(1..)?
            }
            symbol @ ('$' | '£' | '€') if !currency => {
                currency = true;
                rest.get(symbol.len_utf8()..)?
            }
            _ => break,
        }
        .trim_start_matches(' ');
    }
    let mut digits = String::with_capacity(rest.len());
    let mut has_digit = false;
    let mut after_point = false;
    let mut symbols = rest.char_indices();
    for (at, symbol) in symbols.by_ref() {
        if symbol.is_ascii_digit() {
            has_digit = true;
            digits.push(symbol);
        } else if symbol == decimal && !after_point {
            after_point = true;
            digits.push('.');
        } else if symbol == group && has_digit && !after_point {
        } else if matches!(symbol, 'e' | 'E') && has_digit {
            let exponent = rest.get(at + 1..)?;
            let unsigned = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            if unsigned.is_empty() || !unsigned.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.push('e');
            digits.push_str(exponent);
            break;
        } else {
            return None;
        }
    }
    if !has_digit {
        return None;
    }
    let number = digits.parse::<f64>().ok()? * scale;
    number
        .is_finite()
        .then_some(if negative { -number } else { number })
}

/// The 15 significant digits of a number that is not 0, with no zeros at the
/// end, and the power of ten of the first one.
pub(crate) fn significant(number: f64) -> (String, i32) {
    let text = format!("{:.14e}", number.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(|symbol| *symbol != '.').collect();
    let digits = digits.trim_end_matches('0').to_owned();
    (digits, exponent.parse().unwrap_or(0))
}

/// Rounds a number to the 15 significant digits that Excel shows.
pub(crate) fn round15(number: f64) -> f64 {
    format!("{number:.14e}").parse().unwrap_or(number)
}

/// Writes a number as Excel does when it joins it to a text.
pub(crate) fn general(number: f64) -> String {
    const MAX_PLAIN: i32 = 20;
    if number == 0.0 {
        return "0".to_owned();
    }
    let (digits, exponent) = significant(number);
    let count = digits.len() as i32;
    let sign = if number < 0.0 { "-" } else { "" };
    let zeros = |count: i32| "0".repeat(count.max(0) as usize);
    if exponent < 0 && 1 - exponent + count <= MAX_PLAIN {
        return format!("{sign}0.{}{digits}", zeros(-exponent - 1));
    }
    if (0..=MAX_PLAIN).contains(&exponent) {
        if count <= exponent + 1 {
            return format!("{sign}{digits}{}", zeros(exponent + 1 - count));
        }
        let (whole, fraction) = digits.split_at(exponent as usize + 1);
        return format!("{sign}{whole}.{fraction}");
    }
    let (first, rest) = digits.split_at(1);
    let point = if rest.is_empty() { "" } else { "." };
    let mark = if exponent < 0 { '-' } else { '+' };
    format!("{sign}{first}{point}{rest}E{mark}{:02}", exponent.abs())
}

/// Compares two numbers on the 15 digits that Excel keeps.
pub(crate) fn compare_numbers(a: f64, b: f64) -> Ordering {
    let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    let close = (a - b).abs() <= a.abs().max(b.abs()) * 1e-14;
    if order != Ordering::Equal && close && round15(a) == round15(b) {
        return Ordering::Equal;
    }
    order
}

/// Compares two texts with no regard to case.
pub(crate) fn compare_text(a: &str, b: &str) -> Ordering {
    let lower = |text: &str| -> Vec<char> { text.chars().flat_map(char::to_lowercase).collect() };
    if a.is_ascii() && b.is_ascii() {
        let folded =
            |text: &'_ str| -> Vec<u8> { text.bytes().map(|b| b.to_ascii_lowercase()).collect() };
        return folded(a).cmp(&folded(b));
    }
    lower(a).cmp(&lower(b))
}

pub(crate) fn same_text(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || (!(a.is_ascii() && b.is_ascii()) && compare_text(a, b) == Ordering::Equal)
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Empty | Value::Number(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Error(_) | Value::Array(_) => 3,
    }
}

/// Compares two values as `<` and `=` do. A number is less than each text, and
/// a text is less than `FALSE`. A blank takes the type of the other value.
pub(crate) fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => compare_numbers(*a, *b),
        (Value::Text(a), Value::Text(b)) => compare_text(a, b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Empty, Value::Empty) => Ordering::Equal,
        (Value::Empty, Value::Number(b)) => compare_numbers(0.0, *b),
        (Value::Empty, Value::Text(b)) => "".cmp(b.as_str()),
        (Value::Empty, Value::Bool(b)) => false.cmp(b),
        (_, Value::Empty) => compare(b, a).reverse(),
        _ => rank(a).cmp(&rank(b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_join_to_text_as_in_excel() {
        for (number, text) in [
            (0.0, "0"),
            (1.0 / 3.0, "0.333333333333333"),
            (-2.5, "-2.5"),
            (1e20, "100000000000000000000"),
            (1e21, "1E+21"),
            (0.000_012_345, "0.000012345"),
            (1.234_567_890_123_45e-5, "1.23456789012345E-05"),
            (1e-20, "1E-20"),
            (123_456.789, "123456.789"),
            (0.1 + 0.2, "0.3"),
        ] {
            assert_eq!(general(number), text);
        }
    }

    #[test]
    fn texts_that_look_like_numbers_convert() {
        let read = |text| parse_number(text, DateSystem::Excel1900);
        assert_eq!(read(" 12 "), Some(12.0));
        assert_eq!(read("1,234.5"), Some(1234.5));
        assert_eq!(read("(5)"), Some(-5.0));
        assert_eq!(read("-$3"), Some(-3.0));
        assert_eq!(read("£1,000"), Some(1000.0));
        assert_eq!(read("5%"), Some(0.05));
        assert_eq!(read("1.5E+3"), Some(1500.0));
        assert_eq!(read("2025-01-01"), Some(45_658.0));
        assert_eq!(read("1 Jan 2025"), Some(45_658.0));
        assert_eq!(read("1/2/2025 12:00"), Some(45_659.5));
        assert_eq!(read("6:00 PM"), Some(0.75));
        for text in [
            "",
            " ",
            "-",
            "abc",
            "1e",
            "1.2.3",
            "12a",
            "--1",
            "inf",
            "nan",
            "13/45/2020",
        ] {
            assert_eq!(read(text), None, "{text:?}");
        }
    }
}
