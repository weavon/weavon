//! Exact decimal representation for JSON numbers, shared between the fast
//! one-pass decoder and the general tape decoder.

use super::haskell::show_digits;

/// Reads a small non-negative or negative integer without the general path.
pub fn small_int(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || digits.len() > 18 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = digits
        .bytes()
        .fold(0i64, |acc, b| acc * 10 + i64::from(b - b'0'));
    Some(if digits.len() == text.len() {
        value
    } else {
        -value
    })
}

/// Returns the index of the first byte after the JSON number that starts at
/// `pos`, with the rules of the tape parser.
pub fn number_end(bytes: &[u8], mut pos: usize) -> Option<usize> {
    let digits = |start: usize| {
        let rest = bytes.get(start..)?;
        let count = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        (count > 0).then_some(start + count)
    };
    if bytes.get(pos) == Some(&b'-') {
        pos += 1;
    }
    let end = digits(pos)?;
    if bytes[pos] == b'0' && end > pos + 1 {
        return None;
    }
    pos = end;
    if bytes.get(pos) == Some(&b'.') {
        pos = digits(pos + 1)?;
    }
    if let Some(b'e' | b'E') = bytes.get(pos) {
        pos += 1;
        if let Some(b'+' | b'-') = bytes.get(pos) {
            pos += 1;
        }
        pos = digits(pos)?;
    }
    Some(pos)
}

/// Exact decimal representation of a valid JSON number, matching `aeson`'s
/// `Scientific` conversion and wrapping exponent rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decimal<'a> {
    negative: bool,
    /// The digits of the coefficient, with no leading or trailing zeros. Empty for zero.
    digits: Vec<u8>,
    /// The number of trailing zeros of the coefficient that `digits` does not hold.
    zeros: usize,
    /// The exponent of the last digit of the coefficient, as `aeson` reads it.
    exponent: i64,
    text: &'a str,
}

impl<'a> Decimal<'a> {
    /// Reads the text of a valid JSON number.
    pub fn parse(text: &'a str) -> Decimal<'a> {
        let (negative, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exp_text) = match body.find(['e', 'E']) {
            Some(index) => (&body[..index], &body[index + 1..]),
            None => (body, ""),
        };
        let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let (exp_negative, exp_digits) = match exp_text.as_bytes().first() {
            Some(b'-') => (true, &exp_text[1..]),
            Some(b'+') => (false, &exp_text[1..]),
            _ => (false, exp_text),
        };
        let mut exp = exp_digits.bytes().fold(0i64, |acc, byte| {
            acc.wrapping_mul(10).wrapping_add(i64::from(byte - b'0'))
        });
        if exp_negative {
            exp = exp.wrapping_neg();
        }
        let exponent = exp.wrapping_sub(frac_part.len() as i64);
        let mut digits: Vec<u8> = int_part
            .bytes()
            .chain(frac_part.bytes())
            .map(|byte| byte - b'0')
            .skip_while(|&d| d == 0)
            .collect();
        let mut zeros = 0;
        while digits.last() == Some(&0) {
            digits.pop();
            zeros += 1;
        }
        Decimal {
            negative,
            digits,
            zeros,
            exponent,
            text,
        }
    }

    /// The exponent of the last non-zero digit, without overflow.
    fn normal_exponent(&self) -> i128 {
        i128::from(self.exponent) + self.zeros as i128
    }

    /// The value as an `Int`, when it is an integer in the 64-bit range.
    pub fn to_i64(&self) -> Option<i64> {
        if self.digits.is_empty() {
            return Some(0);
        }
        let exponent = self.normal_exponent();
        if !(0..=18).contains(&exponent) || self.digits.len() > 19 {
            return None;
        }
        let mut value: i128 = 0;
        for &digit in &self.digits {
            value = value * 10 + i128::from(digit);
        }
        value *= 10i128.pow(exponent as u32);
        if self.negative {
            value = -value;
        }
        i64::try_from(value).ok()
    }

    /// Returns `true` when the conversion to an `Int` stops the Haskell
    /// library `scientific` with `magnitude: with negative argument`. It
    /// stops when the value is not zero and the exponent of `aeson` wraps
    /// to `i64::MIN`.
    pub fn stops_int_conversion(&self) -> bool {
        !self.digits.is_empty() && self.exponent == i64::MIN
    }

    /// The nearest `Double`. Zero is always positive.
    pub fn to_f64(&self) -> f64 {
        if self.digits.is_empty() {
            return 0.0;
        }
        if !self.text.contains(['e', 'E']) && self.text.len() < 16 {
            return self.text.parse().unwrap_or(f64::NAN);
        }
        let mut text = String::with_capacity(self.digits.len() + 48);
        if self.negative {
            text.push('-');
        }
        text.extend(self.digits.iter().map(|d| char::from(b'0' + d)));
        text.push('e');
        text.push_str(&self.normal_exponent().to_string());
        text.parse().unwrap_or(f64::NAN)
    }

    /// The text of `show` for the value. The exponent wraps as a Haskell `Int` does.
    pub fn show(&self) -> String {
        if self.digits.is_empty() {
            return "0.0".to_owned();
        }
        let point = self
            .exponent
            .wrapping_add(self.zeros as i64)
            .wrapping_add(self.digits.len() as i64);
        show_digits(self.negative, &self.digits, point)
    }
}
