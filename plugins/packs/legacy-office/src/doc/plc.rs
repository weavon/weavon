use crate::bytes::u32_at;

use super::fib::Span;

/// A `PLC`. It has `n + 1` positions in increasing order and `n` items. The
/// item `i` is for the range from the position `i` to the next one.
#[derive(Debug, Clone, Copy)]
pub(super) struct Plc<'a> {
    positions: &'a [[u8; 4]],
    items: &'a [u8],
    item_size: usize,
}

impl<'a> Plc<'a> {
    pub(super) fn new(bytes: &'a [u8], item_size: usize) -> Self {
        let len = bytes.len().saturating_sub(4) / (4 + item_size);
        Self::with_len(bytes, len, item_size)
    }

    pub(super) fn with_len(bytes: &'a [u8], len: usize, item_size: usize) -> Self {
        let parts = bytes
            .split_at_checked((len + 1) * 4)
            .filter(|(_, items)| items.len() >= len * item_size);
        let (positions, items) = parts.unwrap_or_default();
        Plc {
            positions: positions.as_chunks().0,
            items,
            item_size,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.positions.len().saturating_sub(1)
    }

    pub(super) fn position(&self, number: usize) -> Option<u32> {
        self.positions
            .get(number)
            .map(|&bytes| u32::from_le_bytes(bytes))
    }

    pub(super) fn range(&self, number: usize) -> Option<Span> {
        Some(Span {
            start: self.position(number)?,
            end: self.position(number + 1)?,
        })
    }

    pub(super) fn item(&self, number: usize) -> Option<&'a [u8]> {
        let at = number * self.item_size;
        self.items.get(at..at + self.item_size)
    }

    pub(super) fn item_u32(&self, number: usize) -> Option<u32> {
        u32_at(self.item(number)?, 0)
    }

    pub(super) fn find(&self, position: u32) -> Option<usize> {
        let after = self
            .positions
            .partition_point(|&bytes| u32::from_le_bytes(bytes) <= position);
        let number = after.checked_sub(1)?;
        (number < self.len()).then_some(number)
    }
}
