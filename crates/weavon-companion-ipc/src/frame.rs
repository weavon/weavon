//! One exact frame per slice or incremental decoder.

use crate::{Error, Result};
use alloc::vec::Vec;
use weavon_base::{
    BudgetError, Fuel,
    json::{JsonRef, JsonValue},
    try_reserve_exact,
};

/// Length of the two little-endian size fields.
pub const PREFIX: usize = 12;
/// Maximum UTF-8 header size in bytes.
pub const MAX_HEADER: usize = 4096;
/// Maximum byte length of an editor result.
pub const EDITOR_MAX_BODY: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Layout {
    header_end: usize,
    total: usize,
}

impl Layout {
    fn checked(header: usize, body: u64, grant: u64) -> Result<Self> {
        if !(1..=MAX_HEADER).contains(&header) {
            return Err(Error::HeaderLength);
        }
        if body > grant {
            return Err(Error::BodyLimit);
        }
        let header_end = PREFIX + header;
        let total = usize::try_from(body)
            .ok()
            .and_then(|n| header_end.checked_add(n))
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or(Error::Overflow)?;
        Ok(Self { header_end, total })
    }

    fn read(input: &[u8], grant: u64) -> Result<Self> {
        let (h, tail) = input.split_first_chunk::<4>().ok_or(Error::Truncated)?;
        let b = tail.first_chunk::<8>().ok_or(Error::Truncated)?;
        Self::checked(
            u32::from_le_bytes(*h) as usize,
            u64::from_le_bytes(*b),
            grant,
        )
    }
}

/// The original bytes and parsed header of a single validated frame.
#[derive(Debug)]
pub struct Frame<B> {
    wire: B,
    header_end: usize,
    /// The parsed header.
    json: JsonValue,
}

impl<B: AsRef<[u8]>> Frame<B> {
    /// The original JSON header bytes.
    pub fn header(&self) -> &[u8] {
        &self.wire.as_ref()[PREFIX..self.header_end]
    }

    /// The parsed header.
    pub fn json(&self) -> JsonRef<'_> {
        self.json.root()
    }

    /// The raw payload after the header.
    pub fn body(&self) -> &[u8] {
        &self.wire.as_ref()[self.header_end..]
    }

    /// Recover the complete encoded frame.
    pub fn into_wire(self) -> B {
        self.wire
    }
}

/// Check and borrow exactly one frame.
pub fn decode_frame<'a>(
    wire: &'a [u8],
    max_body_grant: u64,
    fuel: &mut Fuel,
) -> Result<Frame<&'a [u8]>> {
    let Layout { header_end, total } = Layout::read(wire, max_body_grant)?;
    if wire.len() != total {
        return Err(if wire.len() < total {
            Error::Truncated
        } else {
            Error::TrailingData
        });
    }
    fuel.step(total)?;
    let json = JsonValue::parse_bytes(&wire[PREFIX..header_end], fuel)?;
    Ok(Frame {
        wire,
        header_end,
        json,
    })
}

/// Build a frame after checking the JSON and limits.
pub fn encode_frame(
    header: &[u8],
    body: &[u8],
    max_body_grant: u64,
    fuel: &mut Fuel,
) -> Result<Vec<u8>> {
    let len = Layout::checked(header.len(), body.len() as u64, max_body_grant)?.total;
    fuel.step(len)?;
    JsonValue::parse_bytes(header, fuel)?;
    let mut wire = Vec::new();
    try_reserve_exact(&mut wire, len, fuel)?;
    wire.extend_from_slice(&(header.len() as u32).to_le_bytes());
    wire.extend_from_slice(&(body.len() as u64).to_le_bytes());
    wire.extend_from_slice(header);
    wire.extend_from_slice(body);
    Ok(wire)
}

/// Feed exactly one frame. An error invalidates this decoder, including a
/// trailing byte supplied after a complete frame.
pub struct FrameDecoder<'f> {
    /// Limits for this job.
    grant: u64,
    fuel: &'f mut Fuel,
    head: [u8; PREFIX + MAX_HEADER],
    used: usize,
    layout: Option<Layout>,
    /// The parsed header.
    json: Option<JsonValue>,
    wire: Vec<u8>,
    error: Option<Error>,
}

impl<'f> FrameDecoder<'f> {
    /// Start a decoder with a body limit and a shared budget.
    pub fn new(max_body_grant: u64, fuel: &'f mut Fuel) -> Self {
        Self {
            grant: max_body_grant,
            fuel,
            head: [0; PREFIX + MAX_HEADER],
            used: 0,
            layout: None,
            json: None,
            wire: Vec::new(),
            error: None,
        }
    }

    /// Supply the next contiguous piece of a frame.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<()> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let result = self.append(chunk);
        self.error = result.err();
        result
    }

    fn append(&mut self, mut chunk: &[u8]) -> Result<()> {
        if self.used < PREFIX {
            let n = chunk.len().min(PREFIX - self.used);
            self.head[self.used..self.used + n].copy_from_slice(&chunk[..n]);
            self.used += n;
            chunk = &chunk[n..];
            if self.used < PREFIX {
                return Ok(());
            }
            let layout = Layout::read(&self.head, self.grant)?;
            self.fuel.step(layout.total)?;
            if layout.total > self.fuel.bytes_left() {
                return Err(BudgetError::BytesExhausted.into());
            }
            self.layout = Some(layout);
        }
        let Layout { header_end, total } = self.layout.ok_or(Error::Truncated)?;
        if chunk.len() > total - self.used {
            return Err(Error::TrailingData);
        }
        if self.used < header_end {
            let n = chunk.len().min(header_end - self.used);
            self.head[self.used..self.used + n].copy_from_slice(&chunk[..n]);
            self.used += n;
            chunk = &chunk[n..];
            if self.used < header_end {
                return Ok(());
            }
            self.json = Some(JsonValue::parse_bytes(
                &self.head[PREFIX..header_end],
                self.fuel,
            )?);
            if total > self.fuel.bytes_left() {
                return Err(BudgetError::BytesExhausted.into());
            }
        }
        self.used += chunk.len();
        if self.used > self.wire.capacity() {
            let target = self
                .used
                .max(self.wire.capacity().saturating_mul(2).min(total));
            let more = target - self.wire.len();
            try_reserve_exact(&mut self.wire, more, self.fuel)?;
        }
        if self.wire.is_empty() {
            self.wire.extend_from_slice(&self.head[..header_end]);
        }
        self.wire.extend_from_slice(chunk);
        Ok(())
    }

    /// Whether the decoder has received exactly one whole frame.
    pub fn is_complete(&self) -> bool {
        self.error.is_none() && self.layout.is_some_and(|layout| self.used == layout.total)
    }

    /// Reject a short or invalid frame and return the validated bytes.
    pub fn finish(self) -> Result<Frame<Vec<u8>>> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let layout = self
            .layout
            .filter(|l| self.used == l.total)
            .ok_or(Error::Truncated)?;
        Ok(Frame {
            wire: self.wire,
            header_end: layout.header_end,
            json: self.json.ok_or(Error::Truncated)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_and_one_byte_header() -> Result<()> {
        let mut fuel = Fuel::new(4096, 4096, 5);
        let wire = encode_frame(b"0", b"\0\xff", 2, &mut fuel)?;
        assert_eq!(wire, b"\x01\0\0\0\x02\0\0\0\0\0\0\x000\0\xff");
        assert_eq!(decode_frame(&wire, 2, &mut fuel)?.body(), b"\0\xff");
        Ok(())
    }
}
