//! Packed string tables: `tools/rust_pack.py` writes them.
//!
//! A packed table keeps all its strings in one `&str` constant, the text of
//! the table. Each string of a row is a [`Span`] of that text. The rows hold
//! no pointers, so the loader does not rebase them at start.

use super::name_filter::Key;

/// A string of a packed table: its start and end byte offsets in the text of the table.
pub(super) type Span = (u16, u16);

/// Returns the string of `span` in `text`.
///
/// The tests of each table check that each span is a valid range of its text.
pub(super) fn text(text: &'static str, (start, end): Span) -> &'static str {
    text.get(usize::from(start)..usize::from(end))
        .unwrap_or_default()
}

/// Reads counts, varints, and byte slices from build-packed cold blobs.
pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    pub(super) fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    pub(super) fn count(&mut self) -> Option<usize> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        usize::try_from(u32::from_le_bytes(*head)).ok()
    }

    pub(super) fn varint(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7F).checked_shl(shift)?;
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    pub(super) fn char(&mut self) -> Option<char> {
        char::from_u32(self.varint()?)
    }
}

/// Returns `true` when the low 16 bits of `c` are in one of the sorted `runs`.
///
/// Each run stores its first code as a little-endian u16 followed by the count of remaining codes.
pub(super) fn in_runs(runs: &[[u8; 3]], c: char) -> bool {
    let code = c as u16;
    let after = runs.partition_point(|&[low, high, _]| u16::from_le_bytes([low, high]) <= code);
    after
        .checked_sub(1)
        .and_then(|index| runs.get(index))
        .is_some_and(|&[low, high, more]| code - u16::from_le_bytes([low, high]) <= u16::from(more))
}

/// The names of a compressed table, in the format of [`Key`].
pub(super) struct NameFilter {
    data: &'static [u8],
    columns: usize,
    size: usize,
}

impl NameFilter {
    pub(super) const fn new(data: &'static [u8], columns: usize) -> Self {
        Self {
            data,
            columns,
            size: data.len() / columns,
        }
    }

    /// Returns `false` for most names that are not in the table.
    pub(super) fn may_have(&self, name: &str) -> bool {
        let key = Key::new(name, self.size);
        (0..self.columns).all(|column| {
            self.data
                .get(column * self.size + key.start..)
                .and_then(|rest| rest.first_chunk())
                .is_some_and(|&window| {
                    let selected = u64::from_le_bytes(window) & key.mask;
                    u64::from(selected.count_ones()) & 1 == key.tag >> column & 1
                })
        })
    }
}

/// FNV-1a 64 over each field of each row, in order, with 0xFF after each field.
///
/// The tests compare it with the fingerprint of the table before it was packed.
#[cfg(test)]
pub(super) fn fingerprint<'a>(fields: impl IntoIterator<Item = &'a str>) -> u64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for field in fields {
        for byte in field.bytes().chain([0xFF]) {
            value = (value ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    value
}

/// Checks that each span of a table is a range of its text with whole characters.
#[cfg(test)]
pub(super) fn assert_valid(text: &str, spans: impl IntoIterator<Item = Span>) {
    for (start, end) in spans {
        assert!(
            text.get(usize::from(start)..usize::from(end)).is_some(),
            "span {start}..{end}"
        );
    }
}
