use super::directory::{Entry, extra_field_range};
use super::reader::{Layout, LocalRecord, local_record};
use super::{
    Archive, ArchiveError, FLAG_DESCRIPTOR, Fields, SENTINEL32, STORED, ZIP64_EXTRA_ID, corrupt,
    le_u16, le_u32, write_error,
};
use weavon_opc_kernel::zip::CentralHeader;

const DESCRIPTOR_SIG: u32 = 0x0807_4b50;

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
    central: CentralHeader<'a>,
    local_header_offset: u64,
    flags: u16,
    method: u16,
    uncompressed: u64,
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
        self.central.bytes()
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

    /// Returns `true` when the central directory header has an entry comment.
    pub fn has_comment(&self) -> bool {
        le_u16(self.central.bytes(), 32).unwrap_or(0) != 0
    }

    /// Returns `true` when the local or central header has an extra field.
    pub fn has_extra(&self) -> bool {
        le_u16(self.central.bytes(), 30).unwrap_or(0) != 0
            || le_u16(self.local_header, 28).unwrap_or(0) != 0
    }

    /// Tells whether `copy` has all the bytes of this entry. Only the offset
    /// of the local header can be different.
    ///
    /// To check a new archive, open it and compare its raw entries with those
    /// of the source. The comparison does not use the code that writes a copy.
    pub fn is_copied_by(&self, copy: &RawEntry<'_>) -> bool {
        self.local_record() == copy.local_record() && self.central.is_copied_by(&copy.central)
    }

    pub(super) fn input_size(&self) -> u64 {
        self.uncompressed.max(self.data.len() as u64)
    }

    pub(super) fn local_record(&self) -> [&'a [u8]; 3] {
        [
            self.local_header,
            self.data,
            self.data_descriptor.unwrap_or_default(),
        ]
    }

    pub(super) fn central_header_at(&self, offset: u64) -> Result<Vec<u8>, ArchiveError> {
        let moved = self.central.at(offset).ok_or_else(|| {
            write_error(weavon_ast::join_text!(
                "the central header of ZIP entry '",
                String::from_utf8_lossy(self.name),
                "' has no room for a ZIP64 offset"
            ))
        })?;
        Ok(moved.parts().concat())
    }
}

impl<'a> Archive<'a> {
    /// Returns the exact stored bytes of the entry at `index`.
    ///
    /// The local header must agree with the central directory, and the local
    /// record must end before the next entry or the central directory. With
    /// flag bit 3, a data descriptor with the CRC-32 and the sizes of the
    /// central directory must follow the data. Only an archive opened in
    /// native mode has raw entries.
    pub fn raw_entry(&self, index: usize) -> Result<RawEntry<'a>, ArchiveError> {
        let entry = self
            .entries
            .get(index)
            .ok_or_else(|| corrupt("", weavon_ast::join_text!("no entry at index ", index)))?;
        let name = entry.name.unwrap_or("");
        if self.layout != Layout::Directory {
            return Err(corrupt(
                name,
                cold!("only an archive opened in native mode has raw entries"),
            ));
        }
        if entry.method == STORED && entry.compressed != entry.uncompressed {
            return Err(corrupt(
                name,
                cold!("the stored entry has a compressed size that is not its size"),
            ));
        }
        let record = local_record(self.bytes, entry).map_err(|detail| corrupt(name, detail))?;
        let data_descriptor = if entry.flags & FLAG_DESCRIPTOR == 0 {
            None
        } else {
            let descriptor = data_descriptor(&record, entry).ok_or_else(|| {
                corrupt(
                    name,
                    cold!("the data descriptor does not match the central directory"),
                )
            })?;
            Some(descriptor)
        };
        let central = CentralHeader::parse(entry.central_header)
            .ok_or_else(|| corrupt(name, cold!("the central header has no valid ZIP64 offset")))?;
        Ok(RawEntry {
            name: entry.raw,
            local_header: record.header,
            data: record.data,
            data_descriptor,
            central,
            local_header_offset: entry.header_start,
            flags: entry.flags,
            method: entry.method,
            uncompressed: entry.uncompressed,
        })
    }

    /// Returns the raw entry of each entry, in archive order.
    pub fn raw_entries(&self) -> impl Iterator<Item = Result<RawEntry<'a>, ArchiveError>> + '_ {
        (0..self.len()).map(|index| self.raw_entry(index))
    }
}

/// The data descriptor can start with a signature (APPNOTE.TXT 4.3.9.3). Its
/// sizes are 64-bit numbers when the local header has a ZIP64 extra field, or
/// when a size does not fit in 32 bits (APPNOTE.TXT 4.3.9.2).
fn data_descriptor<'a>(record: &LocalRecord<'a>, entry: &Entry<'_>) -> Option<&'a [u8]> {
    let extra_len = usize::from(le_u16(record.header, 28)?);
    let extra = record
        .header
        .get(record.header.len().checked_sub(extra_len)?..)?;
    let zip64 = extra_field_range(extra, ZIP64_EXTRA_ID).is_some()
        || entry.compressed >= SENTINEL32
        || entry.uncompressed >= SENTINEL32;
    let matching_len = |start: usize| -> Option<usize> {
        let mut fields = Fields::at(record.after_data, start)?;
        let crc = fields.u32()?;
        let (compressed, uncompressed) = if zip64 {
            (fields.u64()?, fields.u64()?)
        } else {
            (u64::from(fields.u32()?), u64::from(fields.u32()?))
        };
        let matches = crc == entry.crc
            && compressed == entry.compressed
            && uncompressed == entry.uncompressed;
        matches.then(|| record.after_data.len() - fields.rest.len())
    };
    let signed = le_u32(record.after_data, 0) == Some(DESCRIPTOR_SIG);
    let len = signed
        .then(|| matching_len(4))
        .flatten()
        .or_else(|| matching_len(0))?;
    record.after_data.get(..len)
}

#[cfg(test)]
mod tests;
