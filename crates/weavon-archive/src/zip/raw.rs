//! The exact stored bytes of archive entries, for copies that keep each byte.

use super::directory::{Entry, extra_field_range};
use super::reader::{Layout, LocalRecord, local_record};
use super::{
    Archive, ArchiveError, CENTRAL_LEN, FLAG_DESCRIPTOR, Fields, SENTINEL32, ZIP64_EXTRA_ID,
    corrupt, le_u16, le_u32, write_error,
};

const DESCRIPTOR_SIG: u32 = 0x0807_4b50;
/// The position of the local header offset in a central header.
const CENTRAL_OFFSET_AT: usize = 42;

/// Where a central header stores the offset of its local header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OffsetSlot {
    /// The 32-bit field of the fixed header.
    Field,
    /// The 64-bit value at this position of the ZIP64 extra field.
    Zip64(usize),
}

/// One archive entry as the exact bytes that the archive stores for it.
///
/// [`Archive::raw_entry`] makes a raw entry, and
/// [`ArchiveWriter::copy_raw`](super::ArchiveWriter::copy_raw) writes it
/// without a change. The copy keeps the compressed data, the times, the
/// flags, and the extra fields of the entry.
#[derive(Debug, Clone, Copy)]
pub struct RawEntry<'a> {
    name: &'a [u8],
    local_header: &'a [u8],
    data: &'a [u8],
    data_descriptor: Option<&'a [u8]>,
    central_header: &'a [u8],
    local_header_offset: u64,
    flags: u16,
    method: u16,
    uncompressed: u64,
    offset_slot: OffsetSlot,
}

impl<'a> RawEntry<'a> {
    /// Returns the raw name bytes of the entry.
    pub fn name(&self) -> &'a [u8] {
        self.name
    }

    /// Returns the local file header, from its signature to the end of its
    /// extra field.
    pub fn local_header(&self) -> &'a [u8] {
        self.local_header
    }

    /// Returns the compressed data.
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Returns the data descriptor after the data, with its signature when
    /// it has one. Only an entry with general purpose flag bit 3 has a data
    /// descriptor.
    pub fn data_descriptor(&self) -> Option<&'a [u8]> {
        self.data_descriptor
    }

    /// Returns the central directory header, with its name, extra field, and
    /// comment.
    pub fn central_header(&self) -> &'a [u8] {
        self.central_header
    }

    /// Returns the position of the local header in the archive bytes.
    pub fn local_header_offset(&self) -> u64 {
        self.local_header_offset
    }

    /// Returns the general purpose bit flags.
    pub fn flags(&self) -> u16 {
        self.flags
    }

    /// Returns the compression method. `0` is stored, and `8` is deflated.
    pub fn method(&self) -> u16 {
        self.method
    }

    pub(super) fn uncompressed(&self) -> u64 {
        self.uncompressed
    }

    /// Returns the local header, the data, and the data descriptor, in the
    /// order of the archive.
    pub(super) fn local_record(&self) -> [&'a [u8]; 3] {
        [
            self.local_header,
            self.data,
            self.data_descriptor.unwrap_or_default(),
        ]
    }

    /// Returns the central header with the local header offset `offset`.
    /// Each other byte stays the same.
    pub(super) fn central_header_at(&self, offset: u64) -> Result<Vec<u8>, ArchiveError> {
        let (at, value) = match self.offset_slot {
            OffsetSlot::Field => {
                let offset = u32::try_from(offset)
                    .ok()
                    .filter(|&offset| u64::from(offset) < SENTINEL32)
                    .ok_or_else(|| {
                        write_error(format!(
                            "ZIP entry '{}' starts at 4 GiB or later, and its central header has no ZIP64 offset",
                            String::from_utf8_lossy(self.name)
                        ))
                    })?;
                (CENTRAL_OFFSET_AT, offset.to_le_bytes().to_vec())
            }
            OffsetSlot::Zip64(at) => (at, offset.to_le_bytes().to_vec()),
        };
        let mut header = self.central_header.to_vec();
        header
            .get_mut(at..at + value.len())
            .ok_or_else(|| write_error("the central header has no room for the offset"))?
            .copy_from_slice(&value);
        Ok(header)
    }
}

