//! The end of central directory record and the central directory entries.

use std::ops::Range;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::sort::SortCold;

use super::{
    ArchiveError, ArchiveOpenError, CENTRAL_LEN, CENTRAL_SIG, EOCD_LEN, EOCD_SIG, FLAG_UTF8,
    Fields, LOCAL_SIG, MAX_COMMENT_LEN, SENTINEL16, SENTINEL32, UNICODE_PATH_EXTRA_ID,
    ZIP64_EOCD_LEN, ZIP64_EOCD_SIG, ZIP64_EXTRA_ID, ZIP64_LOCATOR_LEN, ZIP64_LOCATOR_SIG,
    crc32_bytes, le_u16, le_u32, le_u64,
};

/// Returns the data of the first extra field with header `id`.
pub(super) fn extra_field(extra: &[u8], id: u16) -> Option<&[u8]> {
    extra.get(extra_field_range(extra, id)?)
}

pub(super) fn extra_field_range(extra: &[u8], id: u16) -> Option<Range<usize>> {
    let mut fields = Fields { rest: extra };
    while let (Some(header), Some(len)) = (fields.u16(), fields.u16()) {
        let start = extra.len() - fields.rest.len();
        let data = fields.take(usize::from(len))?;
        if header == id {
            return Some(start..start + data.len());
        }
    }
    None
}

/// Yields each end-of-central-directory signature position in the last
/// 65,535 + 22 bytes whose comment length fits the input, from the end.
pub(super) fn next_eocd(bytes: &[u8], cursor: &mut Option<usize>, first: usize) -> Option<usize> {
    while let Some(pos) = *cursor {
        *cursor = (pos > first).then(|| pos - 1);
        if le_u32(bytes, pos) == Some(EOCD_SIG)
            && le_u16(bytes, pos + 20)
                .is_some_and(|len| usize::from(len) <= bytes.len() - pos - EOCD_LEN)
        {
            return Some(pos);
        }
    }
    None
}

pub(super) fn eocd_start(bytes: &[u8]) -> (Option<usize>, usize) {
    let first = bytes.len().saturating_sub(EOCD_LEN + MAX_COMMENT_LEN);
    (bytes.len().checked_sub(EOCD_LEN), first)
}

pub(super) struct EndRecord {
    count: u64,
    pub(super) largest_count: u64,
    size: u64,
    offset: u64,
    directory_end: usize,
}

impl EndRecord {
    /// Reads the end record at `eocd` and its ZIP64 record. Returns `None`
    /// when the ZIP64 record is damaged or describes a different directory
    /// than the end record.
    #[inline(never)]
    pub(super) fn read(bytes: &[u8], eocd: usize) -> Option<Self> {
        let mut fields = Fields::at(bytes, eocd + 4)?;
        let short16 = [fields.u16()?, fields.u16()?, fields.u16()?, fields.u16()?];
        let short32 = [fields.u32()?, fields.u32()?];
        let [_, _, disk_count, count] = short16.map(u64::from);
        let [size, offset] = short32.map(u64::from);
        let Some((record, locator)) = zip64_record(bytes, eocd) else {
            return Some(Self {
                count,
                largest_count: count.max(disk_count),
                size,
                offset,
                directory_end: eocd,
            });
        };

        let mut fields = Fields::at(bytes, locator + 4)?;
        let (record_disk, named, disks) = (fields.u32()?, fields.u64()?, fields.u32()?);
        let mut fields = Fields::at(bytes, record + 4)?;
        let record_size = fields.u64()?;
        fields.take(4)?; // version made by, version needed
        let [disk, directory_disk] = [fields.u32()?, fields.u32()?].map(u64::from);
        let [disk_count, count] = [fields.u64()?, fields.u64()?];
        let [size, offset] = [fields.u64()?, fields.u64()?];

        // The record size does not count the signature and the size field
        // (APPNOTE.TXT 4.3.14.1). The locator directly follows the record (4.3.6).
        let ends_at_locator = record_size.checked_add(12) == Some((locator - record) as u64);
        let one_disk = record_disk == 0 && disk == 0 && directory_disk == 0 && disks <= 1;
        // A field of the end record holds the ZIP64 value, or the sentinel
        // when the value is too large (APPNOTE.TXT 4.4.1.4).
        let agrees = short16
            .into_iter()
            .zip([disk, directory_disk, disk_count, count])
            .all(|(short, value)| short == SENTINEL16 || u64::from(short) == value)
            && short32
                .into_iter()
                .zip([size, offset])
                .all(|(short, value)| u64::from(short) == SENTINEL32 || u64::from(short) == value);
        (named == record as u64 && ends_at_locator && one_disk && agrees).then_some(Self {
            count,
            largest_count: count.max(disk_count),
            size,
            offset,
            directory_end: record,
        })
    }

