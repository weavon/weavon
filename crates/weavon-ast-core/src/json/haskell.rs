//! Text forms of the Haskell functions `show` and `floatToDigits`.
//!
//! Pandoc writes numbers and messages with these functions. The digit
//! generation is a port of `floatToDigits` from `GHC.Internal.Float` of GHC
//! 9.12.2 (BSD-3-Clause, notice in `third_party/licences/GHC-base.txt`). It is
//! not the shortest form that reads back as the same number: `1e23` gives
//! `9.999999999999999e22`.

use std::fmt::Write as _;

/// The names that `show` uses for the ASCII control characters.
const ASCII_NAMES: crate::keyword::Column = crate::word_column!([
    "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI",
    "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS",
    "RS", "US",
]);

/// Appends one character as `showLitChar` does. `next` is the character
/// after it in a string literal, for the `\&` separator.
fn push_lit_char(out: &mut String, c: char, next: Option<char>) {
    match c {
        '\\' => out.push_str("\\\\"),
        '\u{7f}' => out.push_str("\\DEL"),
        ' '..='~' => out.push(c),
        '\u{0}'..='\u{1f}' => {
            out.push('\\');
            out.push_str(ASCII_NAMES.get(usize::from(c as u8)));
            if c == '\u{e}' && next == Some('H') {
                out.push_str("\\&");
            }
        }
        _ => {
            let _ = write!(out, "\\{}", u32::from(c));
            if next.is_some_and(|n| n.is_ascii_digit()) {
                out.push_str("\\&");
            }
        }
    }
}

/// Shows a string as the Haskell function `show` does for a `String` or a
/// `Text`: a string literal in double quotes.
///
/// A character outside printable ASCII gets an escape: a name for an ASCII
/// control character and for U+007F, else its decimal code. `\&` separates a
/// decimal escape from a digit after it, and `\SO` from an `H` after it.
///
/// ```
/// use weavon_ast_core::json::show_string;
/// assert_eq!(show_string("é1\u{e}H"), r#""\233\&1\SO\&H""#);
/// ```
pub fn show_string(text: &str) -> String {
    let mut out = String::from("\"");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push_str("\\\"");
        } else {
            push_lit_char(&mut out, c, chars.peek().copied());
        }
    }
    out.push('"');
    out
}

/// Shows a character as the Haskell function `show` does for a `Char`: a
/// character literal in single quotes, with the escapes of [`show_string`].
///
/// ```
/// use weavon_ast_core::json::show_char;
/// assert_eq!(show_char('\''), r"'\''");
/// assert_eq!(show_char('"'), "'\"'");
/// ```
pub fn show_char(c: char) -> String {
    if c == '\'' {
        return "'\\''".to_owned();
    }
    let mut out = String::from("'");
    push_lit_char(&mut out, c, None);
    out.push('\'');
    out
}

/// Shows bytes as a Haskell string literal, one Latin-1 character for each byte.
pub fn show_byte_string(bytes: &[u8]) -> String {
    show_string(&bytes.iter().copied().map(char::from).collect::<String>())
}

/// Shows one byte as a Haskell character literal of a Latin-1 character.
pub fn show_byte_char(byte: u8) -> String {
    show_char(char::from(byte))
}

/// Formats decimal digits as `show` does for a `Double` or a `Scientific`.
///
/// The value is `0.d1d2d3... * 10^exponent`. Each digit is a number from 0 to 9.
pub fn show_digits(negative: bool, digits: &[u8], exponent: i64) -> String {
    let mut out = String::with_capacity(digits.len() + "-0.0e-308".len());
    if negative {
        out.push('-');
    }
    let digit = |d: &u8| char::from(b'0' + d);
    if !(0..=7).contains(&exponent) {
        let (first, rest) = digits.split_first().unwrap_or((&0, &[]));
        out.push(digit(first));
        out.push('.');
        if rest.is_empty() {
            out.push('0');
        } else {
            out.extend(rest.iter().map(digit));
        }
        let _ = write!(out, "e{}", exponent.wrapping_sub(1));
    } else if exponent == 0 {
        out.push_str("0.");
        out.extend(digits.iter().map(digit));
    } else {
        // `exponent` is 1 to 7 here.
        let int_len = exponent as usize;
        for index in 0..int_len {
            out.push(digits.get(index).map_or('0', digit));
        }
        out.push('.');
        if digits.len() > int_len {
            out.extend(digits[int_len..].iter().map(digit));
        } else {
            out.push('0');
        }
    }
    out
}

