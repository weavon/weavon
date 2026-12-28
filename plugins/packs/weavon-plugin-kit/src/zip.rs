//! A ZIP archive (PKWARE APPNOTE) that reads each entry at its offset.

use std::ops::Range;

use flate2::Crc;
use weavon_plugin_sdk::{Failure, Input, MAX_READ, proceed};

use crate::charset::cp437;
use crate::deflate;
use crate::inflate::Inflater;
use crate::work::{Kept, Work, can_sort, check_fuel, push};
use crate::{compare, read, read_failure};

/// The signature of a local file header, the first bytes of a ZIP archive.
pub const LOCAL: &[u8; 4] = b"PK\x03\x04";

/// The compression ratio cap applies only to an entry with a decompressed
/// size, in bytes, larger than this value.
pub const RATIO_MIN_BYTES: u64 = 1 << 20;

/// The caps of an [`Archive`]. An archive or an entry that passes a cap
/// ends with [`Failure::Limit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest number of entries.
    pub entries: usize,
    /// The largest central directory, in bytes.
    pub directory_bytes: u64,
    /// The largest entry, in bytes, before and after decompression.
    pub entry_bytes: u64,
    /// The largest sum, in bytes, of the decompressed entries that the
    /// plugin reads.
    pub inflated_bytes: u64,
    /// The largest compression ratio of an entry. See [`RATIO_MIN_BYTES`].
    pub ratio: u64,
}

const UNITS_PER_HEADER: u64 = 4_000;
const UNITS_PER_NAME_BYTE: u64 = 120;
/// The measured fuel to decode one byte of a name that is not UTF-8.
const UNITS_PER_WRONG_BYTE: u64 = 300;
const UNITS_PER_EXTRA_BYTE: u64 = 60;
/// The measured fuel to get one byte of an entry from the host.
const UNITS_PER_INPUT_BYTE: u64 = 1;
/// The measured fuel to check one byte of the content of an entry.
const UNITS_PER_CONTENT_BYTE: u64 = 11;
/// The measured fuel for the checksum of one byte.
const UNITS_PER_CHECKED_BYTE: u64 = 13;
/// The measured fuel to skip a header, and one of its bytes.
const UNITS_PER_SKIPPED_HEADER: u64 = 200;
const UNITS_PER_SKIPPED_BYTE: u64 = 2;

const CENTRAL: [u8; 4] = *b"PK\x01\x02";
const END: [u8; 4] = *b"PK\x05\x06";
const ZIP64_END: [u8; 4] = *b"PK\x06\x06";
const ZIP64_LOCATOR: [u8; 4] = *b"PK\x06\x07";
const LOCAL_LEN: u64 = 30;
const CENTRAL_LEN: usize = 46;
const END_LEN: usize = 22;
const ZIP64_END_LEN: u64 = 56;
const ZIP64_END_HEAD: u64 = 12;
const ZIP64_LOCATOR_LEN: u64 = 20;
const MAX_COMMENT: usize = 0xFFFF;
const ZIP64_EXTRA: u16 = 1;
const UNICODE_PATH_EXTRA: u16 = 0x7075;
const WIDE: u64 = 0xFFFF_FFFF;
const ENCRYPTED: u16 = 1;
const DATA_DESCRIPTOR: u16 = 1 << 3;
const UTF8_NAME: u16 = 1 << 11;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

struct Record<'b> {
    bytes: &'b [u8],
}

impl<'b> Record<'b> {
    fn take(&mut self, len: usize) -> Result<&'b [u8], Failure> {
        if len > self.bytes.len() {
            return Err(Failure::Malformed);
        }
        let (taken, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        self.take(N)?.try_into().map_err(|_| Failure::Malformed)
    }

    fn u16(&mut self) -> Result<u16, Failure> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, Failure> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, Failure> {
        self.array().map(u64::from_le_bytes)
    }

    fn signature(&mut self, signature: [u8; 4]) -> Result<(), Failure> {
        if self.array()? == signature {
            Ok(())
        } else {
            Err(Failure::Malformed)
        }
    }
}

struct Directory {
    offset: u64,
    size: u64,
    count: u64,
    end_records: u64,
}