    /// Bytes in front of the archive, for example a self-extractor stub, move
    /// every offset by the same amount.
    fn directory<'a>(&self, bytes: &'a [u8]) -> Option<(&'a [u8], u64, u64)> {
        let start = (self.directory_end as u64).checked_sub(self.size)?;
        let prefix = start.checked_sub(self.offset)?;
        let directory = bytes.get(usize::try_from(start).ok()?..self.directory_end)?;
        Some((directory, start, prefix))
    }

    pub(super) fn has_room_for_each_entry(&self, bytes: &[u8]) -> bool {
        self.directory(bytes).is_some_and(|(directory, ..)| {
            self.largest_count <= (directory.len() / CENTRAL_LEN) as u64
        })
    }
}

fn zip64_record(bytes: &[u8], eocd: usize) -> Option<(usize, usize)> {
    let locator = eocd.checked_sub(ZIP64_LOCATOR_LEN)?;
    if le_u32(bytes, locator)? != ZIP64_LOCATOR_SIG {
        return None;
    }
    let last = locator.checked_sub(ZIP64_EOCD_LEN)?;
    let named = usize::try_from(le_u64(bytes, locator + 8)?).ok();
    let record = [named, Some(last)]
        .into_iter()
        .flatten()
        .find(|&record| record <= last && le_u32(bytes, record) == Some(ZIP64_EOCD_SIG))?;
    Some((record, locator))
}

/// One central directory entry, with offsets relative to the input start.
#[derive(Debug, Clone, Copy)]
pub(super) struct Entry<'a> {
    /// Raw name bytes from the central directory.
    pub(super) raw: &'a [u8],
    pub(super) central_header: &'a [u8],
    /// The name, when the entry is addressable by its raw UTF-8 bytes.
    pub(super) name: Option<&'a str>,
    pub(super) flags: u16,
    pub(super) method: u16,
    pub(super) time: u16,
    pub(super) date: u16,
    pub(super) crc: u32,
    pub(super) compressed: u64,
    pub(super) uncompressed: u64,
    pub(super) header_start: u64,
    /// The end of the bytes that the entry may use: the next local header or
    /// the central directory start, whichever comes first.
    pub(super) end: u64,
}

pub(super) struct Directory<'a> {
    pub(super) entries: Vec<Entry<'a>>,
    pub(super) start: u64,
}

pub(super) fn parse_directory<'a>(bytes: &'a [u8], record: &EndRecord) -> Option<Directory<'a>> {
    let (directory, start, prefix) = record.directory(bytes)?;
    let count = usize::try_from(record.count).ok()?;
    if count > directory.len() / CENTRAL_LEN {
        return None;
    }
    let mut fields = Fields { rest: directory };
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        entries.push(parse_central_entry(&mut fields, prefix)?);
    }
    Some(Directory { entries, start })
}

