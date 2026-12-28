//! The parts that the Weavon plugins share.
//!
//! - [`work`] asks the host for the fuel and the memory of a step, and [`text`] has the
//!   searches in a text that ask before each part of it.
//! - [`source`] and [`zip`] read a container at offsets. [`deflate`] and [`gzip`]
//!   decompress data.
//! - [`xml`] and [`json`] parse a document. [`entity`] and [`markdown`] count the fuel of
//!   the character names and the Markdown in a text.
//! - [`markup`] converts XML elements to Pandoc blocks with a table of element roles.
//! - [`doc`] writes each block of the Pandoc JSON when it ends.
//!
//! The feature `testing` adds the module `testing`, the helpers of the host
//! tests and the WebAssembly tests of a plugin.

#![forbid(unsafe_code)]

mod charset;
pub mod deflate;
pub mod doc;
pub mod entity;
pub mod gzip;
mod inflate;
pub mod json;
pub mod markdown;
pub mod markup;
pub mod source;
#[cfg(feature = "testing")]
pub mod testing;
pub mod text;
pub mod work;
pub mod xml;
pub mod zip;

use std::cmp::Ordering;

use weavon_plugin_sdk::{Error, Failure, Input};

use work::check_fuel;

/// Gives the failure of a plugin for an error of a read of its input.
pub fn read_failure(error: Error) -> Failure {
    match error {
        Error::TooLarge { .. } => Failure::Limit,
        Error::UnexpectedEof => Failure::Malformed,
        _ => Failure::Input,
    }
}

/// Reads `len` bytes of `input` from `offset`.
///
/// # Errors
///
/// [`Failure::Limit`] when `len` is larger than `cap` or when the host does not have the
/// fuel for the read, [`Failure::Malformed`] when the input ends before `offset + len`,
/// and [`Failure::Input`] when the host refuses the read.
pub fn read(input: &Input, offset: u64, len: u64, cap: u64) -> Result<Vec<u8>, Failure> {
    const UNITS_PER_BYTE: u64 = 2;
    let is_in_input = offset
        .checked_add(len)
        .is_some_and(|end| end <= input.len());
    if len <= cap && is_in_input {
        check_fuel(len.saturating_mul(UNITS_PER_BYTE))?;
    }
    input.read_slice_at(offset, len, cap).map_err(read_failure)
}

/// Compares the bytes of `a` and `b`. When they have a long equal start, this
/// uses much less fuel in WebAssembly than the comparison of the standard
/// library.
pub fn compare(a: &[u8], b: &[u8]) -> Ordering {
    let words = a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0);
    let equal = words.take_while(|(a, b)| a == b).count() * 8;
    let rest = a.get(equal..).unwrap_or_default();
    rest.cmp(b.get(equal..).unwrap_or_default())
}

/// Reads all of `input`.
///
/// # Errors
///
/// [`Failure::Limit`] when the input is larger than `cap`, and the errors of
/// [`read`].
pub fn read_all(input: &Input, cap: u64) -> Result<Vec<u8>, Failure> {
    read(input, 0, input.len(), cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_has_the_order_of_the_standard_library() {
        let long = b"a long equal start, and then ";
        let ends: [&[u8]; 7] = [b"", b"a", b"b", b"ab", b"12345678", b"12345679", b"\xFF"];
        let strings = ends
            .iter()
            .flat_map(|end| [end.to_vec(), [long, *end].concat()]);
        let strings: Vec<_> = strings.collect();
        for a in &strings {
            for b in &strings {
                assert_eq!(compare(a, b), a.cmp(b), "{a:?} and {b:?}");
            }
        }
    }
}