/// Formats a number as the Haskell function `show` does for a `Double`.
pub fn show_double(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let negative = value.is_sign_negative();
    let (digits, exponent) = float_to_digits(value.abs());
    show_digits(negative, &digits, exponent)
}

const MANTISSA_TOP: u64 = 1 << 52;
const MIN_EXP: i64 = -1074;

/// Returns the digits and the exponent of a finite, non-negative number, as
/// `floatToDigits 10` does: the value is `0.d1d2d3... * 10^exponent`.
pub fn float_to_digits(value: f64) -> (Vec<u8>, i64) {
    if value == 0.0 {
        return (vec![0], 0);
    }
    digits_in_128_bits(value).unwrap_or_else(|| digits_in_wide_numbers(value))
}

/// Returns `f` and `e` of a finite, positive number `f * 2^e`.
fn mantissa_and_exponent(value: f64) -> (u64, i64) {
    let bits = value.to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & (MANTISSA_TOP - 1);
    if exp_bits == 0 {
        (fraction, MIN_EXP)
    } else {
        (fraction | MANTISSA_TOP, exp_bits - 1075)
    }
}

/// Runs the steps of [`digits_in_wide_numbers`] on fixed-point numbers. Each
/// step is exact from about 1.4e-20 up to 2^52, and the result is `None`
/// outside that range.
fn digits_in_128_bits(value: f64) -> Option<(Vec<u8>, i64)> {
    const EXACT: std::ops::Range<i64> = -118..0;
    const POINT: u32 = 120;
    const ONE: u128 = 1 << POINT;
    let (f, e) = mantissa_and_exponent(value);
    if !EXACT.contains(&e) {
        return None;
    }
    let below_point = e.unsigned_abs() as u32;
    let whole = f.checked_shr(below_point).unwrap_or(0);
    let mut digits = Vec::with_capacity(20);
    let (exponent, rest, scale) = if whole == 0 {
        // `1233 / 4096` is `log10(2)`, so `power` is correct or 1 too high.
        let power = (-1 - (((e + 52) * 1233) >> 12)) as u32;
        let above = u128::from(2 * f + 1);
        let fits = above * u128::from(10u64.pow(power)) <= 2 << below_point;
        let power = if fits { power } else { power - 1 };
        (-i64::from(power), f, 10u64.pow(power))
    } else {
        let mut left = whole;
        while left > 0 {
            digits.push((left % 10) as u8);
            left /= 10;
        }
        digits.reverse();
        (digits.len() as i64, f - (whole << below_point), 1)
    };
    if rest == 0 {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        return Some((digits, exponent));
    }
    let half_unit = u128::from(scale) << (POINT - 1 - below_point);
    let mut rest = u128::from(rest) * half_unit * 2;
    let mut up = half_unit;
    // The next lower number is nearer when `f * 2^e` is a power of 2.
    let mut down = half_unit >> u32::from(f == MANTISSA_TOP);
    loop {
        rest *= 10;
        up *= 10;
        down *= 10;
        let digit = (rest >> POINT) as u8;
        rest &= ONE - 1;
        let (low, high) = (rest < down, rest + up > ONE);
        if low || high {
            let round_up = high && (!low || rest * 2 >= ONE);
            digits.push(digit + u8::from(round_up));
            return Some((digits, exponent));
        }
        digits.push(digit);
    }
}

