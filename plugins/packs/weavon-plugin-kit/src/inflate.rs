//! Decompression of the deflate data (RFC 1951) of an archive from
//! `Archive::open`, which has no budget for the usual steps.

use weavon_plugin_sdk::Failure;
use zlib_rs::{Inflate, InflateFlush, Status};

use crate::work::{Work, check_fuel};

const WINDOW_BITS: u8 = 15;

/// The measured fuel of a block that has its own codes and no data, for each of
/// its bytes. No other type of block uses more.
const UNITS_PER_BYTE: u64 = 3_100;
/// The measured fuel of a block with the largest codes.
const UNITS_PER_BLOCK: u64 = 160_000;
/// The measured fuel of the steps around a block.
const UNITS_PER_STEP: u64 = 20_000;
/// The measured fuel of a block that is shorter than one byte.
const MIN_UNITS: u64 = 1_000;
/// The measured fuel of each byte that the shortest copy gives. No other copy
/// uses more, and a byte without a copy uses less.
const UNITS_PER_WRITTEN_BYTE: u64 = 122;
/// The largest number of bytes that one byte of the data gives.
const MAX_RATIO: usize = 1_032;
/// The largest number of bytes that one step writes. A small number keeps the
/// question for fuel near the use of a usual entry.
const MAX_WRITTEN: usize = 8 << 10;

/// The result of [`Inflater::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Step {
    /// The number of bytes that the step read.
    pub(crate) taken: usize,
    /// The number of bytes that the step wrote.
    pub(crate) written: usize,
    /// Tells whether the data ends here.
    pub(crate) is_end: bool,
}

/// Decompresses one deflate stream. A usual entry has one block or few blocks. So
/// the first block is free, and each other block spends from a [`Work`].
pub(crate) struct Inflater {
    state: Inflate,
    work: Work,
    is_first: bool,
    /// The number of bytes that the steps read from the current block.
    taken: usize,
}

impl Inflater {
    pub(crate) fn new(work: &Work) -> Self {
        Inflater {
            state: Inflate::new(false, WINDOW_BITS),
            work: work.clone(),
            is_first: true,
            taken: 0,
        }
    }

    /// Decompresses `input` to the end of a block, to the end of `input` or
    /// `output`, or until the step wrote [`MAX_WRITTEN`] bytes. An empty `input`
    /// tells that the data has no more bytes.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for data that breaks its format or ends too
    /// early, and [`Failure::Limit`] for an empty `output` or when the budget
    /// is too small.
    pub(crate) fn step(&mut self, input: &[u8], output: &mut [u8]) -> Result<Step, Failure> {
        if output.is_empty() {
            return Err(Failure::Limit);
        }
        let room = output.len().min(MAX_WRITTEN);
        let output = output.get_mut(..room).ok_or(Failure::Limit)?;
        let written = room.min(input.len().saturating_mul(MAX_RATIO)) as u64;
        check_fuel(UNITS_PER_STEP + UNITS_PER_BLOCK + written * UNITS_PER_WRITTEN_BYTE)?;
        let flush = if input.is_empty() {
            InflateFlush::NoFlush
        } else {
            InflateFlush::Block
        };
        let (read, wrote) = (self.state.total_in(), self.state.total_out());
        let status = self.state.decompress(input, output, flush);
        let status = status.map_err(|_| Failure::Malformed)?;
        let step = Step {
            taken: (self.state.total_in() - read) as usize,
            written: (self.state.total_out() - wrote) as usize,
            is_end: status == Status::StreamEnd,
        };
        if input.is_empty() && step.written == 0 && !step.is_end {
            return Err(Failure::Malformed);
        }
        self.taken += step.taken;
        if step.written < room {
            let taken = std::mem::take(&mut self.taken) as u64;
            if !std::mem::take(&mut self.is_first) {
                let units = (taken * UNITS_PER_BYTE).clamp(MIN_UNITS, UNITS_PER_BLOCK);
                self.work.spend(1, units)?;
            }
        }
        Ok(step)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;

    /// Gives `data` to `inflater` in pieces of `piece` bytes.
    fn inflate(mut inflater: Inflater, data: &[u8], piece: usize) -> Result<Vec<u8>, Failure> {
        let (mut out, mut read) = (Vec::new(), 0);
        loop {
            let rest = data.get(read..).unwrap_or_default();
            let mut room = [0; 64];
            let step = inflater.step(rest.get(..piece).unwrap_or(rest), &mut room)?;
            read += step.taken;
            out.extend_from_slice(room.get(..step.written).unwrap_or_default());
            if step.is_end {
                return Ok(out);
            }
        }
    }

    fn blocks(texts: &[&str]) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        for text in texts {
            encoder.write_all(text.as_bytes()).unwrap();
            encoder.flush().unwrap();
        }
        encoder.finish().unwrap()
    }

    #[test]
    fn data_of_many_blocks_in_pieces_of_each_size() {
        let text = "one two three ".repeat(40);
        let data = blocks(&["first ", &text, "last"]);
        let want = format!("first {text}last").into_bytes();
        for piece in [1, 2, 7, data.len()] {
            let out = inflate(Inflater::new(&Work::default()), &data, piece);
            assert_eq!(out, Ok(want.clone()), "pieces of {piece}");
        }
    }

    #[test]
    fn data_that_ends_too_early_is_malformed() {
        let data = blocks(&["first ", "last"]);
        for len in 0..data.len() {
            let data = data.get(..len).unwrap();
            let out = inflate(Inflater::new(&Work::default()), data, len);
            assert_eq!(out, Err(Failure::Malformed), "{len} bytes");
        }
    }

    #[test]
    fn empty_blocks_above_the_budget_are_a_limit() {
        let mut data = [0, 0, 0, 0xFF, 0xFF].repeat(20_000);
        data.extend(blocks(&["text"]));
        let out = inflate(Inflater::new(&Work::default()), &data, data.len());
        assert_eq!(out, Err(Failure::Limit));
    }

    #[test]
    fn an_empty_output_is_a_limit() {
        let step = Inflater::new(&Work::default()).step(&blocks(&["text"]), &mut []);
        assert_eq!(step, Err(Failure::Limit));
    }
}
