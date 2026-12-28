//! Raw Deflate and zlib streams with an explicit end-of-input policy.
//!
//! The error type is always present, so a crate that takes its codec from a
//! caller can name it. The feature `deflate` adds the codec.

use crate::BudgetError;

#[cfg(feature = "deflate")]
mod codec;
#[cfg(feature = "deflate")]
pub use codec::{Encoding, Trailing, decode_raw, decode_zlib, encode_raw, encode_zlib};

/// A fault of a raw Deflate or zlib stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeflateError {
    /// The stream needs more than the budget permits.
    Budget(BudgetError),
    /// The input ends before the stream does.
    Truncated,
    /// The zlib header is not valid, or it names a preset dictionary.
    Header,
    /// A block has a reserved type, or the two lengths of a stored block disagree.
    Block,
    /// A Huffman code is not valid.
    Huffman,
    /// A match starts before the output or before the window.
    Distance,
    /// The Adler-32 checksum does not match the output.
    Checksum,
    /// Bytes follow the end of the stream.
    TrailingData,
}

impl From<BudgetError> for DeflateError {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
