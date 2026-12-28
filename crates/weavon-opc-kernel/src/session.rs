use crate::{
    Error, Fuel, Result,
    io::{Input, Source, room},
};
use alloc::{boxed::Box, vec::Vec};
use core::{fmt, ops::Range};
use weavon_base::{BoundedBuf, BudgetError, deflate::DeflateError};

/// The most bytes that one read, one decode step or one write has.
pub(crate) const CHUNK: usize = 32 << 10;

/// The most output bytes that one byte of Deflate data gives. A match of 258
/// bytes needs at least two bits.
const MAX_RATIO: u64 = 1032;

/// What one step of a [`Codec`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Input bytes that the step consumed.
    pub read: usize,
    /// Output bytes that the step wrote.
    pub written: usize,
    /// Whether the stream is complete, with all of its output written.
    pub done: bool,
}

/// Raw Deflate streams and CRC-32 from the caller.
///
/// One stream is active at a time. A start call drops the stream before it,
/// also after an error. The crate checks the sizes, the CRC-32, the budget and
/// the end of the stream, so a codec only needs to move bytes.
pub trait Codec {
    /// Starts a stream to decode. The directory says that it has `length` bytes.
    fn start_decode(&mut self, length: u64) -> Result<()>;

    /// Decodes bytes of `input` into `output`. `last` is `true` when no input
    /// follows `input`. A step with no progress means that the stream is not
    /// valid.
    fn decode(
        &mut self,
        input: &[u8],
        last: bool,
        output: &mut [u8],
        fuel: &mut Fuel,
    ) -> Result<Progress>;

    /// Starts a stream to encode.
    fn start_encode(&mut self) -> Result<()>;

    /// Encodes bytes of `input` into `output`. `input` is all of the input that
    /// is left, so the codec completes the stream when `input` is empty.
    fn encode(&mut self, input: &[u8], output: &mut [u8], fuel: &mut Fuel) -> Result<Progress>;

    /// Starts a CRC-32.
    fn start_crc32(&mut self);

    /// Adds `data` and returns the CRC-32 of all bytes since the start.
    fn crc32(&mut self, data: &[u8]) -> u32;
}

impl<C: Codec + ?Sized> Codec for &mut C {
    fn start_decode(&mut self, length: u64) -> Result<()> {
        (**self).start_decode(length)
    }
    fn decode(
        &mut self,
        input: &[u8],
        last: bool,
        output: &mut [u8],
        fuel: &mut Fuel,
    ) -> Result<Progress> {
        (**self).decode(input, last, output, fuel)
    }
    fn start_encode(&mut self) -> Result<()> {
        (**self).start_encode()
    }
    fn encode(&mut self, input: &[u8], output: &mut [u8], fuel: &mut Fuel) -> Result<Progress> {
        (**self).encode(input, output, fuel)
    }
    fn start_crc32(&mut self) {
        (**self).start_crc32();
    }
    fn crc32(&mut self, data: &[u8]) -> u32 {
        (**self).crc32(data)
    }
}

pub(crate) type Emit<'e> = dyn FnMut(&[u8], &mut Fuel) -> Result<()> + 'e;

/// The budget, the codec, the stop check and the scratch buffers of one
/// document operation.
///
/// Pass one session through all the steps of the operation. The buffers for the
/// input and the output hold one chunk each. The buffer for compressed data grows
/// to the size of the largest changed part.
pub struct Session<'c> {
    /// The budget. Nothing gives fuel back.
    pub fuel: Fuel,
    codec: Box<dyn Codec + 'c>,
    stop: Option<&'c mut dyn FnMut() -> bool>,
    pub(crate) input: BoundedBuf,
    output: BoundedBuf,
    pub(crate) packed: BoundedBuf,
}

impl fmt::Debug for Session<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("fuel", &self.fuel)
            .finish_non_exhaustive()
    }
}

/// How the archive stores the content of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packed {
    Stored,
    Deflated(usize),
}

/// The compressed content of an entry and the values that it must have.
#[derive(Debug, Clone)]
pub(crate) struct Content {
    pub(crate) range: Range<u64>,
    pub(crate) deflated: bool,
    pub(crate) length: u64,
    pub(crate) crc: u32,
}

impl<'c> Session<'c> {
    /// Starts an operation with a budget and a codec.
    pub fn new(fuel: Fuel, codec: impl Codec + 'c) -> Self {
        Self {
            fuel,
            codec: Box::new(codec),
            stop: None,
            input: BoundedBuf::new(),
            output: BoundedBuf::new(),
            packed: BoundedBuf::new(),
        }
    }

    /// Asks `stop` before each entry and each chunk. When it returns `true`, the
    /// operation fails with [`Error::Stopped`].
    #[must_use]
    pub fn with_stop(mut self, stop: &'c mut dyn FnMut() -> bool) -> Self {
        self.stop = Some(stop);
        self
    }

    pub(crate) fn checkpoint(&mut self, work: usize) -> Result<()> {
        if self.stop.as_mut().is_some_and(|stop| stop()) {
            return Err(Error::Stopped);
        }
        self.fuel.step(work)?;
        Ok(())
    }