fn directory(input: &Input, limits: &Limits) -> Result<Directory, Failure> {
    /// The number of places to look for the end record in between two questions.
    const PLACES_PER_QUESTION: usize = 1 << 10;
    let mut magic = [0; 4];
    match input.read_exact_at(0, &mut magic) {
        Ok(()) if magic == *LOCAL => {}
        Ok(()) => return Err(Failure::UnknownFormat),
        Err(error) => return Err(read_failure(error)),
    }
    let len = input.len();
    let tail_len = len.min((END_LEN + MAX_COMMENT) as u64);
    let tail_start = len - tail_len;
    let tail = read(input, tail_start, tail_len, tail_len)?;
    let last = tail.len().checked_sub(END_LEN).ok_or(Failure::Malformed)?;
    let comment_len = |record: &[u8]| {
        let len = record.get(20..22)?.try_into().ok()?;
        Some(usize::from(u16::from_le_bytes(len)))
    };
    let at = (0..=last)
        .rev()
        .take_while(|at| !at.is_multiple_of(PLACES_PER_QUESTION) || proceed(0))
        .find(|&at| {
            let record = tail.get(at..).unwrap_or_default();
            record.starts_with(&END) && comment_len(record) == Some(record.len() - END_LEN)
        })
        .ok_or(Failure::Malformed)?;
    let end_offset = tail_start + at as u64;
    let mut end = Record {
        bytes: tail.get(at + END.len()..).unwrap_or_default(),
    };
    let (disk, directory_disk) = (end.u16()?, end.u16()?);
    let (on_disk, count) = (end.u16()?, end.u16()?);
    let (size, offset) = (end.u32()?, end.u32()?);
    let directory = if count == u16::MAX || u64::from(size) == WIDE || u64::from(offset) == WIDE {
        zip64_directory(input, end_offset)?
    } else if disk != 0 || directory_disk != 0 || on_disk != count {
        return Err(Failure::Malformed);
    } else {
        Directory {
            offset: offset.into(),
            size: size.into(),
            count: count.into(),
            end_records: end_offset,
        }
    };
    if directory.count > limits.entries as u64 || directory.size > limits.directory_bytes {
        return Err(Failure::Limit);
    }
    if directory
        .offset
        .checked_add(directory.size)
        .is_none_or(|end| end > directory.end_records)
        || directory.count > directory.size / CENTRAL_LEN as u64
    {
        return Err(Failure::Malformed);
    }
    Ok(directory)
}

fn zip64_directory(input: &Input, end_offset: u64) -> Result<Directory, Failure> {
    let locator_offset = end_offset
        .checked_sub(ZIP64_LOCATOR_LEN)
        .ok_or(Failure::Malformed)?;
    let locator = read(input, locator_offset, ZIP64_LOCATOR_LEN, ZIP64_LOCATOR_LEN)?;
    let mut locator = Record { bytes: &locator };
    locator.signature(ZIP64_LOCATOR)?;
    let (disk, record, disks) = (locator.u32()?, locator.u64()?, locator.u32()?);
    if disk != 0 || disks > 1 || record.saturating_add(ZIP64_END_LEN) > locator_offset {
        return Err(Failure::Malformed);
    }
    let bytes = read(input, record, ZIP64_END_LEN, ZIP64_END_LEN)?;
    let mut end = Record { bytes: &bytes };
    end.signature(ZIP64_END)?;
    let record_len = end.u64()?;
    if record_len < ZIP64_END_LEN - ZIP64_END_HEAD
        || record
            .checked_add(ZIP64_END_HEAD)
            .and_then(|start| start.checked_add(record_len))
            .is_none_or(|record_end| record_end > locator_offset)
    {
        return Err(Failure::Malformed);
    }
    end.take(4)?;
    let (disk, directory_disk) = (end.u32()?, end.u32()?);
    let (on_disk, count) = (end.u64()?, end.u64()?);
    let (size, offset) = (end.u64()?, end.u64()?);
    if disk != 0 || directory_disk != 0 || on_disk != count {
        return Err(Failure::Malformed);
    }
    Ok(Directory {
        offset,
        size,
        count,
        end_records: record,
    })
}

#[derive(Clone, Copy)]
struct Location {
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
}