#[inline(never)]
pub(super) fn parse_central_entry<'a>(fields: &mut Fields<'a>, prefix: u64) -> Option<Entry<'a>> {
    let header = fields.rest;
    if fields.u32()? != CENTRAL_SIG {
        return None;
    }
    fields.take(4)?; // version made by, version needed
    let flags = fields.u16()?;
    let method = fields.u16()?;
    let time = fields.u16()?;
    let date = fields.u16()?;
    let crc = fields.u32()?;
    let mut compressed = u64::from(fields.u32()?);
    let mut uncompressed = u64::from(fields.u32()?);
    let name_len = usize::from(fields.u16()?);
    let extra_len = usize::from(fields.u16()?);
    let comment_len = usize::from(fields.u16()?);
    fields.take(8)?; // disk number, internal attributes, external attributes
    let mut offset = u64::from(fields.u32()?);
    let raw = fields.take(name_len)?;
    let extra = fields.take(extra_len)?;
    fields.take(comment_len)?;
    let central_header = header.get(..header.len() - fields.rest.len())?;

    let sentinels = [&mut uncompressed, &mut compressed, &mut offset];
    if sentinels.iter().any(|value| **value == SENTINEL32) {
        let mut zip64 = Fields {
            rest: extra_field(extra, ZIP64_EXTRA_ID)?,
        };
        for value in sentinels {
            if *value == SENTINEL32 {
                *value = zip64.u64()?;
            }
        }
    }

    Some(Entry {
        raw,
        central_header,
        name: addressable_name(raw, flags, extra),
        flags,
        method,
        time,
        date,
        crc,
        compressed,
        uncompressed,
        header_start: offset.checked_add(prefix)?,
        end: 0,
    })
}

/// Returns the name when the raw bytes are the exact entry name: UTF-8 bytes
/// with flag bit 11, or plain ASCII. Other names are CP437 text that other
/// readers transcode, so a lookup by raw bytes would be ambiguous.
pub(super) fn addressable_name<'a>(raw: &'a [u8], flags: u16, extra: &[u8]) -> Option<&'a str> {
    let name = std::str::from_utf8(raw).ok()?;
    if flags & FLAG_UTF8 != 0 {
        return Some(name);
    }
    (name.is_ascii() && !unicode_path_overrides(raw, extra)).then_some(name)
}

/// Returns `true` when a current Info-ZIP Unicode Path extra field (0x7075)
/// names the entry differently from its raw name.
fn unicode_path_overrides(raw: &[u8], extra: &[u8]) -> bool {
    let Some(mut field) = extra_field(extra, UNICODE_PATH_EXTRA_ID).map(|rest| Fields { rest })
    else {
        return false;
    };
    match (field.array::<1>(), field.u32()) {
        (Some([1]), Some(crc)) => crc == crc32_bytes(raw) && field.rest != raw,
        _ => false,
    }
}

/// Returns `true` when the comment of the end record at `eocd` ends the file.
/// A cut-off archive can still hold the signature in its entry data.
pub(super) fn ends_file(bytes: &[u8], eocd: usize) -> bool {
    le_u16(bytes, eocd + 20).is_some_and(|len| eocd + EOCD_LEN + usize::from(len) == bytes.len())
}

/// Returns `true` when a directory with no entries follows a local header, so
/// the directory cannot belong to the archive.
pub(super) fn orphans_data(bytes: &[u8], dir: &Directory<'_>) -> bool {
    dir.entries.is_empty() && le_u32(bytes, 0) == Some(LOCAL_SIG)
}

pub(super) fn missing_directory(bytes: &[u8], saw_eocd: bool) -> ArchiveOpenError {
    if !saw_eocd && le_u32(bytes, 0) == Some(LOCAL_SIG) {
        return ArchiveOpenError::Truncated;
    }
    ArchiveError::NoCentralDirectory.into()
}

/// Sets each entry end to the next local header start or to the directory
/// start. Entries that share a local header get no data, so overlapping
/// entries cannot reuse compressed bytes.
#[inline(never)]
pub(super) fn set_entry_ends(entries: &mut [Entry<'_>], directory_start: u64) {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_cold_by_key(|&idx| entries.at(idx).header_start);
    let starts: Vec<u64> = order
        .iter()
        .map(|&idx| entries.at(idx).header_start)
        .collect();
    for (pos, &idx) in order.iter().enumerate() {
        let start = starts.copy_at(pos);
        let shared = pos
            .checked_sub(1)
            .is_some_and(|prev| starts.copy_at(prev) == start);
        let next = starts.get(pos + 1).copied().unwrap_or(directory_start);
        entries[idx].end = if shared || next == start {
            start
        } else {
            next.min(directory_start)
        };
    }
}

#[cfg(kani)]
pub(super) mod proofs;
