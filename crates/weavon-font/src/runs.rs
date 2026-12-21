//! A number for each code point, stored as runs of equal numbers.

/// The run table that `build.rs` writes.
///
/// A run is a `u16`. Its low `number_bits` bits are the number, and the other
/// bits are the offset of its first code point in its block. A block has the
/// size that those offset bits can address. `blocks` has the index of the
/// first run that starts in each block, and then the count of all runs.
pub(crate) struct RunTable {
    pub(crate) number_bits: u32,
    pub(crate) blocks: &'static [u16],
    pub(crate) runs: &'static [u16],
}

impl RunTable {
    #[inline]
    pub(crate) fn number(&self, code: u32) -> Option<usize> {
        let block_bits = u16::BITS - self.number_bits;
        let &[start, end] = self
            .blocks
            .get((code >> block_bits) as usize..)?
            .first_chunk()?;
        let start = usize::from(start);
        let offset = (code & ((1 << block_bits) - 1)) as u16;
        let next = start
            + self.runs[start..usize::from(end)]
                .partition_point(|&run| run >> self.number_bits <= offset);
        let run = self.runs.get(next.checked_sub(1)?)?;
        Some(usize::from(run & ((1 << self.number_bits) - 1)))
    }
}