impl Location {
    /// Takes the values that the header holds as `0xFFFFFFFF` from the ZIP64
    /// extra field, in the order of APPNOTE 4.5.3.
    fn widen(mut self, extra: &[u8]) -> Result<Self, Failure> {
        if ![self.size, self.compressed, self.offset].contains(&WIDE) {
            return Ok(self);
        }
        let mut fields = Record { bytes: extra };
        while !fields.bytes.is_empty() {
            let (id, len) = (fields.u16()?, fields.u16()?);
            let data = fields.take(len.into())?;
            if id != ZIP64_EXTRA {
                continue;
            }
            let mut values = Record { bytes: data };
            for value in [&mut self.size, &mut self.compressed, &mut self.offset] {
                if *value == WIDE {
                    *value = values.u64()?;
                }
            }
            return Ok(self);
        }
        Err(Failure::Malformed)
    }

    /// `self` is from the central header. A local header can have a zero for each
    /// value that a data descriptor gives (APPNOTE 4.4.4).
    fn agrees(&self, local: &Location) -> bool {
        let has_descriptor = local.flags & DATA_DESCRIPTOR != 0;
        let values = [
            (self.crc.into(), local.crc.into()),
            (self.compressed, local.compressed),
            (self.size, local.size),
        ];
        self.method == local.method
            && (self.flags ^ local.flags) & (ENCRYPTED | DATA_DESCRIPTOR) == 0
            && values
                .iter()
                .all(|(central, local)| central == local || (has_descriptor && *local == 0))
    }
}

/// A name, other than [`Entry::name`], that a different program can read for an
/// entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherName {
    /// A name from a different place. The stored name does not agree with a
    /// Unicode Path field, or the two headers or two fields do not agree.
    Different(String),
    /// The stored name in UTF-8. [`Entry::name`] is the stored name in code page
    /// 437.
    Utf8(String),
    /// The stored name in code page 437. [`Entry::name`] is the stored name in
    /// UTF-8.
    Cp437(String),
}

impl OtherName {
    /// The text of the name.
    pub fn as_str(&self) -> &str {
        match self {
            OtherName::Different(name) | OtherName::Utf8(name) | OtherName::Cp437(name) => name,
        }
    }
}

/// An entry of the central directory.
pub struct Entry {
    /// The name of the entry.
    pub name: String,
    /// The high half of the external attributes. In an archive from Unix, it is
    /// the file type and the permissions.
    pub unix_mode: u16,
    /// Tells whether the external attributes have the folder bit of MS-DOS.
    pub is_dos_folder: bool,
    raw_name: Vec<u8>,
    unicode_paths: Vec<Vec<u8>>,
    location: Location,
}

impl Entry {
    /// Tells whether the stored name is UTF-8 when bit 11 of the flags is set.
    /// Without this bit, each name is correct.
    pub fn has_correct_name(&self) -> bool {
        self.location.flags & UTF8_NAME == 0 || std::str::from_utf8(&self.raw_name).is_ok()
    }

    /// Tells whether the entry is encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.location.flags & ENCRYPTED != 0
    }

    /// The size in bytes after decompression, from the central directory.
    pub fn size(&self) -> u64 {
        self.location.size
    }

    /// The size in bytes before decompression, from the central directory.
    pub fn compressed_size(&self) -> u64 {
        self.location.compressed
    }

    /// Tells whether the entry is not longer than its data. A program that
    /// writes an archive keeps the data as it is when compression does not make
    /// the data shorter.
    pub fn is_compact(&self) -> bool {
        const HEADERS: u64 = 16;
        const DATA_PER_HEADER_BYTE: u64 = 1 << 10;
        let more = self.compressed_size().saturating_sub(self.size());
        more <= self.size() / DATA_PER_HEADER_BYTE + HEADERS
    }
}

struct Local {
    flags: u16,
    /// The place of the extra fields. The data of the entry is after them.
    extra: Range<u64>,
}

/// Decodes the name of an entry. Bit 11 of the flags tells that `raw` is UTF-8.
/// Without it, the first of `unicode_paths` is the name, and code page 437 is
/// the encoding of an entry with no such path (APPNOTE appendix D).
fn entry_name(raw: &[u8], flags: u16, unicode_paths: &[&[u8]]) -> Result<String, Failure> {
    if flags & UTF8_NAME != 0 {
        return Ok(String::from_utf8_lossy(raw).into_owned());
    }
    let path = unicode_paths.first();
    match path.and_then(|path| std::str::from_utf8(path).ok()) {
        Some(path) => Ok(path.to_owned()),
        None => cp437(raw),
    }
}

