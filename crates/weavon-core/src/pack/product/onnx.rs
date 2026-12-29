use std::ops::Range;

use super::invalid;
use crate::byte_source::ByteSource;
use crate::pack::{PackError, PackFileEntry};

type Result<T> = std::result::Result<T, PackError>;

pub(super) fn check(
    source: &dyn ByteSource,
    file: &PackFileEntry,
    buffer: &mut [u8],
) -> Result<()> {
    let end = file
        .offset
        .checked_add(file.size)
        .filter(|&end| end <= source.len())
        .ok_or_else(invalid)?;
    let mut model = file.offset..end;
    let capacity = buffer.len().min(4096);
    let mut reader = Protobuf {
        source,
        buffer: &mut buffer[..capacity],
        loaded: 0..0,
    };
    let mut version = None;
    let mut graph = false;
    let mut imports = false;
    while !model.is_empty() {
        match reader.field(&mut model)? {
            (1, Field::Integer(n)) if version.is_none() => version = Some(positive_version(n)?),
            (7, Field::Bytes(bytes)) if !graph => {
                reader.graph(bytes)?;
                graph = true;
            }
            (8, Field::Bytes(bytes)) => {
                reader.import(bytes)?;
                imports = true;
            }
            (1 | 7 | 8, _) => return Err(invalid()),
            _ => {}
        }
    }
    if graph && imports == (version.ok_or_else(invalid)? >= 3) {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn positive_version(n: u64) -> Result<i64> {
    i64::try_from(n).ok().filter(|&n| n > 0).ok_or_else(invalid)
}

enum Field {
    Integer(u64),
    Bytes(Range<u64>),
    Fixed,
}

struct Protobuf<'a> {
    source: &'a dyn ByteSource,
    buffer: &'a mut [u8],
    loaded: Range<u64>,
}

impl Protobuf<'_> {
    fn graph(&mut self, mut bytes: Range<u64>) -> Result<()> {
        let mut named = false;
        while !bytes.is_empty() {
            match self.field(&mut bytes)? {
                (2, Field::Bytes(name)) => {
                    named = !name.is_empty();
                    self.utf8(name)?;
                }
                (2, _) => return Err(invalid()),
                _ => {}
            }
        }
        named.then_some(()).ok_or_else(invalid)
    }

    fn import(&mut self, mut bytes: Range<u64>) -> Result<()> {
        let mut version = None;
        while !bytes.is_empty() {
            match self.field(&mut bytes)? {
                (1, Field::Bytes(domain)) => self.utf8(domain)?,
                (2, Field::Integer(n)) => version = Some(positive_version(n)?),
                (1 | 2, _) => return Err(invalid()),
                _ => {}
            }
        }
        version.map(drop).ok_or_else(invalid)
    }

    fn field(&mut self, message: &mut Range<u64>) -> Result<(u64, Field)> {
        let tag = self.varint(message)?;
        let number = tag >> 3;
        if !(1..1 << 29).contains(&number) {
            return Err(invalid());
        }
        let size = match tag & 7 {
            0 => return Ok((number, Field::Integer(self.varint(message)?))),
            1 => 8,
            2 => self.varint(message)?,
            5 => 4,
            _ => return Err(invalid()),
        };
        if size > message.end - message.start {
            return Err(invalid());
        }
        let start = message.start;
        message.start += size;
        let value = if tag & 7 == 2 {
            Field::Bytes(start..message.start)
        } else {
            Field::Fixed
        };
        Ok((number, value))
    }

    fn varint(&mut self, message: &mut Range<u64>) -> Result<u64> {
        let mut value = 0;
        for (index, &byte) in self.window(message)?.iter().take(10).enumerate() {
            if index == 9 && byte > 1 {
                return Err(invalid());
            }
            value |= u64::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                message.start += index as u64 + 1;
                return Ok(value);
            }
        }
        Err(invalid())
    }

    fn utf8(&mut self, mut text: Range<u64>) -> Result<()> {
        while !text.is_empty() {
            let chunk = self.window(&text)?;
            let valid = match std::str::from_utf8(chunk) {
                Ok(_) => chunk.len(),
                Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => e.valid_up_to(),
                Err(_) => return Err(invalid()),
            };
            text.start += valid as u64;
        }
        Ok(())
    }

    /// Keep a whole varint or UTF-8 character in view without crossing the message boundary.
    fn window(&mut self, bytes: &Range<u64>) -> Result<&[u8]> {
        let left = bytes.end - bytes.start;
        if !self.loaded.contains(&bytes.start) || self.loaded.end - bytes.start < left.min(10) {
            let count = left.min(self.buffer.len() as u64);
            self.source
                .read_exact_at(bytes.start, &mut self.buffer[..count as usize])?;
            self.loaded = bytes.start..bytes.start + count;
        }
        let from = (bytes.start - self.loaded.start) as usize;
        let to = (bytes.end.min(self.loaded.end) - self.loaded.start) as usize;
        Ok(&self.buffer[from..to])
    }
}
