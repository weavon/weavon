//! Bounded reads of the input or of a part of it, and a little-endian cursor over one
//! range.

use std::io::ErrorKind;

use weavon_core::byte_source::ByteSource;
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::{Failure, has_room};

pub(crate) fn read_vec(
    source: &dyn ByteSource,
    offset: u64,
    len: u64,
    cap: u64,
) -> Result<Vec<u8>, Failure> {
    const UNITS_PER_BYTE: u64 = 3;
    if len > cap {
        return Err(Failure::Limit);
    }
    if offset.checked_add(len).is_none_or(|end| end > source.len()) {
        return Err(Failure::Malformed);
    }
    check_fuel(len * UNITS_PER_BYTE)?;
    let len = usize::try_from(len).map_err(|_| Failure::Limit)?;
    let mut bytes = Vec::new();
    if !has_room(bytes.try_reserve_exact(len)) {
        return Err(Failure::Limit);
    }
    // A `resize` to the full size uses more fuel than these parts.
    let mut chunk = [0; 8 << 10];
    while bytes.len() < len {
        let count = chunk.len().min(len - bytes.len());
        let part = chunk.get_mut(..count).unwrap_or_default();
        read_exact(source, offset + bytes.len() as u64, part)?;
        bytes.extend_from_slice(part);
    }
    Ok(bytes)
}

pub(crate) fn read_exact(
    source: &dyn ByteSource,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), Failure> {
    source
        .read_exact_at(offset, buf)
        .map_err(|error| match error.kind() {
            ErrorKind::UnexpectedEof => Failure::Malformed,
            // The source has no fuel for the read.
            ErrorKind::QuotaExceeded => Failure::Limit,
            _ => Failure::Input,
        })
}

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

    fn take(&mut self, len: u64) -> Result<u64, Failure> {
        if len > self.remaining() {
            return Err(Failure::Malformed);
        }
        let start = self.pos;
        self.pos += len;
        Ok(start)
    }

    pub(crate) fn skip(&mut self, len: u64) -> Result<(), Failure> {
        self.take(len).map(drop)
    }

    pub(crate) fn skip_padding(&mut self, len: u64) -> Result<(), Failure> {
        self.skip((4 - len % 4) % 4)
    }

    pub(crate) fn fill(&mut self, buf: &mut [u8]) -> Result<(), Failure> {
        let start = self.take(buf.len() as u64)?;
        read_exact(self.source, start, buf)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        let mut bytes = [0; N];
        self.fill(&mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Failure> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Failure> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Failure> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Failure> {
        self.array().map(u64::from_le_bytes)
    }

    pub(crate) fn bytes(&mut self, len: u64, cap: u64) -> Result<Vec<u8>, Failure> {
        if len > cap {
            return Err(Failure::Limit);
        }
        let start = self.take(len)?;
        read_vec(self.source, start, len, cap)
    }
}
