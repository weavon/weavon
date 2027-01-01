//! JSON values and decoding errors with the rules of the Haskell library `aeson`.
//!
//! `aeson` keeps the first of two equal keys in an object, gives the keys in
//! code point order, and reports a decoding error with a path such as
//! `$[0]['date-parts'][0]`.

use crate::gather::Gather as _;
use std::fmt;

use weavon_ast::SortColdFn as _;
use weavon_ast::json::{JsonKind, JsonValue};
use weavon_core::shared::{str_from, str_to};
use weavon_data::{concat_slices, concat2, concat4, push_hex};

/// A JSON value.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Number(Number),
    /// A string.
    String(String),
    /// An array.
    Array(Vec<Json>),
    /// An object (sorted by key). The first of two equal keys wins.
    Object(Vec<(String, Json)>),
}

/// A JSON number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Number {
    /// A number with no fraction and no exponent that fits in 64 bits.
    Int(i64),
    /// Each other number, with its exact decimal value (`Scientific`).
    Decimal(Decimal),
}

/// An exact decimal number: `0.DIGITS` times ten to the power `exponent`,
/// the form of `toDecimalDigits`. `digits` has no zero at its ends; it is
/// empty for zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decimal {
    negative: bool,
    digits: String,
    exponent: i64,
}

/// The largest exponent that a decimal keeps; a larger one saturates.
const MAX_EXPONENT: i64 = 1 << 62;

impl Decimal {
    /// Reads the text of a JSON number. The JSON parser has checked its syntax.
    fn parse(text: &str) -> Decimal {
        let (negative, text) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = match text.find(['e', 'E']) {
            Some(at) => (str_to(text, at), str_from(text, at + 1)),
            None => (text, "0"),
        };
        let exponent = exponent.strip_prefix('+').unwrap_or(exponent);
        let exponent = exponent
            .parse::<i64>()
            .unwrap_or(if exponent.starts_with('-') {
                -MAX_EXPONENT
            } else {
                MAX_EXPONENT
            })
            .clamp(-MAX_EXPONENT, MAX_EXPONENT);
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all: String = whole.chars().chain(fraction.chars()).collect();
        let leading = all.len() - all.trim_start_matches('0').len();
        let digits = all.trim_matches('0').to_owned();
        let point = i64::try_from(whole.len()).unwrap_or(MAX_EXPONENT)
            - i64::try_from(leading).unwrap_or(0);
        Decimal {
            negative: negative && !digits.is_empty(),
            exponent: if digits.is_empty() {
                0
            } else {
                exponent.saturating_add(point)
            },
            digits,
        }
    }

    /// The value as a 64-bit integer, or `None` when it has a fraction or
    /// does not fit (`toBoundedInteger`).
    fn to_i64(&self) -> Option<i64> {
        if self.digits.is_empty() {
            return Some(0);
        }
        let length = i64::try_from(self.digits.len()).ok()?;
        if self.exponent < length || self.exponent > 19 {
            return None;
        }
        let mut value: i128 = self.digits.parse().ok()?;
        for _ in length..self.exponent {
            value *= 10;
        }
        if self.negative {
            value = -value;
        }
        i64::try_from(value).ok()
    }

    /// The text of Haskell `show` of a `Scientific`.
    fn show(&self) -> String {
        let digits = if self.digits.is_empty() {
            "0"
        } else {
            &self.digits
        };
        let e = self.exponent;
        let mut out = String::from(if self.negative { "-" } else { "" });
        if !(0..=7).contains(&e) {
            let (first, rest) = digits.split_at(1);
            out.push_str(first);
            out.push('.');
            out.push_str(if rest.is_empty() { "0" } else { rest });
            out.push('e');
            out.push_str(&(e - 1).to_string());
        } else if e == 0 {
            out.push_str("0.");
            out.push_str(digits);
        } else {
            let e = usize::try_from(e).unwrap_or(0);
            let whole = digits.get(..e).unwrap_or(digits);
            out.push_str(whole);
            out.extend(std::iter::repeat_n('0', e.saturating_sub(digits.len())));
            out.push('.');
            let fraction = digits.get(e..).unwrap_or("");
            out.push_str(if fraction.is_empty() { "0" } else { fraction });
        }
        out
    }

    /// The value is exactly one.
    fn is_one(&self) -> bool {
        !self.negative && self.digits == "1" && self.exponent == 1
    }
}

