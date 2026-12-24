//! A number for each code point, stored as runs of equal numbers.

use std::sync::OnceLock;

/// Reads numbers from a stream of bits, the highest bit of a byte first.
pub(crate) struct Bits {
    bytes: &'static [u8],
    at: usize,
}

impl Bits {
    pub(crate) const fn new(bytes: &'static [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// After the end of the stream, each bit is 1, so that a number always
    /// ends.
    fn bit(&mut self) -> u32 {
        let byte = self.bytes.get(self.at / 8).copied().unwrap_or(0xFF);
        let bit = byte << (self.at % 8) >> 7;
        self.at += 1;
        u32::from(bit)
    }

    /// Reads a number in the exponential Golomb code of the order `low`. The
    /// code of a number below `1 << low` has `low + 1` bits.
    pub(crate) fn number(&mut self, low: u32) -> u32 {
        let mut width = low;
        while self.bit() == 0 {
            width += 1;
        }
        let value = (0..width).fold(1, |value, _| value << 1 | self.bit());
        value - (1 << low)
    }

    /// Reads a signed number: 0, -1, 1, -2, 2 and so on.
    pub(crate) fn signed(&mut self, low: u32) -> i32 {
        let number = self.number(low).cast_signed();
        (number >> 1) ^ -(number & 1)
    }
}

/// The byte values, with the values of the last uses first. The value 255 is
/// the first one at the start, so that the first run can have the number 0.
pub(crate) struct Recent([u8; 256]);

impl Recent {
    pub(crate) fn new() -> Self {
        Self(std::array::from_fn(|at| (at as u8).wrapping_sub(1)))
    }

    /// Returns the value at `index` and moves the value to the front.
    pub(crate) fn take(&mut self, index: usize) -> u8 {
        let used = &mut self.0[..=index];
        used.rotate_right(1);
        used[0]
    }
}

/// Calls `run` with the length and the number of each run of a stream. The
/// stream has the count of runs, and then for each run its length and the
/// index of its number in [`Recent`]. Two runs side by side have different
/// numbers, so the index is at least 1.
pub(crate) fn each_run(packed: &'static [u8], mut run: impl FnMut(u32, u8)) {
    let mut bits = Bits::new(packed);
    let mut recent = Recent::new();
    for _ in 0..bits.number(0) {
        let length = bits.number(1) + 1;
        run(length, recent.take(bits.number(0) as usize + 1));
    }
}

pub(crate) const NUMBER_BITS: u32 = 7;
const BLOCK_BITS: u32 = u16::BITS - NUMBER_BITS;

/// A table of runs for all code points, from the packed form that `build.rs`
/// writes.
pub(crate) struct RunTable {
    packed: &'static [u8],
    runs: OnceLock<Runs>,
}

impl RunTable {
    pub(crate) const fn new(packed: &'static [u8]) -> Self {
        Self {
            packed,
            runs: OnceLock::new(),
        }
    }

    pub(crate) fn runs(&self) -> &Runs {
        self.runs.get_or_init(|| Runs::unpack(self.packed))
    }
}

/// The runs of a [`RunTable`] in a form with a fast search.
///
/// A run is a `u16`. Its low `NUMBER_BITS` bits are the number, and the other
/// bits are the offset of its first code point in its block of
/// `1 << BLOCK_BITS` code points. `blocks` has the index of the first run that
/// starts in each block, and then the count of all runs.
pub(crate) struct Runs {
    blocks: Vec<u16>,
    runs: Vec<u16>,
}

impl Runs {
    fn unpack(packed: &'static [u8]) -> Self {
        let mut blocks = Vec::new();
        let mut runs = Vec::new();
        let mut code = 0;
        each_run(packed, |length, number| {
            blocks.resize((code >> BLOCK_BITS) as usize + 1, runs.len() as u16);
            let offset = code % (1 << BLOCK_BITS);
            runs.push((offset as u16) << NUMBER_BITS | u16::from(number));
            code += length;
        });
        blocks.resize((code >> BLOCK_BITS) as usize + 2, runs.len() as u16);
        Self { blocks, runs }
    }

    #[inline]
    pub(crate) fn number(&self, code: u32) -> usize {
        let number = |code: u32| {
            let block = (code >> BLOCK_BITS) as usize;
            let start = usize::from(*self.blocks.get(block)?);
            let end = usize::from(*self.blocks.get(block + 1)?);
            let offset = (code % (1 << BLOCK_BITS)) as u16;
            let next =
                start + self.runs[start..end].partition_point(|&run| run >> NUMBER_BITS <= offset);
            self.runs.get(next.checked_sub(1)?)
        };
        number(code).map_or(0, |run| usize::from(run % (1 << NUMBER_BITS)))
    }
}
