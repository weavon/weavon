//! Reads of the input: the [`ByteSource`] of the plugin input, bounded
//! reads, and a little-endian cursor over one range of the input.

use std::io;

use weavon_core::byte_source::ByteSource;
use weavon_plugin_sdk::Input;

use crate::MailError;

/// The plugin input as a [`ByteSource`], for the readers of
/// `weavon-archive`.
pub(crate) struct PluginSource<'a>(pub(crate) &'a Input);

impl ByteSource for PluginSource<'_> {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        Ok(self.0.read_at(offset, buf)?)
    }
}

/// Returns the `len` bytes at `offset`. A `len` above `cap` is
/// [`MailError::Limit`], and a range past the end of the input is
/// [`MailError::Malformed`]. Both checks come before the allocation.
pub(crate) fn read_vec(
    source: &dyn ByteSource,
    offset: u64,
    len: u64,
    cap: u64,
) -> Result<Vec<u8>, MailError> {
    if len > cap {
        return Err(MailError::Limit);
    }
    if offset.checked_add(len).is_none_or(|end| end > source.len()) {
        return Err(MailError::Malformed);
    }
    let mut bytes = vec![0; usize::try_from(len).map_err(|_| MailError::Limit)?];
    read_exact(source, offset, &mut bytes)?;
    Ok(bytes)
}

/// Fills `buf` from `offset`. An input that ends first is
/// [`MailError::Malformed`].
pub(crate) fn read_exact(
    source: &dyn ByteSource,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), MailError> {
    source.read_exact_at(offset, buf).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            MailError::Malformed
        } else {
            MailError::Input
        }
    })
}

/// Little-endian reads inside `pos..end` of a source. A read past `end` is
/// [`MailError::Malformed`].
pub(crate) struct Cursor<'a> {
    source: &'a dyn ByteSource,
    pos: u64,
    end: u64,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(source: &'a dyn ByteSource, pos: u64, end: u64) -> Self {
        Cursor { source, pos, end }
    }

    pub(crate) fn position(&self) -> u64 {
        self.pos
    }

    pub(crate) fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }

    fn take(&mut self, len: u64) -> Result<u64, MailError> {
        if len > self.remaining() {
            return Err(MailError::Malformed);
        }
        let start = self.pos;
        self.pos += len;
        Ok(start)
    }

    pub(crate) fn skip(&mut self, len: u64) -> Result<(), MailError> {
        self.take(len).map(drop)
    }

    /// Skips the bytes that pad `len` to a multiple of 4.
    pub(crate) fn skip_padding(&mut self, len: u64) -> Result<(), MailError> {
        self.skip(len.wrapping_neg() % 4)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], MailError> {
        let start = self.take(N as u64)?;
        let mut bytes = [0; N];
        read_exact(self.source, start, &mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, MailError> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, MailError> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, MailError> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, MailError> {
        self.array().map(u64::from_le_bytes)
    }

    /// Returns the next `len` bytes, with the cap of [`read_vec`].
    pub(crate) fn bytes(&mut self, len: u64, cap: u64) -> Result<Vec<u8>, MailError> {
        if len > cap {
            return Err(MailError::Limit);
        }
        let start = self.take(len)?;
        read_vec(self.source, start, len, cap)
    }
}