    pub(crate) fn crc32(&mut self, data: &[u8]) -> u32 {
        self.codec.start_crc32();
        self.codec.crc32(data)
    }

    /// Gives `emit` the bytes of `range` and returns their CRC-32 when `check` is
    /// `true`.
    fn walk(
        &mut self,
        source: Source<'_>,
        range: Range<u64>,
        check: bool,
        emit: &mut Emit<'_>,
    ) -> Result<u32> {
        let mut input = Input::new(source, range);
        let mut crc = 0;
        self.codec.start_crc32();
        while !input.is_empty() {
            self.checkpoint(1)?;
            let (chunk, _) = input.chunk(&mut self.input, &mut self.fuel)?;
            self.fuel.step(chunk.len())?;
            if check {
                crc = self.codec.crc32(chunk);
            }
            emit(chunk, &mut self.fuel)?;
            input.consume(chunk.len());
        }
        Ok(crc)
    }

    pub(crate) fn copy(
        &mut self,
        source: Source<'_>,
        range: Range<u64>,
        emit: &mut Emit<'_>,
    ) -> Result<()> {
        self.walk(source, range, false, emit).map(drop)
    }

    pub(crate) fn decode(
        &mut self,
        source: Source<'_>,
        content: &Content,
        emit: &mut Emit<'_>,
    ) -> Result<()> {
        let crc = if content.deflated {
            self.inflate(source, content, emit)?
        } else {
            self.walk(source, content.range.clone(), true, emit)?
        };
        if crc != content.crc {
            return Err(Error::Crc);
        }
        Ok(())
    }

    fn inflate(
        &mut self,
        source: Source<'_>,
        content: &Content,
        emit: &mut Emit<'_>,
    ) -> Result<u32> {
        let mut input = Input::new(source, content.range.clone());
        let window = content.length.clamp(1, CHUNK as u64) as usize;
        room(&mut self.output, window, &mut self.fuel)?;
        self.codec.start_decode(content.length)?;
        self.codec.start_crc32();
        let mut total = 0u64;
        let crc = loop {
            self.checkpoint(1)?;
            let (chunk, last) = input.chunk(&mut self.input, &mut self.fuel)?;
            let output = &mut self.output[..window];
            let step = self.codec.decode(chunk, last, output, &mut self.fuel)?;
            let output = output.get(..step.written).ok_or(Error::Size)?;
            if step.read > chunk.len() {
                return Err(Error::Size);
            }
            let stalled = step.read == 0 && step.written == 0;
            self.fuel.step(step.read)?;
            self.fuel.step(step.written)?;
            total = total
                .checked_add(step.written as u64)
                .filter(|&total| total <= content.length)
                .ok_or(Error::Size)?;
            let crc = self.codec.crc32(output);
            emit(output, &mut self.fuel)?;
            input.consume(step.read);
            if step.done {
                break crc;
            }
            if stalled {
                return Err(DeflateError::Truncated.into());
            }
        };
        if !input.is_empty() {
            return Err(DeflateError::TrailingData.into());
        }
        if total != content.length {
            return Err(Error::Size);
        }
        Ok(crc)
    }

    /// Compresses `data` into the start of [`Session::packed`]. It stops as soon
    /// as the result is not smaller than `data`.
    pub(crate) fn pack(&mut self, data: &[u8]) -> Result<Packed> {
        if data.is_empty() {
            return Ok(Packed::Stored);
        }
        let mut rest = data;
        let mut used = 0;
        self.codec.start_encode()?;
        while let Some(left) = data.len().checked_sub(used).filter(|&n| n != 0) {
            self.checkpoint(1)?;
            let end = used + left.min(CHUNK);
            room(&mut self.packed, end, &mut self.fuel)?;
            let output = &mut self.packed[used..end];
            let step = self.codec.encode(rest, output, &mut self.fuel)?;
            if step.written > output.len() {
                return Err(Error::Size);
            }
            rest = rest.get(step.read..).ok_or(Error::Size)?;
            used += step.written;
            self.fuel.step(step.read)?;
            self.fuel.step(step.written)?;
            if step.done && used < data.len() {
                return Ok(Packed::Deflated(used));
            }
            if step.read == 0 && step.written == 0 {
                return Err(DeflateError::Truncated.into());
            }
        }
        Ok(Packed::Stored)
    }

    pub(crate) fn collect(
        &mut self,
        capacity: usize,
        run: impl FnOnce(&mut Self, &mut Emit<'_>) -> Result<()>,
    ) -> Result<Vec<u8>> {
        let mut out = BoundedBuf::new();
        out.try_reserve_exact(capacity, &mut self.fuel)?;
        run(self, &mut |chunk, fuel| {
            Ok(out.extend_from_slice(chunk, fuel)?)
        })?;
        Ok(out.into_vec())
    }
}

impl Content {
    /// Returns the length as a buffer size. The compressed data must be able to
    /// give that many bytes.
    pub(crate) fn capacity(&self) -> Result<usize> {
        let packed = self.range.end - self.range.start;
        if self.deflated && self.length > packed.saturating_mul(MAX_RATIO) {
            return Err(Error::Size);
        }
        usize::try_from(self.length).map_err(|_| BudgetError::BytesExhausted.into())
    }
}