#[cold]
#[inline(never)]
fn digits_in_wide_numbers(value: f64) -> (Vec<u8>, i64) {
    let (f, e) = mantissa_and_exponent(value);
    // The next lower number is nearer when `f * 2^e` is a power of 2.
    let near = u32::from(f == MANTISSA_TOP && e > MIN_EXP);
    let mut down = Wide::power_of_2(e.max(0) as u32);
    let mut up = down.times(1 << near);
    let mut rest = up.times(2 * f);
    let mut scale = Wide::power_of_2(e.min(0).unsigned_abs() as u32 + 1 + near);
    let mut exponent = 0;
    while scale < up.times_plus(1, &rest) {
        scale = scale.times(10);
        exponent += 1;
    }
    let minus_scale = Wide(scale.0.map(|limb| !limb)).times_plus(1, &Wide::power_of_2(0));
    let mut digits = Vec::new();
    loop {
        rest = rest.times(10);
        up = up.times(10);
        down = down.times(10);
        let mut digit = 0;
        while rest >= scale {
            rest = minus_scale.times_plus(1, &rest);
            digit += 1;
        }
        let (low, high) = (rest < down, up.times_plus(1, &rest) > scale);
        if low || high {
            let round_up = high && (!low || rest.times(2) >= scale);
            digits.push(digit + u8::from(round_up));
            return (digits, exponent);
        }
        if digit == 0 && digits.is_empty() {
            exponent -= 1;
        } else {
            digits.push(digit);
        }
    }
}

/// An unsigned number with the highest limb first, so that `<` compares the
/// values. The largest number of `digits_in_wide_numbers` has 1,081 bits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Wide([u64; 17]);

impl Wide {
    fn power_of_2(power: u32) -> Wide {
        let mut limbs = [0; 17];
        if let Some(limb) = limbs.iter_mut().rev().nth(power as usize / 64) {
            *limb = 1 << (power % 64);
        }
        Wide(limbs)
    }

    /// Returns `self * factor` for a factor above zero.
    fn times(&self, factor: u64) -> Wide {
        self.times_plus(factor - 1, self)
    }

