//! A number for each code point, stored as runs of equal numbers.

use std::sync::OnceLock;

pub(crate) struct BitReader {
    bytes: &'static [u8],
    at: usize,
}

impl BitReader {
    pub(crate) const fn new(bytes: &'static [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn bit(&mut self) -> u32 {
        const AFTER_THE_END: u8 = 0xFF;
        let byte = self.bytes.get(self.at / 8);
        let byte = byte.copied().unwrap_or(AFTER_THE_END);
        let bit = byte << (self.at % 8) >> 7;
        self.at += 1;
        u32::from(bit)
    }

    pub(crate) fn exp_golomb(&mut self, low: u32) -> u32 {
        let mut width = low;
        while self.bit() == 0 {
            width += 1;
        }
        let value = (0..width).fold(1, |value, _| value << 1 | self.bit());
        value - (1 << low)
    }

    pub(crate) fn zigzag(&mut self, low: u32) -> i32 {
        let number = self.exp_golomb(low).cast_signed();
        (number >> 1) ^ -(number & 1)
    }
}

pub(crate) struct MoveToFront([u8; 256]);

impl MoveToFront {
    pub(crate) fn new() -> Self {
        Self(std::array::from_fn(|at| (at as u8).wrapping_sub(1)))
    }

    pub(crate) fn take(&mut self, index: usize) -> u8 {
        let used = &mut self.0[..=index];
        used.rotate_right(1);
        used[0]
    }
}

pub(crate) fn each_run(packed: &'static [u8], mut run: impl FnMut(u32, u8)) {
    let mut bits = BitReader::new(packed);
    let mut recent = MoveToFront::new();
    for _ in 0..bits.exp_golomb(0) {
        let length = bits.exp_golomb(1) + 1;
        run(length, recent.take(bits.exp_golomb(0) as usize + 1));
    }
}

pub(crate) const NUMBER_BITS: u32 = 7;
const BLOCK_BITS: u32 = u16::BITS - NUMBER_BITS;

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
