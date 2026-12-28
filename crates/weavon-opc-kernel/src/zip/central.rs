use super::{u16le, u32le};
use core::ops::Range;

/// The length of a central directory header without its variable fields.
const FIXED: usize = 46;
const VERSION_NEEDED: usize = 6;
const PACKED_SIZE: usize = 20;
const SIZE: usize = 24;
const EXTRA_LENGTH: usize = 30;
const OFFSET: usize = 42;
const ZIP64: [u8; 2] = [1, 0];
const ZIP64_VERSION: u16 = 45;

/// The central directory header of an entry, which knows where it stores the
/// offset of the local header.
///
/// A header has the offset in a 32-bit field. When that field is `0xFFFFFFFF`,
/// the offset is in the ZIP64 extra field, after the sizes that are there and
/// before the disk number (APPNOTE.TXT 4.3.12 and 4.5.3).
#[derive(Debug, Clone, Copy)]
pub struct CentralHeader<'a> {
    bytes: &'a [u8],
    extra_start: usize,
    extra_end: usize,
    /// The length of the sizes at the start of the ZIP64 values.
    sizes: usize,
    /// The position of a 64-bit offset.
    wide: Option<usize>,
}

/// The parts of a central directory header at a new offset. Together they are the
/// new header.
#[derive(Debug)]
pub struct MovedHeader<'a> {
    fixed: [u8; FIXED],
    before: &'a [u8],
    zip64: Option<[u8; 4]>,
    sizes: &'a [u8],
    offset: Option<[u8; 8]>,
    after: &'a [u8],
}

impl<'a> MovedHeader<'a> {
    /// Returns the parts in order. A part can be empty.
    pub fn parts(&self) -> [&[u8]; 6] {
        [
            &self.fixed,
            self.before,
            self.zip64.as_ref().map_or(&[], |field| field),
            self.sizes,
            self.offset.as_ref().map_or(&[], |offset| offset),
            self.after,
        ]
    }
}

