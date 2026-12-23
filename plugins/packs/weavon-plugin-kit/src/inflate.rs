//! Decompression of deflate data (RFC 1951) and of gzip members (RFC 1952).

use weavon_plugin_sdk::Failure;
use zlib_rs::{Inflate, InflateFlush, Status};

use crate::work::Work;

const WINDOW_BITS: u8 = 15;
const GZIP: u8 = 16;

/// The measured fuel of a block that has its own codes and no data, for each of
/// its bytes. No other type of block uses more.
pub(crate) const UNITS_PER_BYTE: u64 = 3_100;
/// The measured fuel of a block with the largest codes.
pub const UNITS_PER_BLOCK: u64 = 160_000;
/// The measured fuel of a block that is shorter than one byte.
const MIN_UNITS: u64 = 1_000;
const UNITS_PER_HEADER_BYTE: u64 = 20;

/// The result of [`Inflater::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The number of bytes that the step read.
    pub taken: usize,
    /// The number of bytes that the step wrote.
    pub written: usize,
    /// Tells whether the data ends here.
    pub is_end: bool,
}

/// Decompresses one deflate stream or one gzip member. Each step spends from a
/// [`Work`]. The caller spends the fuel of a first block that has data.
pub struct Inflater {
    state: Inflate,
    work: Work,
    is_first: bool,
}

impl Inflater {
    fn new(has_header: bool, window_bits: u8, work: &Work) -> Self {
        Inflater {
            state: Inflate::new(has_header, window_bits),
            work: work.clone(),
            is_first: true,
        }
    }

    /// Reads deflate data with no header.
    pub fn raw(work: &Work) -> Self {
        Self::new(false, WINDOW_BITS, work)
    }

    /// Reads one gzip member and checks its CRC-32 and its length.
    pub fn gzip(work: &Work) -> Self {
        Self::new(true, WINDOW_BITS + GZIP, work)
    }

    /// Decompresses `input` to the end of a block, or to the end of `input` or
    /// `output`. An empty `input` tells that the data has no more bytes.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for data that breaks its format or ends too
    /// early, and [`Failure::Limit`] for an empty `output` or when the budget
    /// is too small.
    pub fn step(&mut self, input: &[u8], output: &mut [u8]) -> Result<Step, Failure> {
        if output.is_empty() {
            return Err(Failure::Limit);
        }
        let flush = if input.is_empty() {
            InflateFlush::NoFlush
        } else {
            InflateFlush::Block
        };
        // The header of a gzip member can be as long as the data, so a step reads
        // only the part of the header that the budget permits.
        let most = (self.work.left() / UNITS_PER_HEADER_BYTE).max(1);
        let input = match input.get(..most as usize) {
            Some(first) if self.is_first => first,
            _ => input,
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
        // The step that ends the header stops there.
        let is_first = self.is_first;
        self.is_first = is_first && step.written == 0 && step.taken == input.len();
        let taken = step.taken as u64;
        self.work.spend(
            1,
            match (is_first, step.written) {
                (true, 0) => taken * UNITS_PER_HEADER_BYTE,
                (true, _) => 0,
                (false, _) => (taken * UNITS_PER_BYTE).clamp(MIN_UNITS, UNITS_PER_BLOCK),
            },
        )?;
        Ok(step)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder};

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

    fn member(text: &str) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn data_of_many_blocks_in_pieces_of_each_size() {
        let text = "one two three ".repeat(40);
        let data = blocks(&["first ", &text, "last"]);
        let want = format!("first {text}last").into_bytes();
        for piece in [1, 2, 7, data.len()] {
            let out = inflate(Inflater::raw(&Work::default()), &data, piece);
            assert_eq!(out, Ok(want.clone()), "pieces of {piece}");
        }
    }

    #[test]
    fn data_that_ends_too_early_is_malformed() {
        let data = blocks(&["first ", "last"]);
        for len in 0..data.len() {
            let data = data.get(..len).unwrap();
            let out = inflate(Inflater::raw(&Work::default()), data, len);
            assert_eq!(out, Err(Failure::Malformed), "{len} bytes");
        }
    }

    #[test]
    fn a_gzip_member_with_a_wrong_checksum_is_malformed() {
        let mut data = member("text");
        let gzip = |data: &[u8]| inflate(Inflater::gzip(&Work::default()), data, 3);
        assert_eq!(gzip(&data), Ok(b"text".to_vec()));
        let checksum = data.len() - 8;
        data[checksum] ^= 1;
        assert_eq!(gzip(&data), Err(Failure::Malformed));
    }

    #[test]
    fn empty_blocks_above_the_budget_are_a_limit() {
        let mut data = [0, 0, 0, 0xFF, 0xFF].repeat(20_000);
        data.extend(blocks(&["text"]));
        let out = inflate(Inflater::raw(&Work::default()), &data, data.len());
        assert_eq!(out, Err(Failure::Limit));
    }

    #[test]
    fn an_empty_output_is_a_limit() {
        let step = Inflater::raw(&Work::default()).step(&blocks(&["text"]), &mut []);
        assert_eq!(step, Err(Failure::Limit));
    }
}
