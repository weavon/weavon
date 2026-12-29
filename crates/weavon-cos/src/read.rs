//! Read PDF values and ToUnicode mappings from a byte window.

pub use crate::cmap::{CmapEvent, MAX_CMAP_DESTINATION, MAX_CMAP_ENTRIES, visit_cmap};
pub use crate::object::into_entries;
pub use crate::objstm::{PackedFault, PackedIndex};
pub use crate::parser::{Counted, Value, import_value_at};
pub use crate::raw::into_raw_entries;
pub use crate::stream::stream_start;
pub use crate::xref::{ChainEvent, ChainFault, Links, read_rows, walk_sections};

/// Why a source value cannot be imported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ImportFault {
    /// The input ends where a value is required.
    EndObject,
    /// A string has no closing delimiter.
    EndString,
    /// A value exceeds the requested nesting depth.
    Depth,
    /// A dictionary has no closing delimiter or its key is not a name.
    Key,
    /// An array has no closing bracket.
    EndArray,
    /// The number is invalid. Its byte offset is absent for invalid UTF-8.
    BadNumber(Option<usize>),
    /// The token at this byte offset cannot start a value.
    Unexpected(usize),
}

/// Why a counted read stopped.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum ReadFault<'a> {
    /// The indirect object does not begin with two integers and `obj`.
    Header,
    /// The number in the header differs from the requested object number.
    Number,
    /// The form of the unterminated string.
    Lex(crate::StringForm),
    /// The cursor spent its token budget.
    Tokens,
    /// A container would exceed this nesting limit.
    Depth(usize),
    /// The input ended before a value.
    End,
    /// An array has no closing bracket.
    EndArray,
    /// A dictionary has no closing delimiter.
    EndDict,
    /// A short preview of a word that cannot start a value.
    Keyword(&'a [u8]),
    /// A closing delimiter appeared instead of a value.
    Closing,
}