impl Json {
    /// The name of the value type in an `aeson` error text.
    pub fn type_name(&self) -> &'static str {
        match self {
            Json::Null => "Null",
            Json::Bool(_) => "Boolean",
            Json::Number(_) => "Number",
            Json::String(_) => "String",
            Json::Array(_) => "Array",
            Json::Object(_) => "Object",
        }
    }
}

impl Number {
    /// The value as a Haskell `Int`, as `aeson` converts it: a whole number
    /// in the range of 64 bits.
    pub fn to_int(&self) -> Result<i64, DecodeError> {
        match self {
            Number::Int(value) => Ok(*value),
            Number::Decimal(decimal) => decimal.to_i64().ok_or_else(|| {
                DecodeError::new(concat2(
                    "parsing Int failed, value is either floating or will cause over or underflow ",
                    &decimal.show(),
                ))
            }),
        }
    }

    /// The value is exactly one (`asBool` reads it as true).
    pub fn is_one(&self) -> bool {
        match self {
            Number::Int(value) => *value == 1,
            Number::Decimal(decimal) => decimal.is_one(),
        }
    }
}

impl Json {
    /// Converts a parsed value to a tree. The parser limits the depth, so the
    /// recursion is as deep as that limit.
    pub fn from_value(value: JsonValue<'_>) -> Json {
        match value.kind() {
            JsonKind::Null => Json::Null,
            JsonKind::Bool(flag) => Json::Bool(flag),
            JsonKind::Number(text) => Json::Number(Number::parse(text)),
            JsonKind::String(text) => Json::String(text.to_owned()),
            JsonKind::Array => Json::Array(value.items().map(Json::from_value).gather()),
            JsonKind::Object => {
                let mut entries: Vec<(String, Json)> = value
                    .entries()
                    .map(|(key, item)| (key.to_owned(), Json::from_value(item)))
                    .collect();
                if entries.len() > 1 {
                    entries.sort_cold_fn(|a, b| a.0.cmp(&b.0));
                    entries.dedup_by(|b, a| b.0 == a.0);
                }
                Json::Object(entries)
            }
        }
    }
}

impl Number {
    /// Reads the text of a JSON number: a whole number without fraction and
    /// exponent that fits in 64 bits is an `Int`, each other number a `Decimal`.
    fn parse(text: &str) -> Number {
        match text.parse::<i64>() {
            Ok(value) => Number::Int(value),
            Err(_) => Number::Decimal(Decimal::parse(text)),
        }
    }
}

/// One step of a decoding path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Index(usize),
    Key(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DecodeErrorInner {
    /// The steps from the value to the root: the innermost step first.
    steps: Vec<Step>,
    message: String,
}

/// A decoding error: a message and the path of the value that has the error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(Box<DecodeErrorInner>);

impl DecodeError {
    /// An error at the current value.
    pub fn new(message: impl Into<String>) -> DecodeError {
        Self::new_string(message.into())
    }

    #[cold]
    #[inline(never)]
    fn new_string(message: String) -> DecodeError {
        DecodeError(Box::new(DecodeErrorInner {
            steps: Vec::new(),
            message,
        }))
    }

    /// The `aeson` error of a value with the wrong type, from a parser with a name.
    #[cold]
    #[inline(never)]
    pub fn mismatch_in(parser: &str, expected: &str, value: &Json) -> DecodeError {
        Self::mismatch_type(parser, expected, value.type_name())
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn mismatch_type(parser: &str, expected: &str, actual: &str) -> DecodeError {
        DecodeError::new_string(concat_slices(&[
            "parsing ",
            parser,
            " failed, expected ",
            expected,
            ", but encountered ",
            actual,
        ]))
    }

    /// The `aeson` error of `typeMismatch`.
    #[cold]
    #[inline(never)]
    pub fn mismatch(expected: &str, value: &Json) -> DecodeError {
        DecodeError::new_string(concat4(
            "expected ",
            expected,
            ", but encountered ",
            value.type_name(),
        ))
    }

    /// Moves the error under an array index.
    #[cold]
    #[inline(never)]
    pub fn at_index(mut self, index: usize) -> DecodeError {
        self.0.steps.push(Step::Index(index));
        self
    }

    /// Moves the error under an object key.
    #[cold]
    #[inline(never)]
    pub fn at_key(mut self, key: &str) -> DecodeError {
        self.0.steps.push(Step::Key(key.to_owned()));
        self
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Error in $")?;
        for step in self.0.steps.iter().rev() {
            match step {
                Step::Index(index) => write!(f, "[{index}]")?,
                Step::Key(key) if is_identifier(key) => write!(f, ".{key}")?,
                Step::Key(key) => {
                    f.write_str("['")?;
                    for c in key.chars() {
                        if c == '\'' || c == '\\' {
                            f.write_str("\\")?;
                        }
                        write!(f, "{c}")?;
                    }
                    f.write_str("']")?;
                }
            }
        }
        write!(f, ": {}", self.0.message)
    }
}

fn is_identifier(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(char::is_alphabetic) && chars.all(char::is_alphanumeric)
}

/// Reads a value with `parseJSON :: Text`.
pub fn text(value: &Json) -> Result<&str, DecodeError> {
    match value {
        Json::String(text) => Ok(text),
        other => Err(DecodeError::mismatch_in("Text", "String", other)),
    }
}

/// Reads a value with `parseJSON :: [a]`.
pub fn array(value: &Json) -> Result<&[Json], DecodeError> {
    match value {
        Json::Array(items) => Ok(items),
        other => Err(DecodeError::mismatch_in("[]", "Array", other)),
    }
}

/// Looks up `key` in a sorted JSON object.
pub fn get<'a>(object: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    let idx = object.binary_search_by(|(k, _)| k.as_str().cmp(key)).ok()?;
    Some(&object[idx].1)
}

/// Reads an optional field with `.:?`: a missing key and `null` give `None`.
pub fn optional<'a>(object: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    get(object, key).filter(|value| **value != Json::Null)
}