/// The names in the Info-ZIP Unicode Path fields of `extra`. A field counts only
/// when its CRC-32 is that of `raw` (APPNOTE 4.6.9).
fn unicode_paths<'b>(raw: &[u8], extra: &'b [u8]) -> Vec<&'b [u8]> {
    let mut fields = Record { bytes: extra };
    let mut next = || {
        let (id, len) = (fields.u16().ok()?, fields.u16().ok()?);
        Some((id, fields.take(len.into()).ok()?))
    };
    let mut paths = Vec::new();
    let mut raw_crc = None;
    while let Some((id, data)) = next() {
        let Some(([1, a, b, c, d], path)) = data.split_first_chunk() else {
            continue;
        };
        if id != UNICODE_PATH_EXTRA {
            continue;
        }
        let raw_crc = *raw_crc.get_or_insert_with(|| {
            let mut crc = Crc::new();
            crc.update(raw);
            crc.sum()
        });
        if u32::from_le_bytes([*a, *b, *c, *d]) == raw_crc {
            paths.push(path);
        }
    }
    paths
}

fn units_per_name_byte(name: &[u8]) -> u64 {
    match std::str::from_utf8(name) {
        Ok(_) => UNITS_PER_NAME_BYTE,
        Err(_) => UNITS_PER_WRONG_BYTE,
    }
}

fn utf8(name: &[u8], work: &Work) -> Result<String, Failure> {
    work.spend(name.len(), units_per_name_byte(name))?;
    Ok(String::from_utf8_lossy(name).into_owned())
}

fn entries(
    directory: &[u8],
    count: u64,
    work: Option<&Work>,
    is_wanted: impl Fn(&[u8]) -> bool,
) -> Result<Kept<Vec<Entry>>, Failure> {
    const UNITS_PER_COMPARISON: u64 = 280;
    const UNITS_PER_COMPARED_BYTE: usize = 3;
    let mut record = Record { bytes: directory };
    let mut names = Vec::new();
    // To release the entries can use more fuel than the run can keep.
    let mut entries = Kept::new(Vec::new());
    for _ in 0..count {
        record.signature(CENTRAL)?;
        let mut fields = Record {
            bytes: record.take(CENTRAL_LEN - CENTRAL.len())?,
        };
        let mut lens = Record {
            bytes: fields.bytes.get(24..30).unwrap_or_default(),
        };
        let (name_len, extra_len, comment_len) = (lens.u16()?, lens.u16()?, lens.u16()?);
        let name = record.take(name_len.into())?;
        let extra = record.take(extra_len.into())?;
        record.take(comment_len.into())?;
        let name_units = u64::from(name_len) * UNITS_PER_WRONG_BYTE;
        check_fuel(name_units + u64::from(extra_len) * UNITS_PER_EXTRA_BYTE)?;
        if !is_wanted(name) {
            continue;
        }
        if let Some(work) = work {
            work.spend(1, UNITS_PER_HEADER)?;
            work.spend(name.len(), units_per_name_byte(name))?;
            work.spend(extra.len(), UNITS_PER_EXTRA_BYTE)?;
        }
        fields.take(4)?;
        let (flags, method) = (fields.u16()?, fields.u16()?);
        fields.take(4)?;
        let crc = fields.u32()?;
        let (compressed, size) = (fields.u32()?, fields.u32()?);
        fields.take(10)?;
        let (attributes, offset) = (fields.u32()?, fields.u32()?);
        let location = Location {
            flags,
            method,
            crc,
            compressed: compressed.into(),
            size: size.into(),
            offset: offset.into(),
        }
        .widen(extra)?;
        let paths = unicode_paths(name, extra);
        push(&mut names, name)?;
        let entry = Entry {
            name: entry_name(name, flags, &paths)?,
            unicode_paths: paths.into_iter().map(<[u8]>::to_vec).collect(),
            unix_mode: (attributes >> 16) as u16,
            is_dos_folder: attributes & 0x10 != 0,
            raw_name: name.to_vec(),
            location,
        };
        push(&mut entries, entry)?;
    }
    let name_bytes: usize = names.iter().map(|name| name.len()).sum();
    let mean = name_bytes.div_ceil(names.len().max(1));
    let units = UNITS_PER_COMPARISON + (mean * UNITS_PER_COMPARED_BYTE) as u64;
    if !can_sort(&names, units) {
        return Err(Failure::Limit);
    }
    names.sort_unstable_by(|a, b| compare(a, b));
    let mut pairs = names.iter().zip(names.iter().skip(1));
    if pairs.any(|(a, b)| compare(a, b).is_eq()) {
        return Err(Failure::Malformed);
    }
    Ok(entries)
}

