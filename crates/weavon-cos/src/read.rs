//! Read source values for page import.

pub use crate::parser::import_value_at;
pub use crate::raw::into_raw_entries;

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
