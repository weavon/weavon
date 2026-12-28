//! The fuel to read long numbers in base 16 and base 8.
//!
//! The YAML reader changes such a number into decimal digits, and the fuel for each digit
//! increases with the length of the number.

use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::{Failure, fueled};

/// The measured fuel to look for the start and the end of a number in each byte.
const UNITS_PER_BYTE: u64 = 56;

/// The fuel for the numbers of a text.
#[derive(Default)]
pub(super) struct Numbers {
    /// The fuel to read them all.
    pub(super) units: u64,
    /// The fuel to read the longest number one more time.
    pub(super) longest: u64,
}

impl Numbers {
    /// Counts the numbers of `text`. A quoted text with a tag can also be a number, and each
    /// of its characters can be an escape.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] without the fuel to look at each byte.
    pub(super) fn count(text: &str) -> Result<Numbers, Failure> {
        check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
        let bytes = text.as_bytes();
        let mut numbers = Numbers::default();
        let mut end = 0;
        for (at, _) in fueled(text.match_indices('0')) {
            let after = bytes.get(at + 1..).unwrap_or_default();
            if at < end || !starts_with_base(after) {
                continue;
            }
            let rest = bytes.get(at..).unwrap_or_default();
            let len = len_of_number(rest);
            end = at + len;
            let units = units_of_number(len as u64);
            // The reader reads a key two times.
            numbers.units += 2 * units;
            numbers.longest = numbers.longest.max(units);
        }
        // It reads two equal keys again for their message.
        numbers.units += 3 * numbers.longest;
        Ok(numbers)
    }
}

/// Tells whether `text`, which is after a zero, starts with the `x` or the `o` of a base. It
/// can be an escape, or come in the next line after a backslash.
fn starts_with_base(text: &[u8]) -> bool {
    let code = match text {
        [b'x' | b'o', ..] => return true,
        [b'\\', after @ ..] => after,
        _ => return false,
    };
    let code = match code {
        [b' ' | b'\t' | b'\n' | b'\r', ..] => return true,
        [b'x', code @ ..] => Some(code),
        [b'u', code @ ..] => code.strip_prefix(b"00"),
        [b'U', code @ ..] => code.strip_prefix(b"000000"),
        _ => None,
    };
    code.is_some_and(|code| matches!(code, [b'7', b'8', ..] | [b'6', b'f' | b'F', ..]))
}

/// The length of the digits and escapes at the start of `text`. A backslash at the end of a
/// line continues the number after the spaces of the next line.
fn len_of_number(text: &[u8]) -> usize {
    let mut is_continued = false;
    let end = text.iter().position(|byte| match byte {
        b' ' | b'\t' | b'\n' | b'\r' => !is_continued,
        _ => {
            is_continued = *byte == b'\\';
            !(byte.is_ascii_hexdigit() || b"\\xouU".contains(byte))
        }
    });
    end.unwrap_or(text.len())
}

/// The measured fuel to change a number of `len` digits in base 16. A number in base 8
/// needs less.
fn units_of_number(len: u64) -> u64 {
    let units_per_digit = if len < 1_024 {
        500 + len
    } else {
        1_230 * u64::from(len.ilog2()) - 9_300
    };
    len * units_per_digit
}
