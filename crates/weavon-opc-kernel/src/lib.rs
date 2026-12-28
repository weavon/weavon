//! ZIP archives, Office packages, exact XML edits and document identities.
//!
//! The crate uses `alloc` and not `std`, and does no system access. The caller
//! gives it four things.
//!
//! - A [`Source`] has the bytes of an archive. A slice needs no copy, and a
//!   [`ReadAt`] reads one range at a time.
//! - A [`Sink`] takes the bytes of a new archive in order.
//! - A [`Codec`] has Deflate and CRC-32. `weavon-archive` has one for `flate2`.
//! - A [`Session`] holds the codec, the [`Fuel`] and the stop check of one
//!   operation. Its budget only goes down.
//!
//! # Read paths
//!
//! [`zip::Index`] checks the directory, the names, the local headers and the
//! limits of each entry. It does not decode an entry, so it does not know if
//! the content is correct. Its edits copy each other entry byte for byte.
//!
//! [`opc::Package`] also decodes each entry once to check its CRC-32, and it
//! checks the content types, the relationships and the XML names. It keeps
//! that metadata and drops the content.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use weavon_base::{BoundedBuf, deflate::DeflateError, xml::XmlError};
pub use weavon_base::{BudgetError, Fuel};

pub mod identity;
mod io;
pub mod opc;
mod session;
pub mod xml_ns;
pub mod zip;

pub use io::{ReadAt, Sink, Source};
pub use session::{Codec, Progress, Session};

/// A fault of an archive, a package, an XML part or an edit.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Error {
    /// The operation needs more than its budget permits.
    Budget(BudgetError),
    /// The compressed data of an entry is not valid.
    Deflate(DeflateError),
    /// A part is not well-formed XML.
    Xml(XmlError),
    /// The bytes are not valid in their text encoding.
    InvalidUtf8,
    /// The source did not give the bytes of a range.
    Source,
    /// The sink did not take the bytes.
    Sink,
    /// The caller stopped the operation.
    Stopped,
    /// A ZIP record ends too early.
    Zip,
    /// The archive uses a ZIP feature that Office packages do not have.
    UnsupportedZip,
    /// The central directory or an end record is not valid.
    Directory,
    /// The entries do not fill the space before the directory exactly.
    EntryRange,
    /// A local header does not agree with the central directory.
    Header,
    /// A data descriptor does not agree with the central directory.
    Descriptor,
    /// The content does not have the size that the directory gives.
    Size,
    /// The content does not have the CRC-32 that the directory gives.
    Crc,
    /// Two entries have the same name.
    DuplicateName,
    /// A name is not a valid part name.
    PartName,
    /// The content types are not valid, or a part has no type.
    ContentTypes,
    /// A relationship part is not valid.
    Relationship,
    /// Two relationships of a source have the same ID.
    DuplicateId,
    /// The edit or a relationship part names a part that is not in the package.
    Dangling,
    /// An XML name has no valid namespace.
    Namespace,
    /// Two attributes of an element have the same name.
    DuplicateAttribute,
    /// The ranges, names or nodes of an edit are not valid.
    InvalidEdit,
}

/// The result of an operation of this crate.
pub type Result<T> = core::result::Result<T, Error>;

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<XmlError> for Error {
    fn from(e: XmlError) -> Self {
        match e {
            XmlError::Budget(b) => Self::Budget(b),
            _ => Self::Xml(e),
        }
    }
}
impl From<DeflateError> for Error {
    fn from(e: DeflateError) -> Self {
        match e {
            DeflateError::Budget(b) => Self::Budget(b),
            _ => Self::Deflate(e),
        }
    }
}

fn utf8(data: &[u8]) -> Result<&str> {
    core::str::from_utf8(data).map_err(|_| Error::InvalidUtf8)
}

fn join(pieces: &[&str], fuel: &mut Fuel) -> Result<String> {
    let mut out = BoundedBuf::new();
    for p in pieces {
        fuel.step(p.len())?;
        out.extend_from_slice(p.as_bytes(), fuel)?;
    }
    string(out.into_vec())
}

fn string(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)
}

fn charge_sort(n: usize, width: usize, fuel: &mut Fuel) -> Result<()> {
    let rounds = (usize::BITS - n.leading_zeros()) as usize;
    fuel.step(width.checked_mul(rounds).ok_or(BudgetError::Overflow)?)?;
    Ok(())
}
