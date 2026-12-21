//! Shared formatting for strings with one or two display values.

use std::fmt::Display;

#[inline]
pub fn one<T: Display + ?Sized>(prefix: &str, value: &T, suffix: &str) -> String {
    format!("{prefix}{value}{suffix}")
}

#[inline]
pub fn two<T: Display + ?Sized, U: Display + ?Sized>(
    prefix: &str,
    a: &T,
    middle: &str,
    b: &U,
    suffix: &str,
) -> String {
    format!("{prefix}{a}{middle}{b}{suffix}")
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

#[doc(hidden)]
#[inline(never)]
pub fn join_one<T: Display + ?Sized>(text: &str, value: &T) -> String {
    let (prefix, suffix) = parts(text);
    one(prefix, value, suffix)
}

#[doc(hidden)]
#[inline(never)]
pub fn join_two<T: Display + ?Sized, U: Display + ?Sized>(text: &str, a: &T, b: &U) -> String {
    let (prefix, rest) = parts(text);
    let (middle, suffix) = parts(rest);
    two(prefix, a, middle, b, suffix)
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

struct Part<'a>(&'a [u8]);

impl Display for Part<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::pairs::PAIRS;
        use std::fmt::Write as _;

        for &code in self.0 {
            if code < 128 {
                f.write_char(char::from(code))?;
            } else {
                let start = usize::from(code - 128) * 2;
                f.write_char(char::from(PAIRS[start]))?;
                f.write_char(char::from(PAIRS[start + 1]))?;
            }
        }
        Ok(())
    }
}

#[inline(never)]
fn packed_parts(text: &[u8]) -> (Part<'_>, Part<'_>) {
    let mut parts = text.splitn(2, |&byte| byte == 0);
    (
        Part(parts.next().unwrap_or_default()),
        Part(parts.next().unwrap_or_default()),
    )
}

#[doc(hidden)]
#[inline(never)]
pub fn join_packed_one<T: Display + ?Sized>(text: &[u8], value: &T) -> String {
    let (prefix, suffix) = packed_parts(text);
    format!("{prefix}{value}{suffix}")
}

#[doc(hidden)]
#[inline(never)]
pub fn join_packed_two<T: Display + ?Sized, U: Display + ?Sized>(
    text: &[u8],
    a: &T,
    b: &U,
) -> String {
    let (prefix, rest) = packed_parts(text);
    let (middle, suffix) = packed_parts(rest.0);
    format!("{prefix}{a}{middle}{b}{suffix}")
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