/// A ZIP archive that reads its central directory once and each entry at
/// its offset, so its memory does not depend on the size of the archive.
pub struct Archive<'i> {
    input: &'i Input,
    limits: Limits,
    entries: Kept<Vec<Entry>>,
    data_end: u64,
    inflated: u64,
    work: Work,
    has_budget: bool,
}

impl<'i> Archive<'i> {
    /// Reads the central directory of `input`.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] when the input does not start with
    /// [`LOCAL`], [`Failure::Limit`] when the directory passes a cap of
    /// `limits`, and [`Failure::Malformed`] for a directory that breaks the
    /// format.
    pub fn open(input: &'i Input, limits: Limits) -> Result<Self, Failure> {
        Self::read_directory(input, limits, None, |_| true)
    }

    /// Reads the central directory of `input` as [`Archive::open`] does. Each
    /// header and the data of each entry spend from `work`.
    ///
    /// # Errors
    ///
    /// The failures of [`Archive::open`], and [`Failure::Limit`] when the
    /// budget is too small.
    pub fn open_with(input: &'i Input, limits: Limits, work: &Work) -> Result<Self, Failure> {
        Self::read_directory(input, limits, Some(work), |_| true)
    }

    /// Reads only the entries with one of `names`, with no regard to ASCII
    /// case. This uses much less fuel for an archive with many files.
    ///
    /// # Errors
    ///
    /// The failures of [`Archive::open_with`].
    pub fn open_files(
        input: &'i Input,
        limits: Limits,
        names: &[&str],
        work: &Work,
    ) -> Result<Self, Failure> {
        Self::read_directory(input, limits, Some(work), |name: &[u8]| {
            let mut names = names.iter();
            names.any(|known| known.as_bytes().eq_ignore_ascii_case(name))
        })
    }

    fn read_directory(
        input: &'i Input,
        limits: Limits,
        work: Option<&Work>,
        is_wanted: impl Fn(&[u8]) -> bool,
    ) -> Result<Self, Failure> {
        let directory = directory(input, &limits)?;
        if let Some(work) = work {
            let bytes = directory.size.saturating_mul(UNITS_PER_SKIPPED_BYTE);
            work.spend(1, bytes)?;
            work.spend(1, directory.count.saturating_mul(UNITS_PER_SKIPPED_HEADER))?;
        }
        let bytes = read(
            input,
            directory.offset,
            directory.size,
            limits.directory_bytes,
        )?;
        Ok(Archive {
            input,
            limits,
            entries: entries(&bytes, directory.count, work, is_wanted)?,
            data_end: directory.offset,
            inflated: 0,
            work: work.cloned().unwrap_or_default(),
            has_budget: work.is_some(),
        })
    }

    /// The budget of the run. The decompression of the entries uses it.
    pub fn work(&self) -> &Work {
        &self.work
    }

    /// The entries, in the order of the central directory.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The index of the entry `name`, with no regard to ASCII case.
    pub fn find(&self, name: &str) -> Option<usize> {
        const UNITS_PER_ENTRY: u64 = 40;
        let has_fuel = proceed(self.entries.len() as u64 * UNITS_PER_ENTRY);
        let mut names = self.entries.iter().map(|entry| &entry.name);
        has_fuel
            .then(|| names.position(|found| found.eq_ignore_ascii_case(name)))
            .flatten()
    }

