//! Bidirectional levels and line break opportunities from the Unicode 18.0 data files.
pub(crate) mod bidi;
mod data;
pub(crate) mod lines;

pub(crate) use data::{Bidi, bidi as bidi_class};

fn lookup(table: &[u8], c: char) -> usize {
    let (pages, ranges) = table.split_at(514);
    let page = |at: usize| usize::from(u16::from_le_bytes([pages[2 * at], pages[2 * at + 1]]));
    let ranges = ranges.as_chunks::<4>().0;
    let block = c as usize >> 8;
    let (first, last) = if block < 256 {
        (page(block), page(block + 1) + 1)
    } else {
        (page(256), ranges.len())
    };
    let below = ranges[first..last]
        .partition_point(|range| u32::from_le_bytes(*range) >> 8 <= u32::from(c));
    usize::from(ranges[first + below - 1][0])
}