/// Writes a string as `aeson` does.
pub fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                out.push_str("\\u");
                push_hex(out, u64::from(u32::from(c)), 4, false);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Json {
        Json::from_value(weavon_ast::json::parse_value(text, 128).unwrap().root())
    }

    #[test]
    fn the_first_of_two_equal_keys_wins() {
        // Oracle: `[{"id":"a","id":"b"}]` gives the id `a`.
        let Json::Object(map) = parse(r#"{"id":"a","id":"b"}"#) else {
            panic!("object")
        };
        assert_eq!(get(&map, "id"), Some(&Json::String("a".into())));
    }

    #[test]
    fn paths_have_the_aeson_form() {
        let error = DecodeError::new("not a number")
            .at_index(0)
            .at_key("date-parts")
            .at_index(3);
        assert_eq!(
            error.to_string(),
            "Error in $[3]['date-parts'][0]: not a number"
        );
        let error = DecodeError::new("m").at_key("family").at_key("it's");
        assert_eq!(error.to_string(), r"Error in $['it\'s'].family: m");
        assert_eq!(DecodeError::new("m").to_string(), "Error in $: m");
    }

    fn number(text: &str) -> Number {
        let Json::Number(number) = parse(text) else {
            panic!("number")
        };
        number
    }

    #[test]
    fn numbers_convert_to_int_as_aeson_does() {
        // Expected integer conversions matching the oracle.
        let cases = [
            ("1000.0", Ok(1000)),
            ("1e3", Ok(1000)),
            ("10E+2", Ok(1000)),
            ("-0.0", Ok(0)),
            ("0e5", Ok(0)),
            ("9007199254740993.0", Ok(9_007_199_254_740_993)),
            ("-9223372036854775808.0", Ok(i64::MIN)),
            ("1.5", Err("1.5")),
            ("1e30", Err("1.0e30")),
            ("1e-324", Err("1.0e-324")),
            ("1e400", Err("1.0e400")),
            ("12345678901234567890", Err("1.234567890123456789e19")),
            ("9223372036854775808", Err("9.223372036854775808e18")),
            ("0.05", Err("5.0e-2")),
            ("0.5", Err("0.5")),
            ("-2.25", Err("-2.25")),
            ("1234567.5", Err("1234567.5")),
            ("12345678.5", Err("1.23456785e7")),
            ("100.5", Err("100.5")),
        ];
        for (text, expected) in cases {
            let result = number(text).to_int().map_err(|error| error.0.message);
            let expected = expected.map_err(|shown| {
                format!(
                    "parsing Int failed, value is either floating or will cause over or underflow {shown}"
                )
            });
            assert_eq!(result, expected, "{text}");
        }
        assert!(number("1.0").is_one());
        assert!(number("10e-1").is_one());
        assert!(!number("1.5").is_one());
    }

    #[test]
    fn strings_have_the_aeson_escapes() {
        let mut out = String::new();
        write_string(&mut out, "a\"b\\c\nd\te\u{1}f<\u{7f}");
        assert_eq!(out, "\"a\\\"b\\\\c\\nd\\te\\u0001f<\u{7f}\"");
    }
}