    /// Reads and checks the entry at `index`, at most `cap` bytes.
    ///
    /// # Errors
    ///
    /// [`Failure::Encrypted`] for an encrypted entry, [`Failure::Limit`]
    /// when the entry passes `cap` or a cap of the archive, and
    /// [`Failure::Malformed`] for an entry that breaks the format.
    pub fn read(&mut self, index: usize, cap: u64) -> Result<Vec<u8>, Failure> {
        let entry = self.entries.get(index).ok_or(Failure::Malformed)?;
        let location = entry.location;
        if entry.is_encrypted() {
            return Err(Failure::Encrypted);
        }
        if !matches!(location.method, STORED | DEFLATED) {
            return Err(Failure::Malformed);
        }
        let cap = cap
            .min(self.limits.entry_bytes)
            .min(self.limits.inflated_bytes.saturating_sub(self.inflated));
        let ratio = location.size.div_ceil(location.compressed.max(1));
        if location.size > cap
            || location.compressed > self.limits.entry_bytes
            || (location.size > RATIO_MIN_BYTES && ratio > self.limits.ratio)
        {
            return Err(Failure::Limit);
        }
        let start = self.data_start(entry)?;
        let end = start
            .checked_add(location.compressed)
            .filter(|end| *end <= self.data_end)
            .ok_or(Failure::Malformed)?;
        if self.has_budget {
            let units = location.size.saturating_mul(UNITS_PER_CONTENT_BYTE);
            let input = location.compressed.saturating_mul(UNITS_PER_INPUT_BYTE);
            self.work.spend(1, units.saturating_add(input))?;
        }
        let data = if location.method == STORED {
            if location.compressed != location.size {
                return Err(Failure::Malformed);
            }
            read(self.input, start, location.size, cap)?
        } else if self.has_budget {
            let cap = self.limits.entry_bytes;
            let data = read(self.input, start, location.compressed, cap)?;
            self.decompress(&data, location.size)?
        } else {
            inflate(self.input, start, end, location.size, &self.work)?
        };
        check_fuel(location.size.saturating_mul(UNITS_PER_CHECKED_BYTE))?;
        let mut crc = Crc::new();
        crc.update(&data);
        if crc.sum() != location.crc {
            return Err(Failure::Malformed);
        }
        self.inflated += location.size;
        Ok(data)
    }

    /// Decompresses the data of an entry with the content length `size`.
    fn decompress(&self, data: &[u8], size: u64) -> Result<Vec<u8>, Failure> {
        let size = usize::try_from(size).map_err(|_| Failure::Limit)?;
        let mut out = Vec::new();
        out.try_reserve_exact(size).map_err(|_| Failure::Limit)?;
        let taken = deflate::decompress(data, &mut out, size, Failure::Malformed, &self.work)?;
        let is_complete = out.len() == size && taken == data.len();
        is_complete.then_some(out).ok_or(Failure::Malformed)
    }

    /// The names that a different program can read for the entry at `index`,
    /// from the stored name and from the Unicode Path fields of both headers.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for a local header that is not the header of the
    /// entry, and [`Failure::Limit`] when the budget is too small.
    pub fn other_names(&self, index: usize) -> Result<Vec<OtherName>, Failure> {
        let entry = self.entries.get(index).ok_or(Failure::Malformed)?;
        let local = self.local(entry)?;
        let len = local.extra.end - local.extra.start;
        self.work.spend(len as usize, UNITS_PER_EXTRA_BYTE)?;
        let extra = read(self.input, local.extra.start, len, len)?;
        let name = entry.name.as_bytes();
        let mut paths = unicode_paths(&entry.raw_name, &extra);
        let has_other_flag = (local.flags ^ entry.location.flags) & UTF8_NAME != 0;
        let local_name = if has_other_flag {
            self.work
                .spend(entry.raw_name.len(), UNITS_PER_WRONG_BYTE)?;
            Some(entry_name(&entry.raw_name, local.flags, &paths)?)
        } else {
            None
        };
        paths.extend(entry.unicode_paths.iter().map(Vec::as_slice));
        let others = paths.iter().filter(|path| **path != name);
        let others = others.map(|path| utf8(path, &self.work).map(OtherName::Different));
        let mut names = others.collect::<Result<Vec<_>, _>>()?;
        let local_name = local_name.filter(|local| *local != entry.name);
        names.extend(local_name.map(OtherName::Different));
        if entry.location.flags & UTF8_NAME == 0 {
            names.extend(self.other_reading(entry, !paths.is_empty())?);
        }
        Ok(names)
    }