    /// Returns the low 1,088 bits of `self * factor + other`.
    #[inline(never)]
    fn times_plus(&self, factor: u64, other: &Wide) -> Wide {
        let mut out = *other;
        let mut carry = 0;
        for (out, &limb) in out.0.iter_mut().zip(&self.0).rev() {
            let sum = u128::from(limb) * u128::from(factor) + u128::from(*out) + carry;
            *out = sum as u64;
            carry = sum >> 64;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_double_matches_pandoc_output() {
        // Each expected string is from `pandoc -f json -t json`.
        let cases = [
            (0.5, "0.5"),
            (1.0, "1.0"),
            (0.001, "1.0e-3"),
            (0.1, "0.1"),
            (0.333_333_333_333_333_3, "0.3333333333333333"),
            (12_345_678.9, "1.23456789e7"),
            (1e22, "1.0e22"),
            (1e23, "9.999999999999999e22"),
            (2.0, "2.0"),
            (1e-7, "1.0e-7"),
            (5e-324, "5.0e-324"),
            (1.797_693_134_862_315_7e308, "1.7976931348623157e308"),
            (9_999_999.999_999_998, "9999999.999999998"),
            (0.099_999_999_999_999_99, "9.999999999999999e-2"),
            (123_456.789, "123456.789"),
        ];
        for (value, expected) in cases {
            assert_eq!(show_double(value), expected);
        }
    }

    #[test]
    fn show_double_handles_range_limits_and_signs() {
        assert_eq!(show_double(0.0), "0.0");
        assert_eq!(show_double(-0.0), "-0.0");
        assert_eq!(show_double(-2.5), "-2.5");
        assert_eq!(show_double(9_999_999.0), "9999999.0");
        assert_eq!(show_double(1.0e7), "1.0e7");
        assert_eq!(show_double(0.099), "9.9e-2");
        assert_eq!(show_double(120.0), "120.0");
        assert_eq!(show_double(f64::NAN), "NaN");
        assert_eq!(show_double(f64::INFINITY), "Infinity");
        assert_eq!(show_double(f64::NEG_INFINITY), "-Infinity");
    }

    fn number(f: u64, e: i64) -> f64 {
        f64::from_bits(((e + 1075) as u64) << 52 | (f & (MANTISSA_TOP - 1)))
    }

    fn assert_exact_digits(value: f64) {
        assert_eq!(
            float_to_digits(value),
            digits_in_wide_numbers(value),
            "{value:e} with the bits {:#x}",
            value.to_bits()
        );
    }

    #[test]
    fn each_exponent_of_the_fast_path_and_its_edges_give_exact_digits() {
        for e in -120..=1 {
            for near in 0..4 {
                assert_exact_digits(number(MANTISSA_TOP + near, e));
                assert_exact_digits(number(2 * MANTISSA_TOP - 1 - near, e));
            }
        }
    }

    #[test]
    fn numbers_at_a_boundary_give_exact_digits() {
        let powers_of_10 = (-323..=308).map(|power| format!("1e{power}").parse().unwrap());
        let powers_of_2 = (1..=2046).map(|exponent| f64::from_bits(exponent << 52));
        let subnormal = (0..52).map(|bit| f64::from_bits(1 << bit));
        let halves = (0..200).map(|half| f64::from(half) + 0.5);
        let shares = (1..=200).flat_map(|part| [f64::from(part) / 200.0, 1.0 / f64::from(part)]);
        let limits = [
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::EPSILON,
            9_007_199_254_740_991.0,
        ];
        for value in powers_of_10
            .chain(powers_of_2)
            .chain(subnormal)
            .chain(halves)
            .chain(shares)
            .chain(limits)
        {
            assert_exact_digits(value.next_down().max(5e-324));
            assert_exact_digits(value);
            assert_exact_digits(value.next_up().min(f64::MAX));
        }
    }

    #[test]
    fn random_numbers_give_exact_digits() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..1_500 {
            let bits = random() >> 1;
            if f64::from_bits(bits).is_finite() {
                assert_exact_digits(f64::from_bits(bits));
            }
            assert_exact_digits(number(random(), -1 - (random() % 118) as i64));
            assert_exact_digits((random() % 10_000_000 + 1) as f64 / 100_000.0);
        }
    }

    #[test]
    fn show_digits_places_the_point_as_show_does() {
        assert_eq!(show_digits(false, &[1, 2, 3], 1), "1.23");
        assert_eq!(show_digits(false, &[1], 7), "1000000.0");
        assert_eq!(show_digits(true, &[1, 5], 0), "-0.15");
        assert_eq!(show_digits(false, &[9], -1), "9.0e-2");
        assert_eq!(show_digits(false, &[1, 2], 20), "1.2e19");
        assert_eq!(
            show_digits(false, &[1], i64::MIN),
            "1.0e9223372036854775807"
        );
    }

    #[test]
    fn show_char_escapes_only_its_own_quote() {
        assert_eq!(show_char('\''), r"'\''");
        assert_eq!(show_char('"'), "'\"'");
        assert_eq!(show_char('\u{e}'), r"'\SO'");
        assert_eq!(show_char('\u{1F600}'), r"'\128512'");
        assert_eq!(show_char('a'), "'a'");
    }

    #[test]
    fn show_literals_escape_as_haskell_does() {
        assert_eq!(
            show_byte_string(b"a\"\\'\x00\x07\x0e\x0eH\x7f\xc3\xa91"),
            r#""a\"\\'\NUL\a\SO\SO\&H\DEL\195\169\&1""#
        );
        assert_eq!(show_byte_char(b'\''), r"'\''");
        assert_eq!(show_byte_char(b'\n'), r"'\n'");
        assert_eq!(show_byte_char(b'"'), "'\"'");
        assert_eq!(show_byte_char(0xc3), r"'\195'");
    }
}
