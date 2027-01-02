//! Shared formatting for strings with one or two display values.

use std::fmt::{Arguments, Display};

#[inline(never)]
fn one_args(prefix: &str, value: Arguments<'_>, suffix: &str) -> String {
    format!("{prefix}{value}{suffix}")
}

#[inline(never)]
fn two_args(
    prefix: &str,
    a: Arguments<'_>,
    middle: &str,
    b: Arguments<'_>,
    suffix: &str,
) -> String {
    format!("{prefix}{a}{middle}{b}{suffix}")
}

#[inline]
pub fn one<T: Display + ?Sized>(prefix: &str, value: &T, suffix: &str) -> String {
    one_args(prefix, format_args!("{value}"), suffix)
}

#[inline]
pub fn two<T: Display + ?Sized, U: Display + ?Sized>(
    prefix: &str,
    a: &T,
    middle: &str,
    b: &U,
    suffix: &str,
) -> String {
    two_args(
        prefix,
        format_args!("{a}"),
        middle,
        format_args!("{b}"),
        suffix,
    )
}

#[doc(hidden)]
pub const fn has_nul(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            return true;
        }
        i += 1;
    }
    false
}

#[inline(never)]
fn parts(text: &str) -> (&str, &str) {
    text.split_once('\0').unwrap_or((text, ""))
}

#[inline(never)]
fn join_one_args(text: &str, value: Arguments<'_>) -> String {
    let (prefix, suffix) = parts(text);
    one_args(prefix, value, suffix)
}

#[inline(never)]
fn join_two_args(text: &str, a: Arguments<'_>, b: Arguments<'_>) -> String {
    let (prefix, rest) = parts(text);
    let (middle, suffix) = parts(rest);
    two_args(prefix, a, middle, b, suffix)
}

#[doc(hidden)]
#[inline]
pub fn join_one<T: Display + ?Sized>(text: &str, value: &T) -> String {
    join_one_args(text, format_args!("{value}"))
}

#[doc(hidden)]
#[inline]
pub fn join_two<T: Display + ?Sized, U: Display + ?Sized>(text: &str, a: &T, b: &U) -> String {
    join_two_args(text, format_args!("{a}"), format_args!("{b}"))
}

#[doc(hidden)]
pub const fn packed_len(text: &str) -> usize {
    if text.is_ascii() {
        crate::pairs::encode(text.as_bytes(), &mut [])
    } else {
        0
    }
}

#[doc(hidden)]
pub const fn pack<const N: usize>(text: &str) -> [u8; N] {
    let mut data = [0; N];
    if text.is_ascii() {
        crate::pairs::encode(text.as_bytes(), &mut data);
    }
    data
}

/// Unpacks `text` with the next value in place of each NUL. A NUL after the
/// last value is a character of the text.
#[cfg_attr(weavon_dist, optimize(speed))]
fn join_packed(text: &[u8], values: &[Arguments<'_>]) -> String {
    use crate::pairs::PAIRS;
    use std::fmt::Write as _;

    let mut values = values.iter();
    let mut out = String::with_capacity(2 * text.len());
    for &code in text {
        if code >= 128 {
            let start = usize::from(code - 128) * 2;
            out.extend(PAIRS[start..start + 2].iter().copied().map(char::from));
        } else if code == 0
            && let Some(value) = values.next()
        {
            let _ = out.write_fmt(*value);
        } else {
            out.push(char::from(code));
        }
    }
    out
}

#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn join_packed_one_args(text: &[u8], value: Arguments<'_>) -> String {
    join_packed(text, &[value])
}

#[inline(never)]
fn join_packed_two_args(text: &[u8], a: Arguments<'_>, b: Arguments<'_>) -> String {
    join_packed(text, &[a, b])
}

#[doc(hidden)]
#[inline]
pub fn join_packed_one<T: Display + ?Sized>(text: &[u8], value: &T) -> String {
    join_packed_one_args(text, format_args!("{value}"))
}

#[doc(hidden)]
#[inline]
pub fn join_packed_two<T: Display + ?Sized, U: Display + ?Sized>(
    text: &[u8],
    a: &T,
    b: &U,
) -> String {
    join_packed_two_args(text, format_args!("{a}"), format_args!("{b}"))
}

#[doc(hidden)]
#[macro_export]
macro_rules! join_text {
    ($prefix:literal, $value:expr $(,)?) => {
        $crate::join_text!($prefix, $value, "")
    };
    ($value:expr, $suffix:literal $(,)?) => {
        $crate::join_text!("", $value, $suffix)
    };
    ($a:expr, $b:expr $(,)?) => {
        $crate::join_text!("", $a, "", $b, "")
    };
    ($prefix:literal, $value:expr, $suffix:literal $(,)?) => {
        if const { $crate::display::has_nul($prefix) } {
            $crate::display::one($prefix, &$value, $suffix)
        } else if const { !concat!($prefix, $suffix).is_ascii() } {
            $crate::display::join_one(concat!($prefix, "\0", $suffix), &$value)
        } else {
            const TEXT: &str = concat!($prefix, "\0", $suffix);
            const SIZE: usize = $crate::display::packed_len(TEXT);
            const DATA: [u8; SIZE] = $crate::display::pack(TEXT);
            $crate::display::join_packed_one(&DATA, &$value)
        }
    };
    ($a:expr, $mid:literal, $b:expr $(,)?) => {
        $crate::join_text!("", $a, $mid, $b, "")
    };
    ($prefix:literal, $a:expr, $mid:literal, $b:expr $(,)?) => {
        $crate::join_text!($prefix, $a, $mid, $b, "")
    };
    ($a:expr, $mid:literal, $b:expr, $suffix:literal $(,)?) => {
        $crate::join_text!("", $a, $mid, $b, $suffix)
    };
    ($prefix:literal, $a:expr, $mid:literal, $b:expr, $suffix:literal $(,)?) => {
        if const { $crate::display::has_nul(concat!($prefix, $mid)) } {
            $crate::display::two($prefix, &$a, $mid, &$b, $suffix)
        } else if const { !concat!($prefix, $mid, $suffix).is_ascii() } {
            $crate::display::join_two(concat!($prefix, "\0", $mid, "\0", $suffix), &$a, &$b)
        } else {
            const TEXT: &str = concat!($prefix, "\0", $mid, "\0", $suffix);
            const SIZE: usize = $crate::display::packed_len(TEXT);
            const DATA: [u8; SIZE] = $crate::display::pack(TEXT);
            $crate::display::join_packed_two(&DATA, &$a, &$b)
        }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn joins_ascii_literals_with_unicode_values_and_embedded_nuls() {
        assert_eq!(
            crate::join_text!("input ", "λ", " page ", 27, " of report\0end"),
            "input λ page 27 of report\0end"
        );
        assert_eq!(crate::join_text!("file ", "é", " name"), "file é name");
    }

    #[test]
    fn preserves_nuls_in_each_literal() {
        let value = 'x';
        assert_eq!(crate::join_text!("\0", value, "\0"), "\0x\0");
        assert_eq!(crate::join_text!("λ", value, "\0", value, "\0"), "λx\0x\0");
        assert_eq!(crate::join_text!(value, "·", value, "\0"), "x·x\0");
    }

    #[test]
    fn evaluates_each_value_once_in_order() {
        let mut n = 0;
        let mut next = || {
            n += 1;
            n
        };
        assert_eq!(crate::join_text!("[", next(), ", ", next(), "]"), "[1, 2]");
        assert_eq!(crate::join_text!("λ", next(), ""), "λ3");
        assert_eq!(n, 3);
    }
}