impl<'a> Archive<'a> {
    /// Returns the exact stored bytes of the entry at `index`.
    ///
    /// The local header must agree with the central directory, and the local
    /// record must end before the next entry or the central directory. With
    /// flag bit 3, a data descriptor with the CRC-32 and the sizes of the
    /// central directory must follow the data. Only an archive that
    /// [`Archive::open`] opened has raw entries.
    pub fn raw_entry(&self, index: usize) -> Result<RawEntry<'a>, ArchiveError> {
        let entry = self
            .entries
            .get(index)
            .ok_or_else(|| corrupt("", format!("no entry at index {index}")))?;
        let name = entry.name.unwrap_or("");
        if self.layout != Layout::Directory {
            return Err(corrupt(
                name,
                "only an archive opened in native mode has raw entries",
            ));
        }
        let record = local_record(self.bytes, entry).map_err(|detail| corrupt(name, detail))?;
        let data_descriptor = if entry.flags & FLAG_DESCRIPTOR == 0 {
            None
        } else {
            let descriptor = data_descriptor(&record, entry).ok_or_else(|| {
                corrupt(
                    name,
                    "the data descriptor does not match the central directory",
                )
            })?;
            Some(descriptor)
        };
        let offset_slot = offset_slot(entry.central)
            .ok_or_else(|| corrupt(name, "the central header has no valid ZIP64 offset"))?;
        Ok(RawEntry {
            name: entry.raw,
            local_header: record.header,
            data: record.data,
            data_descriptor,
            central_header: entry.central,
            local_header_offset: entry.header_start,
            flags: entry.flags,
            method: entry.method,
            uncompressed: entry.uncompressed,
            offset_slot,
        })
    }

    /// Returns the raw entry of each entry, in archive order.
    pub fn raw_entries(&self) -> impl Iterator<Item = Result<RawEntry<'a>, ArchiveError>> + '_ {
        (0..self.len()).map(|index| self.raw_entry(index))
    }
}

/// Returns the data descriptor at the start of the bytes after the data. It
/// can start with a signature. Its sizes take 8 bytes each when the local
/// header has a ZIP64 extra field.
fn data_descriptor<'a>(record: &LocalRecord<'a>, entry: &Entry<'_>) -> Option<&'a [u8]> {
    let extra_len = usize::from(le_u16(record.header, 28)?);
    let extra = record
        .header
        .get(record.header.len().checked_sub(extra_len)?..)?;
    let zip64 = extra_field_range(extra, ZIP64_EXTRA_ID).is_some();
    let matching_len = |start: usize| -> Option<usize> {
        let mut fields = Fields::at(record.after, start)?;
        let crc = fields.u32()?;
        let (compressed, uncompressed) = if zip64 {
            (fields.u64()?, fields.u64()?)
        } else {
            (u64::from(fields.u32()?), u64::from(fields.u32()?))
        };
        let matches = crc == entry.crc
            && compressed == entry.compressed
            && uncompressed == entry.uncompressed;
        matches.then(|| record.after.len() - fields.rest.len())
    };
    let signed = le_u32(record.after, 0) == Some(DESCRIPTOR_SIG);
    let len = signed
        .then(|| matching_len(4))
        .flatten()
        .or_else(|| matching_len(0))?;
    record.after.get(..len)
}

/// Finds where the central header `central` stores the local header offset.
/// The values of the ZIP64 extra field come in a fixed order, and a value is
/// there only when its fixed field holds the sentinel.
fn offset_slot(central: &[u8]) -> Option<OffsetSlot> {
    if u64::from(le_u32(central, CENTRAL_OFFSET_AT)?) != SENTINEL32 {
        return Some(OffsetSlot::Field);
    }
    let mut fields = Fields::at(central, 20)?;
    let sizes = [fields.u32()?, fields.u32()?];
    let name_len = usize::from(fields.u16()?);
    let extra_len = usize::from(fields.u16()?);
    let extra_start = CENTRAL_LEN.checked_add(name_len)?;
    let extra = central.get(extra_start..extra_start.checked_add(extra_len)?)?;
    let zip64 = extra_field_range(extra, ZIP64_EXTRA_ID)?;
    let before = sizes
        .iter()
        .filter(|&&size| u64::from(size) == SENTINEL32)
        .count();
    let at = extra_start + zip64.start + 8 * before;
    (at + 8 <= extra_start + zip64.end).then_some(OffsetSlot::Zip64(at))
}

#[cfg(test)]
mod tests;