impl<'a> CentralHeader<'a> {
    /// Finds the offset in `bytes`, which start with the signature. Returns `None`
    /// when a field ends after `bytes`, or when the ZIP64 extra field has no offset
    /// although the 32-bit field says that it is there.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let fixed = bytes.first_chunk::<FIXED>()?;
        let extra_start = FIXED + usize::from(u16le(fixed, 28));
        let extra_end = extra_start + usize::from(u16le(fixed, EXTRA_LENGTH));
        bytes.get(extra_start..extra_end)?;
        let is_wide = |at| u32le(fixed, at) == u32::MAX;
        let sizes = 8 * (usize::from(is_wide(SIZE)) + usize::from(is_wide(PACKED_SIZE)));
        let mut header = Self {
            bytes,
            extra_start,
            extra_end,
            sizes,
            wide: None,
        };
        if is_wide(OFFSET) {
            let values = header.zip64()??;
            let at = values.start + sizes;
            if at + 8 > values.end {
                return None;
            }
            header.wide = Some(at);
        }
        Some(header)
    }

    /// Returns the bytes of the header.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// The position of the values of the first ZIP64 extra field. The outer `None`
    /// means that an extra field ends after the extra data.
    fn zip64(&self) -> Option<Option<Range<usize>>> {
        let mut at = self.extra_start;
        while at < self.extra_end {
            let field = self.bytes.get(at..self.extra_end)?.first_chunk::<4>()?;
            let values = at + 4..at + 4 + usize::from(u16le(field, 2));
            if values.end > self.extra_end {
                return None;
            }
            if field.starts_with(&ZIP64) {
                return Some(Some(values));
            }
            at = values.end;
        }
        Some(None)
    }

    /// Returns the header for an entry with its local header at `offset`.
    ///
    /// Only the offset changes, and an offset in the ZIP64 extra field stays
    /// there. When the offset does not fit in the 32-bit field, it moves into the
    /// ZIP64 extra field, and the version needed to extract becomes at least 4.5.
    /// Returns `None` when the extra data has no room for it or is not valid.
    pub fn at(&self, offset: u64) -> Option<MovedHeader<'a>> {
        let mut fixed = *self.bytes.first_chunk::<FIXED>()?;
        if let Some(at) = self.wide {
            return Some(MovedHeader {
                fixed,
                before: self.bytes.get(FIXED..at)?,
                zip64: None,
                sizes: &[],
                offset: Some(offset.to_le_bytes()),
                after: self.bytes.get(at + 8..)?,
            });
        }
        if let Some(offset) = u32::try_from(offset).ok().filter(|&n| n != u32::MAX) {
            fixed[OFFSET..].copy_from_slice(&offset.to_le_bytes());
            return Some(MovedHeader {
                fixed,
                before: self.bytes.get(FIXED..)?,
                zip64: None,
                sizes: &[],
                offset: None,
                after: &[],
            });
        }
        let old = self.zip64()?;
        let new_field = if old.is_some() { 0 } else { 4 };
        let field = old.as_ref().map_or(self.extra_end, |old| old.start - 4);
        let values = old.unwrap_or(self.extra_end..self.extra_end);
        let sizes_end = values.start + self.sizes;
        if sizes_end > values.end {
            return None;
        }
        let extra = self.extra_end - self.extra_start + new_field + 8;
        let extra = u16::try_from(extra).ok()?;
        let [low, high] = u16::try_from(values.len() + 8).ok()?.to_le_bytes();
        let version = u16le(&fixed, VERSION_NEEDED).max(ZIP64_VERSION);
        fixed[VERSION_NEEDED..][..2].copy_from_slice(&version.to_le_bytes());
        fixed[EXTRA_LENGTH..][..2].copy_from_slice(&extra.to_le_bytes());
        fixed[OFFSET..].fill(0xFF);
        Some(MovedHeader {
            fixed,
            before: self.bytes.get(FIXED..field)?,
            zip64: Some([ZIP64[0], ZIP64[1], low, high]),
            sizes: self.bytes.get(values.start..sizes_end)?,
            offset: Some(offset.to_le_bytes()),
            after: self.bytes.get(sizes_end..)?,
        })
    }

    /// Tells whether `copy` is this header at any other offset.
    ///
    /// The check does not use [`CentralHeader::at`]. It removes the offset from
    /// `copy` and compares each other byte, so it can test the output of a writer.
    pub fn is_copied_by(&self, copy: &CentralHeader<'_>) -> bool {
        self.compare(copy).unwrap_or(false)
    }

    fn compare(&self, copy: &CentralHeader<'_>) -> Option<bool> {
        let old = self.bytes.first_chunk::<FIXED>()?;
        let new = copy.bytes.first_chunk::<FIXED>()?;
        let promoted = self.wide.is_none() && copy.wide.is_some();
        let lowest = if promoted { ZIP64_VERSION } else { 0 };
        let same_fields = old[..VERSION_NEEDED] == new[..VERSION_NEEDED]
            && u16le(old, VERSION_NEEDED).max(lowest) == u16le(new, VERSION_NEEDED)
            && old[VERSION_NEEDED + 2..EXTRA_LENGTH] == new[VERSION_NEEDED + 2..EXTRA_LENGTH]
            && old[EXTRA_LENGTH + 2..OFFSET] == new[EXTRA_LENGTH + 2..OFFSET];
        if !same_fields || self.bytes.get(self.extra_end..)? != copy.bytes.get(copy.extra_end..)? {
            return Some(false);
        }
        let old = self.bytes.get(..self.extra_end)?;
        let new = copy.bytes.get(..copy.extra_end)?;
        let same = |old_range: Range<usize>, new_range: Range<usize>| {
            old.get(old_range)
                .is_some_and(|old| new.get(new_range) == Some(old))
        };
        let (old_end, new_end) = (old.len(), new.len());
        Some(match (self.wide, copy.wide) {
            (None, None) => same(FIXED..old_end, FIXED..new_end),
            (Some(_), None) => false,
            (Some(at), Some(new_at)) => {
                at == new_at && same(FIXED..at, FIXED..at) && same(at + 8..old_end, at + 8..new_end)
            }
            (None, Some(at)) => {
                let values = copy.zip64()??;
                if let Some(old_values) = self.zip64()? {
                    old_values.start == values.start
                        && old_values.end + 8 == values.end
                        && same(FIXED..values.start - 2, FIXED..values.start - 2)
                        && same(values.start..at, values.start..at)
                        && same(at..old_end, at + 8..new_end)
                } else {
                    let field = values.start - 4;
                    values.len() == 8
                        && same(FIXED..field, FIXED..field)
                        && same(field..old_end, values.end..new_end)
                }
            }
        })
    }
}

#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;
