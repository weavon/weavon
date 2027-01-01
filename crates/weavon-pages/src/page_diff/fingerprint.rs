//! The fingerprint of the layout of a page.

use super::BoxKind;
use super::boxes::PageBox;

const SIDE: usize = 16;
/// A cell counts as filled from this part of its area.
const FILLED: f32 = 0.2;
/// A box that covers more of the page is a background.
const BACKGROUND: f32 = 0.8;

/// A 64-bit hash that is the same in each build and on each machine.
#[derive(Clone, Copy)]
pub(super) struct Hash(u64);

impl Hash {
    pub(super) const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(super) fn bytes(mut self, bytes: &[u8]) -> Self {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        // The length keeps `ab` and `c` apart from `a` and `bc`.
        self.number(bytes.len() as u64)
    }

    pub(super) fn number(mut self, number: u64) -> Self {
        let mut mixed = self.0 ^ number;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        self.0 = mixed ^ (mixed >> 31);
        self
    }

    /// A length in tenths of a point.
    pub(super) fn length(self, value: f32) -> Self {
        self.number((f64::from(value) * 10.0).round() as i64 as u64)
    }

    pub(super) fn finish(self) -> u64 {
        self.0
    }
}

/// A short summary of the layout of a page, for a visual regression check.
/// It is the same on each machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayoutFingerprint {
    content: u64,
    layout: u64,
    ink: [u16; SIDE],
}

impl LayoutFingerprint {
    pub(super) fn of(boxes: &[PageBox], (width, height): (f32, f32)) -> Self {
        let sorted = |hash: fn(&PageBox) -> u64| {
            let mut hashes: Vec<u64> = boxes.iter().map(hash).collect();
            crate::sort::sort_u64(&mut hashes);
            let all = hashes
                .iter()
                .fold(Hash::new(), |all, &hash| all.number(hash));
            all.finish()
        };
        let layout: fn(&PageBox) -> u64 = |item: &PageBox| {
            let edges = item.bbox.edges();
            let hash = Hash::new().number(item.content).number(item.style);
            edges
                .iter()
                .fold(hash, |hash, &edge| hash.length(edge))
                .finish()
        };
        Self {
            content: sorted(|item| item.content),
            layout: Hash::new()
                .number(sorted(layout))
                .length(width)
                .length(height)
                .finish(),
            ink: ink(boxes, width, height),
        }
    }

    /// `true` when the pages have the same texts, shapes, images and
    /// targets at any place and in any style.
    pub fn same_content(&self, other: &Self) -> bool {
        self.content == other.content
    }

    /// `true` when the pages have the same boxes at the same places in the
    /// same style. A place counts in tenths of a point.
    pub fn same_layout(&self, other: &Self) -> bool {
        self.layout == other.layout
    }

    /// The number of cells, of a grid of 256 cells, that have ink on only
    /// one of the pages. Annotations and boxes that fill most of the page do
    /// not count as ink.
    pub fn distance(&self, other: &Self) -> u32 {
        let rows = self.ink.iter().zip(&other.ink);
        rows.map(|(a, b)| (a ^ b).count_ones()).sum()
    }

    /// The content hash and the layout hash.
    pub fn hashes(&self) -> (u64, u64) {
        (self.content, self.layout)
    }
}

/// One bit for each cell of the page that boxes fill.
fn ink(boxes: &[PageBox], width: f32, height: f32) -> [u16; SIDE] {
    let mut rows = [0u16; SIDE];
    if !(width > 0.0 && height > 0.0) {
        return rows;
    }
    let mut filled = [[0.0f32; SIDE]; SIDE];
    let (cell_width, cell_height) = (width / SIDE as f32, height / SIDE as f32);
    for item in boxes.iter().filter(|item| item.kind != BoxKind::Annotation) {
        if item.bbox.area() > BACKGROUND * width * height {
            continue;
        }
        let [x0, y0, x1, y1] = item.bbox.edges();
        let part = |cell: usize, size: f32, low: f32, high: f32| {
            let start = cell as f32 * size;
            // A thin line fills a small part and not nothing.
            let common = high.min(start + size) - low.max(start);
            if common < 0.0 {
                0.0
            } else {
                (common / size).max(0.02)
            }
        };
        let first = |low: f32, size: f32| ((low / size).max(0.0) as usize).min(SIDE);
        let last = |high: f32, size: f32| ((high / size).max(0.0) as usize + 1).min(SIDE);
        let columns = first(x0, cell_width)..last(x1, cell_width);
        for (row, cells) in filled
            .iter_mut()
            .enumerate()
            .take(last(y1, cell_height))
            .skip(first(y0, cell_height))
        {
            let part_y = part(row, cell_height, y0, y1);
            for (column, cell) in cells.iter_mut().enumerate() {
                if columns.contains(&column) {
                    *cell += part_y * part(column, cell_width, x0, x1);
                }
            }
        }
    }
    for (row, cells) in rows.iter_mut().zip(&filled) {
        for (column, &cell) in cells.iter().enumerate() {
            if cell >= FILLED {
                *row |= 1 << column;
            }
        }
    }
    rows
}