    /// The name that a program with no regard to Unicode Path fields, or with a
    /// different encoding, reads for `entry`. Bit 11 is not set. A stored name that
    /// is not UTF-8 has a different reading only when the entry `has_path`, and
    /// the path is not the stored name in code page 437.
    fn other_reading(&self, entry: &Entry, has_path: bool) -> Result<Option<OtherName>, Failure> {
        let raw = entry.raw_name.as_slice();
        let is_name = raw == entry.name.as_bytes();
        let is_utf8 = std::str::from_utf8(raw).is_ok();
        let is_old = !has_path && !is_utf8;
        if is_old || (is_name && raw.is_ascii()) {
            return Ok(None);
        }
        self.work.spend(raw.len(), UNITS_PER_WRONG_BYTE)?;
        let old = cp437(raw)?;
        Ok(if is_name {
            Some(OtherName::Cp437(old))
        } else if old != entry.name {
            Some(OtherName::Different(utf8(raw, &self.work)?))
        } else if is_utf8 {
            Some(OtherName::Utf8(utf8(raw, &self.work)?))
        } else {
            None
        })
    }

    fn data_start(&self, entry: &Entry) -> Result<u64, Failure> {
        self.local(entry).map(|local| local.extra.end)
    }

    fn local(&self, entry: &Entry) -> Result<Local, Failure> {
        let name = entry.raw_name.as_slice();
        let header_len = LOCAL_LEN + name.len() as u64;
        let header = read(self.input, entry.location.offset, header_len, header_len)?;
        let mut local = Record { bytes: &header };
        local.signature(*LOCAL)?;
        local.take(2)?;
        let (flags, method) = (local.u16()?, local.u16()?);
        local.take(4)?;
        let location = Location {
            flags,
            method,
            crc: local.u32()?,
            compressed: local.u32()?.into(),
            size: local.u32()?.into(),
            offset: 0,
        };
        let (name_len, extra_len) = (local.u16()?, local.u16()?);
        if local.take(name_len.into())? != name {
            return Err(Failure::Malformed);
        }
        let start = entry.location.offset.saturating_add(header_len);
        let extra_len = u64::from(extra_len);
        let location = if [location.compressed, location.size].contains(&WIDE) {
            self.work.spend(extra_len as usize, UNITS_PER_EXTRA_BYTE)?;
            location.widen(&read(self.input, start, extra_len, extra_len)?)?
        } else {
            location
        };
        if !entry.location.agrees(&location) {
            return Err(Failure::Malformed);
        }
        Ok(Local {
            flags,
            extra: start..start.saturating_add(extra_len),
        })
    }
}

fn inflate(
    input: &Input,
    mut offset: u64,
    end: u64,
    size: u64,
    work: &Work,
) -> Result<Vec<u8>, Failure> {
    check_fuel(size)?;
    let size = usize::try_from(size).map_err(|_| Failure::Limit)?;
    let mut out = Vec::new();
    // Data that is longer than its size writes the last byte.
    out.try_reserve_exact(size.saturating_add(1))
        .map_err(|_| Failure::Limit)?;
    out.resize(size.saturating_add(1), 0);
    let mut inflater = Inflater::new(work);
    let mut chunk = vec![0; (end - offset).min(MAX_READ as u64) as usize];
    let (mut start, mut filled, mut len) = (0, 0, 0);
    loop {
        if start == filled && offset < end {
            filled = (end - offset).min(chunk.len() as u64) as usize;
            let buf = chunk.get_mut(..filled).ok_or(Failure::Malformed)?;
            check_fuel(filled as u64)?;
            input.read_exact_at(offset, buf).map_err(read_failure)?;
            offset += filled as u64;
            start = 0;
        }
        let pending = chunk.get(start..filled).ok_or(Failure::Malformed)?;
        let room = out.get_mut(len..).unwrap_or_default();
        let step = inflater.step(pending, room)?;
        start += step.taken;
        len += step.written;
        if len > size {
            return Err(Failure::Malformed);
        }
        if step.is_end {
            out.truncate(size);
            let is_complete = len == size && start == filled && offset == end;
            return is_complete.then_some(out).ok_or(Failure::Malformed);
        }
    }
}
