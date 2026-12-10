//! Bounded ZIP archive reader and deterministic ZIP writer.
//!
//! Both parts are built directly on `flate2`. They support the `Stored`
//! (method 0) and `Deflated` (method 8) compression methods, UTF-8 entry
//! names (general purpose flag bit 11), data descriptors (flag bit 3), and
//! ZIP64 sizes, offsets, and entry counts. The reader rejects encrypted
//! entries and all other compression methods.

use weavon_ast::sort::SortCold;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{self, Write};

use flate2::write::DeflateEncoder;
use flate2::{Compression, Decompress, FlushDecompress, Status};
use weavon_ast::Text;
use weavon_core::shared::civil_date;
use weavon_core::{CompatMode, Error, Limits};

use weavon_core::cfb::{self, CompoundFile};

mod sequential;

/// Threshold above which compression-ratio protection is checked (1 MiB).
const RATIO_CHECK_MIN_BYTES: u64 = 1 << 20;

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;

const CENTRAL_LEN: usize = 46;
const EOCD_LEN: usize = 22;
const ZIP64_EOCD_LEN: usize = 56;
const ZIP64_LOCATOR_LEN: usize = 20;
const MAX_COMMENT_LEN: usize = 65_535;

const ZIP64_EXTRA_ID: u16 = 0x0001;
const UNICODE_PATH_EXTRA_ID: u16 = 0x7075;

const FLAG_ENCRYPTED: u16 = 1;
const FLAG_UTF8: u16 = 1 << 11;
/// Flag bit 3: the CRC and sizes follow the data in a data descriptor, and
/// the local header may hold zeros for them.
const FLAG_DESCRIPTOR: u16 = 1 << 3;
/// The flag bits that must be the same in the local and central headers.
const FLAGS_MUST_MATCH: u16 = FLAG_ENCRYPTED | FLAG_DESCRIPTOR | FLAG_UTF8;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

/// The 16-bit field value that means "see the ZIP64 record".
const SENTINEL16: u16 = u16::MAX;
/// The 32-bit field value that means "see the ZIP64 extra field or record".
const SENTINEL32: u64 = 0xFFFF_FFFF;

/// The most end-of-central-directory candidates that one open tries to parse.
/// The limit bounds the work on crafted input with many signatures.
const MAX_EOCD_ATTEMPTS: usize = 32;

/// Unix regular file with mode `rw-r--r--`, written in the external attributes.
const UNIX_FILE_MODE: u32 = 0o100_644;
/// "Version made by" host system: Unix.
const HOST_UNIX: u16 = 3 << 8;
/// DOS time and date for `1980-01-01 00:00:00`.
const DOS_EPOCH: (u16, u16) = (0, (1 << 5) | 1);

/// Resource bounds enforced when reading a ZIP archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Maximum compressed archive input size in bytes.
    pub max_input: u64,
    /// Maximum number of entries in the archive.
    pub max_entries: usize,
    /// Maximum cumulative decompressed bytes read from the archive.
    pub max_total: u64,
    /// Maximum decompressed bytes for any single entry.
    pub max_entry: u64,
    /// Optional maximum decompression ratio (`decompressed / compressed`) for
    /// entries larger than 1 MiB. `None` disables the ratio check.
    pub max_ratio: Option<u64>,
}

impl ArchiveLimits {
    /// Derives archive bounds from [`weavon_core::Limits`].
    pub fn from_limits(limits: &Limits) -> Self {
        Self {
            max_input: limits.max_input_size,
            max_entries: limits.max_archive_entries,
            max_total: limits.max_archive_size,
            max_entry: limits.max_resource_size.min(limits.max_archive_size),
            max_ratio: Some(1_000),
        }
    }
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self::from_limits(&Limits::default())
    }
}

/// Errors returned by [`Archive`] and [`ArchiveWriter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    /// Archive input exceeded `max_input` before opening.
    InputTooLarge {
        /// Actual byte length.
        size: u64,
        /// Configured limit.
        limit: u64,
    },
    /// Input had fewer than 4 bytes (`not enough bytes` in Pandoc).
    NotEnoughBytes,
    /// Input is not a valid ZIP archive (`Did not find end of central directory signature`).
    NoCentralDirectory,
    /// The archive is cut off. It starts with a ZIP local file header and has
    /// no end-of-central-directory record (`not enough bytes` in Pandoc).
    Truncated,
    /// Input is an OLE compound file, not a ZIP archive (`Did not find end of
    /// central directory signature` in Pandoc).
    CompoundFile(CompoundFile),
    /// Archive contained more entries than `max_entries`.
    TooManyEntries {
        /// Entry count in the archive.
        count: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Archive contained duplicate entry names.
    DuplicateNames,
    /// A single entry decompressed beyond `max_entry`.
    EntryTooLarge {
        /// Entry name.
        name: Text,
        /// Configured limit.
        limit: u64,
    },
    /// Cumulative decompressed bytes exceeded `max_total`.
    TotalTooLarge {
        /// Configured limit.
        limit: u64,
    },
    /// An entry exceeded the maximum decompression ratio (zip-bomb guard).
    CompressionRatioExceeded {
        /// Entry name.
        name: Text,
        /// Observed decompression ratio.
        ratio: u64,
        /// Configured limit.
        limit: u64,
    },
    /// Archive or entry was corrupt (bad CRC, inflate error, etc.).
    Corrupt {
        /// Entry name, or empty for archive-level errors.
        name: Text,
        /// Error detail.
        detail: Text,
    },
    /// The archive breaks a rule of the layout that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads. Only
    /// [`Archive::open_in_mode`] in compat mode returns it.
    Malformed(Malformed),
    /// Error while writing a ZIP archive.
    Write {
        /// Error detail.
        detail: Text,
    },
}

/// A fault in the layout that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads. Each display text is the
/// text of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Malformed {
    /// A header names a compression method other than stored or deflated.
    UnknownMethod(u16),
    /// A local header holds the ZIP64 compressed size.
    Zip64,
    /// A central entry points to an offset with no local entry.
    NoDataAtOffset(u64),
    /// Stored data with a data descriptor and no descriptor signature after it.
    NoDescriptorSignature,
    /// The data descriptor names a compressed size that differs from the data.
    DescriptorSize {
        /// The size in the data descriptor.
        expected: u32,
        /// The length of the data.
        got: u64,
    },
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Malformed::UnknownMethod(method) => write!(f, "Unknown compression method {method}"),
            Malformed::Zip64 => f.write_str("Can't read ZIP64 archive."),
            Malformed::NoDataAtOffset(offset) => {
                write!(f, "Unable to find data at offset {offset}")
            }
            Malformed::NoDescriptorSignature => {
                f.write_str("getCompressedData can't find data descriptor signature")
            }
            Malformed::DescriptorSize { expected, got } => write!(
                f,
                "Content size mismatch in data descriptor record: expected {expected}, got {got} bytes"
            ),
        }
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::InputTooLarge { size, limit } => {
                write!(f, "archive size {size} exceeds limit of {limit} bytes")
            }
            ArchiveError::NotEnoughBytes | ArchiveError::Truncated => {
                f.write_str("not enough bytes")
            }
            ArchiveError::NoCentralDirectory | ArchiveError::CompoundFile(_) => {
                f.write_str("Did not find end of central directory signature")
            }
            ArchiveError::TooManyEntries { count, limit } => {
                write!(f, "archive has {count} entries, exceeding limit of {limit}")
            }
            ArchiveError::DuplicateNames => f.write_str("archive contains duplicate entry names"),
            ArchiveError::EntryTooLarge { name, limit } => {
                write!(f, "archive entry '{name}' exceeds limit of {limit} bytes")
            }
            ArchiveError::TotalTooLarge { limit } => {
                write!(
                    f,
                    "decompressed archive size exceeds limit of {limit} bytes"
                )
            }
            ArchiveError::CompressionRatioExceeded { name, ratio, limit } => {
                write!(
                    f,
                    "archive entry '{name}' has compression ratio {ratio}x, exceeding limit of {limit}x"
                )
            }
            ArchiveError::Corrupt { name, detail } if name.is_empty() => {
                write!(f, "corrupt archive: {detail}")
            }
            ArchiveError::Corrupt { name, detail } => {
                write!(f, "corrupt archive entry '{name}': {detail}")
            }
            ArchiveError::Malformed(fault) => fault.fmt(f),
            ArchiveError::Write { detail } => write!(f, "failed to write archive: {detail}"),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl ArchiveError {
    /// Returns the native-mode refusal that names why a `format` file (for
    /// example `DOCX`) is not a readable archive and says what the user can
    /// do. Returns `None` in compat mode and for an error with no named
    /// cause.
    pub fn native_refusal(&self, format: &str, mode: CompatMode) -> Option<Error> {
        if !mode.is_native() {
            return None;
        }
        let message = match self {
            ArchiveError::Truncated => format!(
                "The {format} file is cut off. Its ZIP archive has no end-of-central-directory record, so the archive is incomplete and invalid. Get a complete copy of the file and convert it again."
            ),
            ArchiveError::CompoundFile(CompoundFile::Encrypted) => format!(
                "The {format} file is encrypted with a password. It is an encrypted OLE compound file, not a ZIP archive, so Weavon cannot read it. Open it in {} and save it with no password.",
                office_program(format)
            ),
            ArchiveError::CompoundFile(CompoundFile::Binary) => format!(
                "The {format} file is a legacy binary Office file (an OLE compound file), not a ZIP archive. Open it in {} and save it in the {format} format.",
                office_program(format)
            ),
            _ => return None,
        };
        Some(Error::Parse(message.into()))
    }

    /// Returns the error for a reference document `name` whose archive does
    /// not open. The message starts with `Could not parse reference-doc
    /// "NAME": `, as in Pandoc. In native mode the [`ArchiveError::native_refusal`]
    /// of a `format` file follows, when the error has a named cause.
    pub fn reference_doc_error(&self, format: &str, name: &str, mode: CompatMode) -> Error {
        let cause = match self.native_refusal(format, mode) {
            Some(Error::Parse(refusal)) => refusal.to_string(),
            _ => self.to_string(),
        };
        Error::Parse(format!("Could not parse reference-doc {name:?}: {cause}").into())
    }
}

fn office_program(format: &str) -> &'static str {
    match format {
        "DOCX" => "Microsoft Word",
        "PPTX" => "Microsoft PowerPoint",
        "XLSX" => "Microsoft Excel",
        _ => "the program that made it",
    }
}

fn corrupt(name: &str, detail: impl AsRef<str>) -> ArchiveError {
    corrupt_str(name, detail.as_ref())
}

#[cold]
#[inline(never)]
fn corrupt_str(name: &str, detail: &str) -> ArchiveError {
    ArchiveError::Corrupt {
        name: name.into(),
        detail: detail.into(),
    }
}

fn write_error(detail: impl AsRef<str>) -> ArchiveError {
    write_error_str(detail.as_ref())
}

#[cold]
#[inline(never)]
fn write_error_str(detail: &str) -> ArchiveError {
    ArchiveError::Write {
        detail: detail.into(),
    }
}

// ---------------------------------------------------------------------------
// CRC-32 (IEEE 802.3 via flate2 / zlib-rs)
// ---------------------------------------------------------------------------

/// Computes the IEEE CRC-32 checksum of `bytes` using `flate2::Crc`
/// (hardware-accelerated via `zlib-rs`).
fn crc32_bytes(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

// ---------------------------------------------------------------------------
// Little-endian field access
// ---------------------------------------------------------------------------

/// A little-endian field cursor over a byte slice. Each read returns `None`
/// instead of reading past the end.
struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    fn at(bytes: &'a [u8], pos: usize) -> Option<Self> {
        bytes.get(pos..).map(|rest| Self { rest })
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.rest.split_at_checked(len)?;
        self.rest = tail;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
}

fn le_u16(bytes: &[u8], pos: usize) -> Option<u16> {
    Fields::at(bytes, pos)?.u16()
}

fn le_u32(bytes: &[u8], pos: usize) -> Option<u32> {
    Fields::at(bytes, pos)?.u32()
}

fn le_u64(bytes: &[u8], pos: usize) -> Option<u64> {
    Fields::at(bytes, pos)?.u64()
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Returns the data of the first extra field with header `id`.
fn extra_field(extra: &[u8], id: u16) -> Option<&[u8]> {
    let mut fields = Fields { rest: extra };
    while let (Some(header), Some(len)) = (fields.u16(), fields.u16()) {
        let data = fields.take(usize::from(len))?;
        if header == id {
            return Some(data);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// End of central directory
// ---------------------------------------------------------------------------

/// Yields each end-of-central-directory signature position in the last
/// 65,535 + 22 bytes whose comment length fits the input, from the end.
fn next_eocd(bytes: &[u8], cursor: &mut Option<usize>, first: usize) -> Option<usize> {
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

fn eocd_start(bytes: &[u8]) -> (Option<usize>, usize) {
    let first = bytes.len().saturating_sub(EOCD_LEN + MAX_COMMENT_LEN);
    (bytes.len().checked_sub(EOCD_LEN), first)
}

/// Returns the position of the ZIP64 end-of-central-directory record that the
/// locator directly before `eocd` names, if both records are valid.
fn zip64_eocd(bytes: &[u8], eocd: usize) -> Option<usize> {
    let locator = eocd.checked_sub(ZIP64_LOCATOR_LEN)?;
    if le_u32(bytes, locator)? != ZIP64_LOCATOR_SIG {
        return None;
    }
    let record = usize::try_from(le_u64(bytes, locator + 8)?).ok()?;
    let fits = record
        .checked_add(ZIP64_EOCD_LEN)
        .is_some_and(|end| end <= locator);
    (fits && le_u32(bytes, record)? == ZIP64_EOCD_SIG).then_some(record)
}

/// Pre-checks the raw end-of-central-directory (and ZIP64 record when present)
/// entry count of every candidate before the central directory is parsed,
/// preventing unbounded allocation on crafted archives.
fn precheck_eocd_entry_count(bytes: &[u8], max_entries: usize) -> Result<(), ArchiveError> {
    let (mut cursor, first) = eocd_start(bytes);
    while let Some(eocd) = next_eocd(bytes, &mut cursor, first) {
        let declared = match zip64_eocd(bytes, eocd) {
            Some(record) => le_u64(bytes, record + 24)
                .unwrap_or(0)
                .max(le_u64(bytes, record + 32).unwrap_or(0)),
            None => u64::from(
                le_u16(bytes, eocd + 8)
                    .unwrap_or(0)
                    .max(le_u16(bytes, eocd + 10).unwrap_or(0)),
            ),
        };
        if declared > max_entries as u64 {
            return Err(ArchiveError::TooManyEntries {
                count: usize::try_from(declared).unwrap_or(usize::MAX),
                limit: max_entries,
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Central directory
// ---------------------------------------------------------------------------

/// One central directory entry, with offsets relative to the input start.
#[derive(Debug, Clone, Copy)]
struct Entry<'a> {
    /// Raw name bytes from the central directory.
    raw: &'a [u8],
    /// The name, when the entry is addressable by its raw UTF-8 bytes.
    name: Option<&'a str>,
    flags: u16,
    method: u16,
    time: u16,
    date: u16,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
    header_start: u64,
    /// The end of the bytes that the entry may use: the next local header or
    /// the central directory start, whichever comes first.
    end: u64,
}

struct Directory<'a> {
    entries: Vec<Entry<'a>>,
    start: u64,
}

/// Parses the central directory that the record at `eocd` describes.
fn parse_directory(bytes: &[u8], eocd: usize) -> Option<Directory<'_>> {
    let mut fields = Fields::at(bytes, eocd + 10)?;
    let mut count = u64::from(fields.u16()?);
    let mut size = u64::from(fields.u32()?);
    let mut offset = u64::from(fields.u32()?);
    let mut end = eocd;
    if let Some(record) = zip64_eocd(bytes, eocd) {
        let mut fields = Fields::at(bytes, record + 32)?;
        count = fields.u64()?;
        size = fields.u64()?;
        offset = fields.u64()?;
        end = record;
    }
    // Bytes in front of the archive (for example a self-extractor stub) move
    // every offset by the same amount.
    let start = (end as u64).checked_sub(size)?;
    let prefix = start.checked_sub(offset)?;
    let directory = bytes.get(usize::try_from(start).ok()?..end)?;
    let count = usize::try_from(count).ok()?;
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

fn parse_central_entry<'a>(fields: &mut Fields<'a>, prefix: u64) -> Option<Entry<'a>> {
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
fn addressable_name<'a>(raw: &'a [u8], flags: u16, extra: &[u8]) -> Option<&'a str> {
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
fn ends_file(bytes: &[u8], eocd: usize) -> bool {
    le_u16(bytes, eocd + 20).is_some_and(|len| eocd + EOCD_LEN + usize::from(len) == bytes.len())
}

/// Returns `true` when a directory with no entries follows a local header, so
/// the directory cannot belong to the archive.
fn orphans_data(bytes: &[u8], dir: &Directory<'_>) -> bool {
    dir.entries.is_empty() && le_u32(bytes, 0) == Some(LOCAL_SIG)
}

fn missing_directory(bytes: &[u8], saw_eocd: bool) -> ArchiveError {
    if !saw_eocd && le_u32(bytes, 0) == Some(LOCAL_SIG) {
        return ArchiveError::Truncated;
    }
    ArchiveError::NoCentralDirectory
}

/// Sets each entry end to the next local header start or to the directory
/// start. Entries that share a local header get no data, so overlapping
/// entries cannot reuse compressed bytes.
fn set_entry_ends(entries: &mut [Entry<'_>], directory_start: u64) {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_cold_by_key(|&idx| entries[idx].header_start);
    let starts: Vec<u64> = order.iter().map(|&idx| entries[idx].header_start).collect();
    for (pos, &idx) in order.iter().enumerate() {
        let start = starts[pos];
        let shared = pos.checked_sub(1).is_some_and(|prev| starts[prev] == start);
        let next = starts.get(pos + 1).copied().unwrap_or(directory_start);
        entries[idx].end = if shared || next == start {
            start
        } else {
            next.min(directory_start)
        };
    }
}

// ---------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------

/// How an [`Archive`] found its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// The central directory from the end record names each entry. A read
    /// checks the local header, the size and the CRC-32 of the entry.
    Directory,
    /// The layout that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads. The data range of each entry is
    /// known at open, and a read checks only the limits.
    Sequential,
}

/// A bounded, read-only ZIP archive backed by an in-memory byte slice.
pub struct Archive<'a> {
    bytes: &'a [u8],
    limits: ArchiveLimits,
    layout: Layout,
    entries: Vec<Entry<'a>>,
    index: HashMap<&'a str, usize>,
    used: u64,
}

impl<'a> Archive<'a> {
    /// Opens a ZIP archive from `bytes`, validating input size, entry count,
    /// duplicate entry names, and UTF-8 addressability.
    pub fn open(bytes: &'a [u8], limits: ArchiveLimits) -> Result<Self, ArchiveError> {
        Self::open_in_mode(bytes, limits, CompatMode::Native)
    }

    /// Opens a ZIP archive from `bytes` as `mode` reads it. In compat mode
    /// the reader accepts and refuses the archives that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> accepts
    /// and refuses, with the same messages, and a later entry with the name
    /// of an earlier entry stays hidden. The limits apply in each mode.
    pub fn open_in_mode(
        bytes: &'a [u8],
        mut limits: ArchiveLimits,
        mode: CompatMode,
    ) -> Result<Self, ArchiveError> {
        let size = bytes.len() as u64;
        if size > limits.max_input {
            return Err(ArchiveError::InputTooLarge {
                size,
                limit: limits.max_input,
            });
        }
        if bytes.len() < 4 {
            return Err(ArchiveError::NotEnoughBytes);
        }
        // A compound file is not an archive, also when a ZIP archive follows
        // it. <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does not read such a file either.
        if let Some(file) = cfb::sniff(bytes) {
            return Err(ArchiveError::CompoundFile(file));
        }
        if let Some(ratio) = limits.max_ratio {
            limits.max_total = limits
                .max_total
                .min(size.saturating_mul(ratio).max(RATIO_CHECK_MIN_BYTES));
        }
        if !mode.is_native() {
            let entries = sequential::entries(bytes, &limits)?;
            let mut index = HashMap::with_capacity(entries.len());
            for (idx, entry) in entries.iter().enumerate() {
                if let Some(name) = entry.name {
                    index.entry(name).or_insert(idx);
                }
            }
            return Ok(Self {
                bytes,
                limits,
                layout: Layout::Sequential,
                entries,
                index,
                used: 0,
            });
        }
        precheck_eocd_entry_count(bytes, limits.max_entries)?;
        let (mut cursor, first) = eocd_start(bytes);
        let mut directory = None;
        let mut saw_eocd = false;
        for _ in 0..MAX_EOCD_ATTEMPTS {
            let Some(eocd) = next_eocd(bytes, &mut cursor, first) else {
                break;
            };
            saw_eocd |= ends_file(bytes, eocd);
            if let Some(dir) = parse_directory(bytes, eocd).filter(|dir| !orphans_data(bytes, dir))
            {
                directory = Some(dir);
                break;
            }
        }
        let Directory { mut entries, start } =
            directory.ok_or_else(|| missing_directory(bytes, saw_eocd))?;
        let count = entries.len();
        if count > limits.max_entries {
            return Err(ArchiveError::TooManyEntries {
                count,
                limit: limits.max_entries,
            });
        }
        let mut seen = HashSet::with_capacity(count);
        if !entries.iter().all(|entry| seen.insert(entry.raw)) {
            return Err(ArchiveError::DuplicateNames);
        }
        set_entry_ends(&mut entries, start);
        let index = entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| Some((entry.name?, idx)))
            .collect();
        Ok(Self {
            bytes,
            limits,
            layout: Layout::Directory,
            entries,
            index,
            used: 0,
        })
    }

    /// Returns the total number of entries in the archive.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the archive has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the cumulative decompressed bytes read so far.
    pub fn used_bytes(&self) -> u64 {
        self.used
    }

    /// Returns `true` if an addressable entry with exact raw name `name` exists.
    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// Returns all addressable entry names in archive order.
    pub fn entry_names(&self) -> Vec<&str> {
        self.entries.iter().filter_map(|entry| entry.name).collect()
    }

    /// Returns the DOS modification time of the entry as Unix seconds.
    pub fn entry_modified(&self, idx: usize) -> Option<i64> {
        let entry = self.entries.get(idx)?;
        let [year, month, day, hour, minute, second] = dos_date_time(entry.date, entry.time)?;
        // Days since 1970-01-01, with March as the first month of the year.
        let year = year - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month_from_march = if month > 2 { month - 3 } else { month + 9 };
        let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
        let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
            + day_of_year
            - 719_468;
        Some(days * 86_400 + hour * 3600 + minute * 60 + second)
    }

    /// Reads an entry by exact raw name. Returns `Ok(None)` if absent or not
    /// addressable. Enforces `max_entry`, `max_total`, and `max_ratio`.
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, ArchiveError> {
        let Some(&idx) = self.index.get(name) else {
            return Ok(None);
        };
        self.read_index(idx).map(Some)
    }

    /// Reads the entry at `idx`, enforcing per-entry, cumulative, and ratio limits.
    pub fn read_index(&mut self, idx: usize) -> Result<Vec<u8>, ArchiveError> {
        let entry = *self
            .entries
            .get(idx)
            .ok_or_else(|| corrupt("", format!("no entry at index {idx}")))?;
        let name = entry.name.unwrap_or("");
        // The size and the CRC-32 that the data must have, when known.
        let (data, expected) = match self.layout {
            Layout::Directory => {
                if entry.flags & FLAG_ENCRYPTED != 0 {
                    return Err(corrupt(name, "encrypted entries are not supported"));
                }
                let data =
                    entry_data(self.bytes, &entry).map_err(|detail| corrupt(name, detail))?;
                (data, Some((entry.uncompressed, entry.crc)))
            }
            Layout::Sequential => (
                &self.bytes[entry.header_start as usize..entry.end as usize],
                None,
            ),
        };
        if !matches!(entry.method, STORED | DEFLATED) {
            return Err(corrupt(
                name,
                format!("unsupported compression method {}", entry.method),
            ));
        }
        let compressed = data.len() as u64;
        let declared = match expected {
            Some((size, _)) => size,
            None if entry.method == STORED => compressed,
            None => 0,
        };
        let remaining_total = self.limits.max_total.saturating_sub(self.used);
        // Reject a declared size over a limit before any byte inflates.
        if let Some(max_ratio) = self.limits.max_ratio
            && declared > RATIO_CHECK_MIN_BYTES
        {
            let ratio = declared.div_ceil(compressed.max(1));
            if ratio > max_ratio {
                return Err(ArchiveError::CompressionRatioExceeded {
                    name: name.into(),
                    ratio,
                    limit: max_ratio,
                });
            }
        }
        if declared > self.limits.max_entry {
            return Err(ArchiveError::EntryTooLarge {
                name: name.into(),
                limit: self.limits.max_entry,
            });
        }
        if declared > remaining_total {
            return Err(ArchiveError::TotalTooLarge {
                limit: self.limits.max_total,
            });
        }

        if entry.method == STORED && compressed == declared {
            self.used = self.used.saturating_add(declared);
            if let Some((_, crc)) = expected
                && crc32_bytes(data) != crc
            {
                return Err(corrupt(name, "CRC-32 does not match the central directory"));
            }
            return Ok(data.to_vec());
        }

        let read_cap = self.limits.max_entry.min(remaining_total);

        if entry.method == STORED {
            let read_limit = declared.min(read_cap).saturating_add(1);
            let actual = compressed.min(read_limit);
            self.used = self.used.saturating_add(actual);
            if actual > self.limits.max_entry {
                return Err(ArchiveError::EntryTooLarge {
                    name: name.into(),
                    limit: self.limits.max_entry,
                });
            }
            if let Some(max_ratio) = self.limits.max_ratio
                && actual > RATIO_CHECK_MIN_BYTES
            {
                let ratio = actual.div_ceil(compressed.max(1));
                if ratio > max_ratio {
                    return Err(ArchiveError::CompressionRatioExceeded {
                        name: name.into(),
                        ratio,
                        limit: max_ratio,
                    });
                }
            }
            if self.used > self.limits.max_total {
                return Err(ArchiveError::TotalTooLarge {
                    limit: self.limits.max_total,
                });
            }
            return Err(corrupt(
                name,
                "entry size does not match the declared uncompressed size",
            ));
        }

        if entry.method != DEFLATED {
            return Err(corrupt(
                name,
                format!("unsupported compression method {}", entry.method),
            ));
        }

        let ratio_cap = self.limits.max_ratio.map_or(u64::MAX, |max_ratio| {
            RATIO_CHECK_MIN_BYTES.max(max_ratio.saturating_mul(compressed.max(1)))
        });
        // Maximum valid output bytes that can satisfy declared, entry/total,
        // and compression-ratio limits before a 1-byte overflow probe.
        let target = expected.map_or(u64::MAX, |(size, _)| size);
        let safe_target = target.min(read_cap).min(ratio_cap);
        let initial_cap = usize::try_from(safe_target.min(MAX_PREALLOC_BYTES)).unwrap_or(0);
        let mut buf = Vec::with_capacity(initial_cap);
        let mut actual: u64 = 0;
        let mut crc = flate2::Crc::new();
        let mut decomp = Decompress::new(false);
        let mut in_pos = 0usize;
        let mut stream_done = false;

        // Inflate directly into `buf`'s spare capacity (zero intermediate chunk
        // copy) while bounding buffer growth to `safe_target`.
        while actual < safe_target {
            if buf.len() == buf.capacity() {
                let Some(extra) = next_zip_buffer_extra(buf.len(), 1, safe_target, read_cap) else {
                    break;
                };
                buf.reserve_exact(extra);
            }
            let prev_in = decomp.total_in();
            let prev_out = decomp.total_out();
            let prev_len = buf.len();
            let status = decomp
                .decompress_vec(&data[in_pos..], &mut buf, FlushDecompress::None)
                .map_err(|error| corrupt(name, error.to_string()))?;
            let consumed = (decomp.total_in() - prev_in) as usize;
            let produced = decomp.total_out() - prev_out;
            in_pos += consumed;
            actual = actual.saturating_add(produced);
            // Charge inflated bytes immediately so failed reads (CRC/ratio/limit)
            // cannot escape the cumulative archive budget.
            self.used = self.used.saturating_add(produced);
            if buf.len() > prev_len {
                crc.update(&buf[prev_len..]);
            }
            match status {
                Status::StreamEnd => {
                    stream_done = true;
                    break;
                }
                Status::Ok => {
                    if consumed == 0 && produced == 0 {
                        return Err(corrupt(name, "truncated deflate stream"));
                    }
                }
                Status::BufError => {
                    if buf.len() < buf.capacity()
                        && (in_pos >= data.len() || (consumed == 0 && produced == 0))
                    {
                        return Err(corrupt(name, "truncated deflate stream"));
                    }
                }
            }
        }

        // Probe one byte past `safe_target` when the stream has not yet emitted
        // `Status::StreamEnd`, detecting lying sizes and limit violations
        // without allocating past `safe_target`.
        if !stream_done {
            let mut probe = [0u8; 1];
            loop {
                let prev_in = decomp.total_in();
                let prev_out = decomp.total_out();
                let status = decomp
                    .decompress(&data[in_pos..], &mut probe, FlushDecompress::None)
                    .map_err(|error| corrupt(name, error.to_string()))?;
                let consumed = (decomp.total_in() - prev_in) as usize;
                let produced = decomp.total_out() - prev_out;
                in_pos += consumed;
                actual = actual.saturating_add(produced);
                self.used = self.used.saturating_add(produced);
                if actual > self.limits.max_entry {
                    return Err(ArchiveError::EntryTooLarge {
                        name: name.into(),
                        limit: self.limits.max_entry,
                    });
                }
                if let Some(max_ratio) = self.limits.max_ratio
                    && actual > RATIO_CHECK_MIN_BYTES
                {
                    let ratio = actual.div_ceil(compressed.max(1));
                    if ratio > max_ratio {
                        return Err(ArchiveError::CompressionRatioExceeded {
                            name: name.into(),
                            ratio,
                            limit: max_ratio,
                        });
                    }
                }
                if self.used > self.limits.max_total {
                    return Err(ArchiveError::TotalTooLarge {
                        limit: self.limits.max_total,
                    });
                }
                if produced > 0 {
                    break;
                }
                match status {
                    Status::StreamEnd => break,
                    Status::Ok if consumed > 0 => continue,
                    Status::Ok | Status::BufError => {
                        return Err(corrupt(name, "truncated deflate stream"));
                    }
                }
            }
        }

        let Some((size, expected_crc)) = expected else {
            return Ok(buf);
        };
        if actual != size {
            return Err(corrupt(
                name,
                "entry size does not match the declared uncompressed size",
            ));
        }
        if crc.sum() != expected_crc {
            return Err(corrupt(name, "CRC-32 does not match the central directory"));
        }
        Ok(buf)
    }
}

/// Returns the compressed bytes of `entry` after its local header.
///
/// The local header must agree with the central directory: the signature,
/// the compression method, the flag bits of [`FLAGS_MUST_MATCH`], the name,
/// and the CRC and sizes. With flag bit 3, the local CRC and sizes may be
/// zero, and the central directory values apply. The whole compressed range
/// must end before the next entry or the central directory.
fn entry_data<'a>(bytes: &'a [u8], entry: &Entry<'_>) -> Result<&'a [u8], &'static str> {
    const OUT_OF_BOUNDS: &str = "local file header is invalid or out of bounds";
    let start = usize::try_from(entry.header_start).map_err(|_| OUT_OF_BOUNDS)?;
    let end = usize::try_from(entry.end).map_err(|_| OUT_OF_BOUNDS)?;
    let mut fields = Fields {
        rest: bytes.get(start..end).ok_or(OUT_OF_BOUNDS)?,
    };
    let mut header = || -> Option<_> {
        if fields.u32()? != LOCAL_SIG {
            return None;
        }
        fields.take(2)?; // version needed
        let flags = fields.u16()?;
        let method = fields.u16()?;
        fields.take(4)?; // time, date
        let crc = fields.u32()?;
        let compressed = u64::from(fields.u32()?);
        let uncompressed = u64::from(fields.u32()?);
        let name_len = usize::from(fields.u16()?);
        let extra_len = usize::from(fields.u16()?);
        let name = fields.take(name_len)?;
        let extra = fields.take(extra_len)?;
        Some((flags, method, crc, compressed, uncompressed, name, extra))
    };
    let (flags, method, crc, compressed, uncompressed, name, extra) =
        header().ok_or(OUT_OF_BOUNDS)?;
    if method != entry.method {
        return Err("local header compression method does not match the central directory");
    }
    if (flags ^ entry.flags) & FLAGS_MUST_MATCH != 0 {
        return Err("local header flags do not match the central directory");
    }
    if name != entry.raw {
        return Err("local header name does not match the central directory");
    }
    let (compressed, uncompressed) = if compressed == SENTINEL32 || uncompressed == SENTINEL32 {
        // A local ZIP64 extra field holds both sizes.
        let mut zip64 = Fields {
            rest: extra_field(extra, ZIP64_EXTRA_ID).ok_or(OUT_OF_BOUNDS)?,
        };
        let uncompressed = zip64.u64().ok_or(OUT_OF_BOUNDS)?;
        let compressed = zip64.u64().ok_or(OUT_OF_BOUNDS)?;
        (compressed, uncompressed)
    } else {
        (compressed, uncompressed)
    };
    let agrees =
        |local: u64, central: u64| local == central || (flags & FLAG_DESCRIPTOR != 0 && local == 0);
    if !agrees(u64::from(crc), u64::from(entry.crc))
        || !agrees(compressed, entry.compressed)
        || !agrees(uncompressed, entry.uncompressed)
    {
        return Err("local header CRC-32 or sizes do not match the central directory");
    }
    let len = usize::try_from(entry.compressed).map_err(|_| OUT_OF_BOUNDS)?;
    fields
        .take(len)
        .ok_or("compressed data runs past the next entry or the central directory")
}

/// Decodes a DOS date and time into year, month, day, hour, minute, and
/// second. Returns `None` for a value that is not a valid calendar time.
fn dos_date_time(date: u16, time: u16) -> Option<[i64; 6]> {
    let year = (date >> 9) + 1980;
    let month = (date >> 5) & 0x0F;
    let day = date & 0x1F;
    let hour = time >> 11;
    let minute = (time >> 5) & 0x3F;
    let second = (time & 0x1F) * 2;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u16::from(leap),
        _ => return None,
    };
    let valid = (1..=max_day).contains(&day) && hour <= 23 && minute <= 59 && second <= 60;
    valid.then(|| [year, month, day, hour, minute, second.min(58)].map(i64::from))
}

/// Maximum initial pre-allocation and minimum geometric growth step when reading a ZIP entry.
const MAX_PREALLOC_BYTES: u64 = 4 * 1024 * 1024;

/// Computes the next geometric growth increment for a ZIP decompression buffer.
///
/// Grows by `buf.len().max(4 MiB)` (doubling once past 4 MiB) while never
/// exceeding `min(declared, read_cap)` so accurate declared sizes avoid
/// overshooting and huge bogus declared sizes stay within archive limits.
fn next_zip_buffer_extra(
    cur_len: usize,
    needed: usize,
    declared: u64,
    read_cap: u64,
) -> Option<usize> {
    let cur = cur_len as u64;
    let remaining = declared.min(read_cap).saturating_sub(cur);
    let step = cur.max(MAX_PREALLOC_BYTES).min(remaining);
    let extra = usize::try_from(step).ok()?;
    (extra >= needed).then_some(extra)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Stored,
    Deflated,
    /// `Deflated` when compression reduces the size, otherwise `Stored`.
    Smallest,
}

/// The header fields of one written entry.
struct Record {
    method: u16,
    flags: u16,
    time: u16,
    date: u16,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
    offset: u64,
    /// Both sizes go in a ZIP64 extra field.
    zip64_sizes: bool,
}

impl Record {
    fn zip64_offset(&self) -> bool {
        self.offset >= SENTINEL32
    }

    fn version_needed(&self) -> u16 {
        if self.zip64_sizes || self.zip64_offset() {
            45
        } else if self.method == DEFLATED {
            20
        } else {
            10
        }
    }

    fn size32(&self, size: u64) -> u32 {
        if self.zip64_sizes {
            u32::MAX
        } else {
            u32::try_from(size).unwrap_or(u32::MAX)
        }
    }

    /// Writes the fields that local and central headers share, from
    /// "version needed" to the uncompressed size.
    fn put_common(&self, out: &mut Vec<u8>) {
        put16(out, self.version_needed());
        put16(out, self.flags);
        put16(out, self.method);
        put16(out, self.time);
        put16(out, self.date);
        put32(out, self.crc);
        put32(out, self.size32(self.compressed));
        put32(out, self.size32(self.uncompressed));
    }

    fn local_header(&self, name: &[u8], name_len: u16, out: &mut Vec<u8>) {
        put32(out, LOCAL_SIG);
        self.put_common(out);
        put16(out, name_len);
        put16(out, if self.zip64_sizes { 20 } else { 0 });
        out.extend_from_slice(name);
        if self.zip64_sizes {
            put16(out, ZIP64_EXTRA_ID);
            put16(out, 16);
            put64(out, self.uncompressed);
            put64(out, self.compressed);
        }
    }

    fn central_header(&self, name: &[u8], name_len: u16, out: &mut Vec<u8>) {
        let zip64_len =
            if self.zip64_sizes { 16 } else { 0 } + if self.zip64_offset() { 8 } else { 0 };
        put32(out, CENTRAL_SIG);
        put16(out, HOST_UNIX | self.version_needed());
        self.put_common(out);
        put16(out, name_len);
        put16(out, if zip64_len == 0 { 0 } else { 4 + zip64_len });
        put16(out, 0); // comment length
        put16(out, 0); // disk number
        put16(out, 0); // internal attributes
        put32(out, UNIX_FILE_MODE << 16);
        put32(out, u32::try_from(self.offset).unwrap_or(u32::MAX));
        out.extend_from_slice(name);
        if zip64_len != 0 {
            put16(out, ZIP64_EXTRA_ID);
            put16(out, zip64_len);
            if self.zip64_sizes {
                put64(out, self.uncompressed);
                put64(out, self.compressed);
            }
            if self.zip64_offset() {
                put64(out, self.offset);
            }
        }
    }
}

/// The largest DEFLATE output for `len` input bytes (zlib `compressBound`).
fn deflate_bound(len: u64) -> u64 {
    len + (len >> 12) + (len >> 14) + (len >> 25) + 13
}

fn deflate_into(out: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    let mut encoder = DeflateEncoder::new(out, Compression::default());
    encoder.write_all(bytes)?;
    encoder.finish().map(drop)
}

/// Deterministic ZIP archive writer supporting uncompressed `Stored` first
/// entries (such as ODF/EPUB `mimetype`) and `Deflated` entries.
pub struct ArchiveWriter {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u64,
    names: HashSet<String>,
    remaining_input: u64,
}

impl Default for ArchiveWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ArchiveWriter {
    /// Creates an empty in-memory ZIP writer.
    pub fn new() -> Self {
        Self::with_input_limit(u64::MAX)
    }

    /// Creates a writer with a limit on the total uncompressed entry bytes.
    pub fn with_input_limit(max: u64) -> Self {
        Self {
            out: Vec::new(),
            central: Vec::new(),
            count: 0,
            names: HashSet::new(),
            remaining_input: max,
        }
    }

    /// Writes an uncompressed (`Stored`) entry with the deterministic default
    /// DOS timestamp (`1980-01-01 00:00:00`) and no extra fields.
    pub fn write_stored(&mut self, name: &str, bytes: &[u8]) -> Result<(), ArchiveError> {
        self.write_stored_with_time(name, bytes, None)
    }

    /// Writes an uncompressed (`Stored`) entry with an optional Unix timestamp.
    pub fn write_stored_with_time(
        &mut self,
        name: &str,
        bytes: &[u8],
        unix_seconds: Option<i64>,
    ) -> Result<(), ArchiveError> {
        self.write_entry(name, bytes, Method::Stored, unix_seconds)
    }

    /// Writes a `Deflated` entry with the deterministic default DOS timestamp.
    pub fn write_deflated(&mut self, name: &str, bytes: &[u8]) -> Result<(), ArchiveError> {
        self.write_deflated_with_time(name, bytes, None)
    }

    /// Writes a `Deflated` entry with an optional Unix timestamp.
    pub fn write_deflated_with_time(
        &mut self,
        name: &str,
        bytes: &[u8],
        unix_seconds: Option<i64>,
    ) -> Result<(), ArchiveError> {
        self.write_entry(name, bytes, Method::Deflated, unix_seconds)
    }

    /// Writes a deflated entry when compression reduces the size.
    /// Otherwise, writes a stored entry.
    pub fn write_smallest_with_time(
        &mut self,
        name: &str,
        bytes: &[u8],
        unix_seconds: Option<i64>,
    ) -> Result<(), ArchiveError> {
        self.write_entry(name, bytes, Method::Smallest, unix_seconds)
    }

    fn write_entry(
        &mut self,
        name: &str,
        bytes: &[u8],
        method: Method,
        unix_seconds: Option<i64>,
    ) -> Result<(), ArchiveError> {
        let remaining = self
            .remaining_input
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| write_error("ZIP input exceeds the uncompressed byte limit"))?;
        if self.names.contains(name) {
            return Err(write_error(format!("duplicate ZIP entry name '{name}'")));
        }
        let name_len = u16::try_from(name.len())
            .map_err(|_| write_error("ZIP entry name is longer than 65535 bytes"))?;
        let (time, date) = unix_seconds.map_or(DOS_EPOCH, unix_seconds_to_dos_datetime);
        let uncompressed = bytes.len() as u64;
        let start = self.out.len();
        let mut record = Record {
            method: STORED,
            flags: if name.is_ascii() { 0 } else { FLAG_UTF8 },
            time,
            date,
            crc: crc32_bytes(bytes),
            compressed: uncompressed,
            uncompressed,
            offset: start as u64,
            zip64_sizes: uncompressed >= SENTINEL32,
        };

        if method != Method::Stored {
            // The header goes first with a placeholder size, so the encoder
            // writes straight into the archive buffer.
            record.method = DEFLATED;
            record.zip64_sizes = deflate_bound(uncompressed) >= SENTINEL32;
            record.local_header(name.as_bytes(), name_len, &mut self.out);
            let data_start = self.out.len();
            if let Err(error) = deflate_into(&mut self.out, bytes) {
                self.out.truncate(start);
                return Err(write_error(error.to_string()));
            }
            record.compressed = (self.out.len() - data_start) as u64;
            if method == Method::Smallest && record.compressed >= uncompressed {
                self.out.truncate(start);
                record.method = STORED;
                record.compressed = uncompressed;
                record.zip64_sizes = uncompressed >= SENTINEL32;
            } else {
                let mut header = Vec::with_capacity(data_start - start);
                record.local_header(name.as_bytes(), name_len, &mut header);
                if let Some(slot) = self.out.get_mut(start..data_start) {
                    slot.copy_from_slice(&header);
                }
            }
        }
        if record.method == STORED {
            record.local_header(name.as_bytes(), name_len, &mut self.out);
            self.out.extend_from_slice(bytes);
        }

        record.central_header(name.as_bytes(), name_len, &mut self.central);
        self.count += 1;
        self.names.insert(name.to_owned());
        self.remaining_input = remaining;
        Ok(())
    }

    /// Finishes the ZIP archive and returns the complete byte buffer.
    pub fn finish(mut self) -> Result<Vec<u8>, ArchiveError> {
        let offset = self.out.len() as u64;
        let size = self.central.len() as u64;
        self.out.append(&mut self.central);
        let count16 = u16::try_from(self.count)
            .ok()
            .filter(|&count| count != SENTINEL16);
        let size32 = u32::try_from(size).ok().filter(|&size| size != u32::MAX);
        let offset32 = u32::try_from(offset)
            .ok()
            .filter(|&offset| offset != u32::MAX);
        let out = &mut self.out;
        if count16.is_none() || size32.is_none() || offset32.is_none() {
            let record = out.len() as u64;
            put32(out, ZIP64_EOCD_SIG);
            put64(out, (ZIP64_EOCD_LEN - 12) as u64);
            put16(out, HOST_UNIX | 45);
            put16(out, 45);
            put32(out, 0); // this disk
            put32(out, 0); // disk with the central directory
            put64(out, self.count);
            put64(out, self.count);
            put64(out, size);
            put64(out, offset);
            put32(out, ZIP64_LOCATOR_SIG);
            put32(out, 0); // disk with the ZIP64 record
            put64(out, record);
            put32(out, 1); // total disks
        }
        put32(out, EOCD_SIG);
        put16(out, 0); // this disk
        put16(out, 0); // disk with the central directory
        put16(out, count16.unwrap_or(SENTINEL16));
        put16(out, count16.unwrap_or(SENTINEL16));
        put32(out, size32.unwrap_or(u32::MAX));
        put32(out, offset32.unwrap_or(u32::MAX));
        put16(out, 0); // comment length
        Ok(self.out)
    }
}

/// Converts a UTC Unix timestamp to a DOS `(time, date)` pair, clamping years
/// to the valid DOS range `1980..=2107`. DOS times have 2-second resolution.
fn unix_seconds_to_dos_datetime(unix_seconds: i64) -> (u16, u16) {
    // 1980-01-01 00:00:00 UTC is 315532800.
    const MIN_DOS_UNIX: i64 = 315_532_800;
    // 2107-12-31 23:59:58 UTC.
    const MAX_DOS_UNIX: i64 = 4_354_819_198;
    let secs = unix_seconds.clamp(MIN_DOS_UNIX, MAX_DOS_UNIX);
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let hour = (secs_of_day / 3600) as u16;
    let minute = ((secs_of_day % 3600) / 60) as u16;
    let second = (secs_of_day % 60) as u16;
    let (year, month, day) = civil_date(days);
    let time = (hour << 11) | (minute << 5) | (second / 2);
    let date = (((year - 1980) as u16) << 9) | (u16::from(month) << 5) | u16::from(day);
    (time, date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut w = ArchiveWriter::new();
        for &(name, data, stored) in entries {
            if stored {
                w.write_stored(name, data).unwrap_or(());
            } else {
                w.write_deflated(name, data).unwrap_or(());
            }
        }
        w.finish().unwrap_or_default()
    }

    /// Returns the central directory offset from an archive without a comment.
    fn central_start(bytes: &[u8]) -> usize {
        let eocd = bytes.len() - EOCD_LEN;
        le_u32(bytes, eocd + 16).unwrap() as usize
    }

    /// A hand-built entry for archives that the writer cannot produce.
    /// The offset of the name in a local header at the archive start.
    const LOCAL_HEADER_NAME: usize = 30;

    struct Raw<'a> {
        name: &'a [u8],
        flags: u16,
        method: u16,
        payload: &'a [u8],
        extra: &'a [u8],
    }

    impl<'a> Raw<'a> {
        fn new(name: &'a [u8], payload: &'a [u8]) -> Self {
            Self {
                name,
                flags: 0,
                method: STORED,
                payload,
                extra: &[],
            }
        }
    }

    /// Builds an archive. Entries with flag bit 3 get zero local CRC and sizes
    /// and a signed data descriptor after the data.
    fn build_raw(entries: &[Raw<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for entry in entries {
            let data = if entry.method == DEFLATED {
                let mut data = Vec::new();
                deflate_into(&mut data, entry.payload).unwrap();
                data
            } else {
                entry.payload.to_vec()
            };
            let crc = crc32_bytes(entry.payload);
            let descriptor = entry.flags & (1 << 3) != 0;
            let offset = out.len() as u32;
            let mut common = Vec::new();
            put16(&mut common, 20);
            put16(&mut common, entry.flags);
            put16(&mut common, entry.method);
            put16(&mut common, DOS_EPOCH.0);
            put16(&mut common, DOS_EPOCH.1);
            let sizes = [crc, data.len() as u32, entry.payload.len() as u32];
            put32(&mut out, LOCAL_SIG);
            out.extend_from_slice(&common);
            for value in sizes {
                put32(&mut out, if descriptor { 0 } else { value });
            }
            put16(&mut out, entry.name.len() as u16);
            put16(&mut out, entry.extra.len() as u16);
            out.extend_from_slice(entry.name);
            out.extend_from_slice(entry.extra);
            out.extend_from_slice(&data);
            if descriptor {
                put32(&mut out, 0x0807_4b50);
                sizes.iter().for_each(|&value| put32(&mut out, value));
            }
            put32(&mut central, CENTRAL_SIG);
            put16(&mut central, HOST_UNIX | 20);
            central.extend_from_slice(&common);
            sizes.iter().for_each(|&value| put32(&mut central, value));
            put16(&mut central, entry.name.len() as u16);
            put16(&mut central, entry.extra.len() as u16);
            central.extend_from_slice(&[0; 10]);
            put32(&mut central, offset);
            central.extend_from_slice(entry.name);
            central.extend_from_slice(entry.extra);
        }
        let offset = out.len() as u32;
        out.extend_from_slice(&central);
        put32(&mut out, EOCD_SIG);
        put32(&mut out, 0);
        put16(&mut out, entries.len() as u16);
        put16(&mut out, entries.len() as u16);
        put32(&mut out, central.len() as u32);
        put32(&mut out, offset);
        put16(&mut out, 0);
        out
    }

    #[test]
    fn writes_the_smaller_zip_method_and_rounds_dos_times() {
        let large = [b'a'; 1024];
        let mut writer = ArchiveWriter::with_input_limit(1028);
        writer
            .write_smallest_with_time("tiny", b"x", Some(0))
            .expect("stored");
        writer
            .write_smallest_with_time("big", &large, Some(1_700_000_001))
            .expect("deflated");
        writer
            .write_smallest_with_time("max", b"max", Some(i64::MAX))
            .expect("stored");
        assert!(
            writer
                .write_smallest_with_time("excess", b"x", None)
                .is_err()
        );
        let bytes = writer.finish().expect("ZIP bytes");
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).expect("archive");
        for (idx, method, time, contents) in [
            (0, STORED, 315_532_800, &b"x"[..]),
            (1, DEFLATED, 1_700_000_000, &large[..]),
            (2, STORED, 4_354_819_198, &b"max"[..]),
        ] {
            assert_eq!(archive.entries[idx].method, method);
            assert_eq!(archive.entry_modified(idx), Some(time));
            assert_eq!(archive.read_index(idx).expect("content"), contents);
        }
        assert_eq!(archive.entry_modified(3), None);
    }

    #[test]
    fn writer_checks_the_total_input_limit_before_adding_an_entry() {
        let mut writer = ArchiveWriter::with_input_limit(5);
        writer.write_stored("mimetype", b"abc").expect("stored");
        assert!(matches!(
            writer.write_deflated("rejected", b"def"),
            Err(ArchiveError::Write { .. })
        ));
        writer
            .write_deflated("content", b"de")
            .expect("remaining bytes");
        writer.write_stored("empty", b"").expect("empty entry");
        assert!(matches!(
            writer.write_stored("too-much", b"f"),
            Err(ArchiveError::Write { .. })
        ));
        let bytes = writer.finish().expect("archive bytes");
        let archive = Archive::open(&bytes, ArchiveLimits::default()).expect("open archive");
        assert_eq!(archive.len(), 3);
        assert!(!archive.contains("rejected"));
        assert!(!archive.contains("too-much"));
    }

    #[test]
    fn writer_roundtrips_stored_mimetype_and_deflated_entries() {
        let bytes = make_zip(&[
            ("mimetype", b"application/epub+zip", true),
            ("content.xml", b"<root>hello</root>", false),
        ]);
        // Stored mimetype at offset 30 ("PK\x03\x04" + 26 byte header + 8 byte name "mimetype")
        assert_eq!(&bytes[30..38], b"mimetype");
        assert_eq!(&bytes[38..58], b"application/epub+zip");

        let mut arc = Archive::open(&bytes, ArchiveLimits::default()).expect("open");
        assert_eq!(arc.len(), 2);
        assert!(arc.contains("mimetype"));
        assert_eq!(
            arc.read("mimetype").expect("read").as_deref(),
            Some(&b"application/epub+zip"[..])
        );
        assert_eq!(
            arc.read("content.xml").expect("read").as_deref(),
            Some(&b"<root>hello</root>"[..])
        );
        assert_eq!(arc.read("missing.xml").expect("read"), None);
    }

    #[test]
    fn rejects_tiny_and_non_zip_inputs() {
        for len in 0..4 {
            let input = vec![b'x'; len];
            assert_eq!(
                Archive::open(&input, ArchiveLimits::default()).err(),
                Some(ArchiveError::NotEnoughBytes)
            );
        }
        for len in [4, 5, 22] {
            let input = vec![b'x'; len];
            assert_eq!(
                Archive::open(&input, ArchiveLimits::default()).err(),
                Some(ArchiveError::NoCentralDirectory)
            );
        }
    }

    #[test]
    fn enforces_input_entry_total_and_ratio_limits() {
        // 4 MiB of zeros compresses to ~4 KiB (~1000x ratio)
        let zeros = vec![0u8; 4 * 1024 * 1024];
        let bomb = make_zip(&[("bomb.bin", &zeros, false)]);

        // 1. max_input checked before opening
        let limits = ArchiveLimits {
            max_input: (bomb.len() - 1) as u64,
            ..ArchiveLimits::default()
        };
        assert!(matches!(
            Archive::open(&bomb, limits),
            Err(ArchiveError::InputTooLarge { .. })
        ));

        // 2. max_entry catches bomb
        let limits = ArchiveLimits {
            max_entry: 1024 * 1024,
            max_ratio: None,
            ..ArchiveLimits::default()
        };
        let mut arc = Archive::open(&bomb, limits).expect("open");
        assert!(matches!(
            arc.read("bomb.bin"),
            Err(ArchiveError::EntryTooLarge { .. })
        ));

        // 3. max_total catches cumulative reads
        let data = vec![b'a'; 100_000];
        let multi = make_zip(&[("a.txt", &data, false), ("b.txt", &data, false)]);
        let limits = ArchiveLimits {
            max_total: 150_000,
            max_entry: 150_000,
            ..ArchiveLimits::default()
        };
        let mut arc = Archive::open(&multi, limits).expect("open");
        assert!(arc.read("a.txt").is_ok());
        assert!(matches!(
            arc.read("b.txt"),
            Err(ArchiveError::TotalTooLarge { .. })
        ));

        // 4. max_ratio catches high-ratio bomb
        let limits = ArchiveLimits {
            max_entry: 10 * 1024 * 1024,
            max_total: 10 * 1024 * 1024,
            max_ratio: Some(100),
            ..ArchiveLimits::default()
        };
        let mut arc = Archive::open(&bomb, limits).expect("open");
        assert!(matches!(
            arc.read("bomb.bin"),
            Err(ArchiveError::CompressionRatioExceeded { .. })
        ));
    }

    #[test]
    fn enforces_max_entries_and_duplicate_names() {
        let mut w = ArchiveWriter::new();
        for i in 0..10 {
            w.write_stored(&format!("f{i}.txt"), b"x").expect("write");
        }
        let bytes = w.finish().expect("finish");

        let limits = ArchiveLimits {
            max_entries: 9,
            ..ArchiveLimits::default()
        };
        assert!(matches!(
            Archive::open(&bytes, limits),
            Err(ArchiveError::TooManyEntries {
                count: 10,
                limit: 9
            })
        ));
        let limits = ArchiveLimits {
            max_entries: 10,
            ..ArchiveLimits::default()
        };
        assert!(Archive::open(&bytes, limits).is_ok());

        // Duplicate entry names rejected: create two entries "a.txt" and "b.txt"
        // then patch "b.txt" -> "a.txt" in both local header and central directory.
        let mut w = ArchiveWriter::new();
        w.write_stored("a.txt", b"1").expect("w1");
        w.write_stored("b.txt", b"2").expect("w2");
        let mut dup_bytes = w.finish().expect("finish");
        for i in 0..dup_bytes.len().saturating_sub(5) {
            if &dup_bytes[i..i + 5] == b"b.txt" {
                dup_bytes[i..i + 5].copy_from_slice(b"a.txt");
            }
        }
        assert_eq!(
            Archive::open(&dup_bytes, ArchiveLimits::default()).err(),
            Some(ArchiveError::DuplicateNames)
        );
    }

    #[test]
    fn compat_mode_keeps_each_limit() {
        let compat = |bytes, limits| Archive::open_in_mode(bytes, limits, CompatMode::Pandoc3_14);
        let zeros = vec![0u8; 4 * 1024 * 1024];
        let bomb = make_zip(&[("bomb.bin", &zeros, false)]);
        let small_entry = ArchiveLimits {
            max_entry: 1024 * 1024,
            max_ratio: None,
            ..ArchiveLimits::default()
        };
        let mut arc = compat(&bomb, small_entry).unwrap();
        assert!(matches!(
            arc.read("bomb.bin"),
            Err(ArchiveError::EntryTooLarge { .. })
        ));
        let low_ratio = ArchiveLimits {
            max_entry: 10 * 1024 * 1024,
            max_total: 10 * 1024 * 1024,
            max_ratio: Some(100),
            ..ArchiveLimits::default()
        };
        let mut arc = compat(&bomb, low_ratio).unwrap();
        assert!(matches!(
            arc.read("bomb.bin"),
            Err(ArchiveError::CompressionRatioExceeded { .. })
        ));
        let small_input = ArchiveLimits {
            max_input: bomb.len() as u64 - 1,
            ..ArchiveLimits::default()
        };
        assert!(matches!(
            compat(&bomb, small_input),
            Err(ArchiveError::InputTooLarge { .. })
        ));

        // The open finds the end of a deflate stream before its data
        // descriptor, so the entry limit applies at open.
        let descriptor = build_raw(&[Raw {
            flags: FLAG_DESCRIPTOR,
            method: DEFLATED,
            ..Raw::new(b"bomb.bin", &zeros)
        }]);
        assert!(matches!(
            compat(&descriptor, small_entry),
            Err(ArchiveError::EntryTooLarge { .. })
        ));
        let text = build_raw(&[Raw {
            flags: FLAG_DESCRIPTOR,
            method: DEFLATED,
            ..Raw::new(b"a.txt", b"hello hello hello")
        }]);
        assert_eq!(
            compat(&text, ArchiveLimits::default())
                .unwrap()
                .read("a.txt")
                .unwrap()
                .as_deref(),
            Some(&b"hello hello hello"[..])
        );

        let mut w = ArchiveWriter::new();
        for i in 0..10 {
            w.write_stored(&format!("f{i}.txt"), b"x").unwrap();
        }
        let ten = w.finish().unwrap();
        let nine = ArchiveLimits {
            max_entries: 9,
            ..ArchiveLimits::default()
        };
        assert!(matches!(
            compat(&ten, nine),
            Err(ArchiveError::TooManyEntries { limit: 9, .. })
        ));
        let small_total = ArchiveLimits {
            max_total: 9,
            ..ArchiveLimits::default()
        };
        let mut arc = compat(&ten, small_total).unwrap();
        for i in 0..9 {
            arc.read(&format!("f{i}.txt")).unwrap();
        }
        assert!(matches!(
            arc.read("f9.txt"),
            Err(ArchiveError::TotalTooLarge { .. })
        ));
    }

    #[test]
    fn compat_mode_reads_the_first_of_two_entries_with_one_name() {
        let twice = build_raw(&[Raw::new(b"a.txt", b"first"), Raw::new(b"a.txt", b"second")]);
        assert_eq!(
            Archive::open(&twice, ArchiveLimits::default()).err(),
            Some(ArchiveError::DuplicateNames)
        );
        let mut arc =
            Archive::open_in_mode(&twice, ArchiveLimits::default(), CompatMode::Pandoc3_14)
                .unwrap();
        assert_eq!(arc.read("a.txt").unwrap().as_deref(), Some(&b"first"[..]));
    }

    #[test]
    fn deterministic_timestamps() {
        let mut w1 = ArchiveWriter::new();
        w1.write_deflated_with_time("a.txt", b"hi", Some(1_700_000_000))
            .expect("w1");
        let mut w2 = ArchiveWriter::new();
        w2.write_deflated_with_time("a.txt", b"hi", Some(1_700_000_000))
            .expect("w2");
        assert_eq!(w1.finish().expect("f1"), w2.finish().expect("f2"));
    }

    #[test]
    fn prechecks_raw_eocd_and_zip64_entry_counts_before_allocating() {
        // Synthetic 22-byte EOCD claiming 60,000 entries with zero central directory bytes.
        let mut eocd = [0u8; 22];
        eocd[0..4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        eocd[8..10].copy_from_slice(&60_000u16.to_le_bytes());
        eocd[10..12].copy_from_slice(&60_000u16.to_le_bytes());
        let limits = ArchiveLimits {
            max_entries: 100,
            ..ArchiveLimits::default()
        };
        assert_eq!(
            Archive::open(&eocd, limits).err(),
            Some(ArchiveError::TooManyEntries {
                count: 60_000,
                limit: 100,
            })
        );

        let mut trailing = eocd.to_vec();
        trailing.extend_from_slice(b"trailing bytes");
        assert_eq!(
            Archive::open(&trailing, limits).err(),
            Some(ArchiveError::TooManyEntries {
                count: 60_000,
                limit: 100
            })
        );

        // Synthetic ZIP64 EOCD + Locator + EOCD claiming 5,000,000 entries.
        let mut buf = Vec::new();
        let mut z64 = [0u8; 56];
        z64[0..4].copy_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
        z64[4..12].copy_from_slice(&44u64.to_le_bytes());
        z64[24..32].copy_from_slice(&5_000_000u64.to_le_bytes());
        z64[32..40].copy_from_slice(&5_000_000u64.to_le_bytes());
        buf.extend_from_slice(&z64);
        let mut loc = [0u8; 20];
        loc[0..4].copy_from_slice(&[0x50, 0x4b, 0x06, 0x07]);
        loc[8..16].copy_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&loc);
        let mut eocd64 = [0u8; 22];
        eocd64[0..4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        eocd64[8..10].copy_from_slice(&0xFFFFu16.to_le_bytes());
        eocd64[10..12].copy_from_slice(&0xFFFFu16.to_le_bytes());
        buf.extend_from_slice(&eocd64);
        assert_eq!(
            Archive::open(&buf, limits).err(),
            Some(ArchiveError::TooManyEntries {
                count: 5_000_000,
                limit: 100,
            })
        );
        buf[64..72].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(
            precheck_eocd_entry_count(&buf, 100),
            Err(ArchiveError::TooManyEntries {
                count: 65_535,
                limit: 100
            })
        );
    }

    #[test]
    fn ratio_uses_entry_bounds_and_rejects_fractional_excess() {
        let payload = vec![0; 2 * 1024 * 1024 + 1];
        let other = vec![0; 64 * 1024];
        let mut bytes = make_zip(&[("first.bin", &payload, false), ("second.bin", &other, true)]);
        let central = central_start(&bytes);
        let compressed = u64::from(le_u32(&bytes, central + 20).unwrap());
        let ratio = payload.len() as u64 / compressed;
        assert_ne!(payload.len() as u64 % compressed, 0);
        let limits = ArchiveLimits {
            max_ratio: Some(ratio),
            ..ArchiveLimits::default()
        };
        assert!(matches!(
            Archive::open(&bytes, limits).unwrap().read_index(0),
            Err(ArchiveError::CompressionRatioExceeded { .. })
        ));

        // A compressed size that runs into the next entry is corrupt; the
        // reader does not shorten it to fit.
        let overstated = 32_768u32.to_le_bytes();
        bytes[18..22].copy_from_slice(&overstated);
        bytes[central + 20..central + 24].copy_from_slice(&overstated);
        let Err(ArchiveError::Corrupt { detail, .. }) =
            Archive::open(&bytes, limits).unwrap().read_index(0)
        else {
            panic!("an overstated compressed size must be corrupt");
        };
        assert!(detail.contains("past the next entry"), "{detail}");
    }

    #[test]
    fn declared_sizes_over_a_limit_fail_before_inflating() {
        let payload = vec![b'x'; 4096];
        let mut bytes = make_zip(&[("big.bin", &payload, false)]);
        let central = central_start(&bytes);
        let claim = |bytes: &mut Vec<u8>, size: u32| {
            bytes[22..26].copy_from_slice(&size.to_le_bytes());
            bytes[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
        };
        // A 4 GiB claim under a 1 MiB entry limit.
        claim(&mut bytes, u32::MAX - 1);
        let limits = ArchiveLimits {
            max_entry: 1 << 20,
            max_ratio: None,
            ..ArchiveLimits::default()
        };
        let mut archive = Archive::open(&bytes, limits).unwrap();
        assert!(matches!(
            archive.read_index(0),
            Err(ArchiveError::EntryTooLarge { .. })
        ));
        assert_eq!(archive.used_bytes(), 0, "no byte inflated");

        // A claim over the remaining total.
        claim(&mut bytes, 8192);
        let limits = ArchiveLimits {
            max_entry: 1 << 20,
            max_total: 6000,
            max_ratio: None,
            ..ArchiveLimits::default()
        };
        let mut archive = Archive::open(&bytes, limits).unwrap();
        assert!(matches!(
            archive.read_index(0),
            Err(ArchiveError::TotalTooLarge { .. })
        ));
        assert_eq!(archive.used_bytes(), 0, "no byte inflated");
    }

    #[test]
    fn the_local_header_must_match_the_central_directory() {
        let read_detail = |bytes: &[u8]| -> Text {
            let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
            match archive.read_index(0) {
                Err(ArchiveError::Corrupt { detail, .. }) => detail,
                other => panic!("must be corrupt: {other:?}"),
            }
        };
        let bytes = build_raw(&[Raw::new(b"a.txt", b"payload")]);
        assert!(
            Archive::open(&bytes, ArchiveLimits::default())
                .unwrap()
                .read_index(0)
                .is_ok()
        );

        let mut method = bytes.clone();
        method[8..10].copy_from_slice(&DEFLATED.to_le_bytes());
        assert!(read_detail(&method).contains("compression method"));

        let mut flags = bytes.clone();
        flags[6..8].copy_from_slice(&FLAG_UTF8.to_le_bytes());
        assert!(read_detail(&flags).contains("flags"));

        let mut name = bytes.clone();
        name[LOCAL_HEADER_NAME] = b'b';
        assert!(read_detail(&name).contains("name"));

        // Without flag bit 3, zero local sizes are an error.
        let mut sizes = bytes.clone();
        sizes[18..26].fill(0);
        assert!(read_detail(&sizes).contains("sizes"));

        // With flag bit 3 in both headers, zero local values are valid.
        let descriptor = build_raw(&[Raw {
            flags: FLAG_DESCRIPTOR,
            ..Raw::new(b"a.txt", b"payload")
        }]);
        assert_eq!(le_u32(&descriptor, 18), Some(0));
        let mut archive = Archive::open(&descriptor, ArchiveLimits::default()).unwrap();
        assert_eq!(archive.read_index(0).unwrap(), b"payload");

        // Flag bit 3 only in the local header is a mismatch.
        let mut local_only = bytes.clone();
        local_only[6..8].copy_from_slice(&FLAG_DESCRIPTOR.to_le_bytes());
        assert!(read_detail(&local_only).contains("flags"));
    }

    #[test]
    fn a_byte_hidden_by_a_size_error_counts_toward_the_total() {
        let mut bytes = make_zip(&[("short.bin", b"12345", false)]);
        let central = central_start(&bytes);
        bytes[22..26].copy_from_slice(&2u32.to_le_bytes());
        bytes[central + 24..central + 28].copy_from_slice(&2u32.to_le_bytes());
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        assert!(matches!(
            archive.read_index(0),
            Err(ArchiveError::Corrupt { .. })
        ));
        assert_eq!(archive.used_bytes(), 3);
    }

    #[test]
    fn repeated_entry_reads_use_the_archive_ratio_budget() {
        let payload = vec![b'x'; 8 << 10];
        let bytes = make_zip(&[("chapter.txt", &payload, true)]);
        let limits = ArchiveLimits {
            max_ratio: Some(1),
            ..ArchiveLimits::default()
        };
        let mut archive = Archive::open(&bytes, limits).expect("open");
        for _ in 0..RATIO_CHECK_MIN_BYTES / payload.len() as u64 {
            assert_eq!(
                archive.read("chapter.txt").expect("read"),
                Some(payload.clone())
            );
        }
        assert!(matches!(
            archive.read("chapter.txt"),
            Err(ArchiveError::TotalTooLarge {
                limit: RATIO_CHECK_MIN_BYTES
            })
        ));
    }

    #[test]
    fn failed_reads_still_charge_cumulative_budget() {
        // Create an archive with one 64 KiB entry, then corrupt its CRC32 in both
        // local header (offset 14..18) and central directory so decompression succeeds
        // and CRC verification fails at EOF.
        let payload = vec![b'z'; 64 * 1024];
        let mut bytes = make_zip(&[("bad.bin", &payload, false)]);
        bytes[14] ^= 0xFF;
        // Also corrupt CRC in central directory header (signature PK\x01\x02, CRC at +16).
        for i in 0..bytes.len().saturating_sub(20) {
            if &bytes[i..i + 4] == b"PK\x01\x02" {
                bytes[i + 16] ^= 0xFF;
            }
        }
        let limits = ArchiveLimits {
            max_entry: 128 * 1024,
            max_total: 100 * 1024,
            ..ArchiveLimits::default()
        };
        let mut arc = Archive::open(&bytes, limits).expect("open");
        assert!(matches!(
            arc.read("bad.bin"),
            Err(ArchiveError::Corrupt { .. })
        ));
        assert!(arc.used_bytes() >= 64 * 1024);
        // Second read must hit TotalTooLarge because the first failed read was charged.
        assert!(matches!(
            arc.read("bad.bin"),
            Err(ArchiveError::TotalTooLarge { .. })
        ));
    }

    #[test]
    fn buffer_growth_is_geometric_and_bounded_by_declared_and_cap() {
        let mib = 1024 * 1024usize;
        // 100 MiB entry under a 128 MiB cap doubles: 4 -> 8 -> 16 -> 32 -> 64 -> 100 MiB.
        let mut cap = 4 * mib;
        let mut steps = Vec::new();
        while cap < 100 * mib {
            let extra = next_zip_buffer_extra(cap, 32 * 1024, 100 * mib as u64, 128 * mib as u64)
                .expect("growth step");
            steps.push(extra / mib);
            cap += extra;
        }
        assert_eq!(steps, vec![4, 8, 16, 32, 36]);
        assert_eq!(cap, 100 * mib);

        // Huge bogus declared size stays strictly capped at read_cap (20 MiB).
        let mut cap = 4 * mib;
        let mut capped_steps = Vec::new();
        while cap < 20 * mib {
            let extra = next_zip_buffer_extra(cap, 32 * 1024, u64::MAX, 20 * mib as u64)
                .expect("capped growth step");
            capped_steps.push(extra / mib);
            cap += extra;
        }
        assert_eq!(capped_steps, vec![4, 8, 4]);
        assert_eq!(cap, 20 * mib);

        // End-to-end read of a 10 MiB stored entry hits exact capacity without overshoot.
        let payload = vec![b'a'; 10 * mib];
        let bytes = make_zip(&[("large.bin", &payload, true)]);
        let limits = ArchiveLimits {
            max_entry: 16 * mib as u64,
            max_total: 16 * mib as u64,
            max_ratio: None,
            ..ArchiveLimits::default()
        };
        let mut arc = Archive::open(&bytes, limits).expect("open");
        let read = arc.read("large.bin").expect("read").expect("present");
        assert_eq!(read.len(), payload.len());
        assert_eq!(read.capacity(), payload.len());
    }

    #[test]
    fn crc32_matches_the_reference_check_value() {
        assert_eq!(crc32_bytes(b"123456789"), 0xCBF4_3926);
        let mut crc = flate2::Crc::new();
        crc.update(b"1234");
        crc.update(b"56789");
        assert_eq!(crc.sum(), 0xCBF4_3926);
        assert_eq!(crc32_bytes(b""), 0);
    }

    #[test]
    fn a_crc_mismatch_in_the_central_directory_is_corrupt() {
        let mut bytes = make_zip(&[("a.txt", b"payload", false)]);
        let central = central_start(&bytes);
        bytes[central + 16] ^= 0x01;
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        let Err(ArchiveError::Corrupt { name, detail }) = archive.read("a.txt") else {
            panic!("CRC mismatch must be corrupt");
        };
        assert_eq!(name.as_str(), "a.txt");
        assert!(detail.contains("CRC-32"));
    }

    #[test]
    fn truncated_or_corrupt_central_directories_have_no_central_directory() {
        let bytes = make_zip(&[("a.txt", b"one", true), ("b.txt", b"two", false)]);
        let central = central_start(&bytes);
        let eocd = bytes.len() - EOCD_LEN;
        let no_directory = |input: &[u8]| {
            assert_eq!(
                Archive::open(input, ArchiveLimits::default()).err(),
                Some(ArchiveError::NoCentralDirectory)
            );
        };

        let mut bad_signature = bytes.clone();
        bad_signature[central] ^= 0xFF;
        no_directory(&bad_signature);

        let mut truncated = bytes.clone();
        truncated.drain(central + 10..central + 20);
        no_directory(&truncated);

        let mut extra_entry = bytes.clone();
        extra_entry[eocd + 10..eocd + 12].copy_from_slice(&3u16.to_le_bytes());
        no_directory(&extra_entry);

        let mut past_end = bytes.clone();
        past_end[eocd + 16..eocd + 20].copy_from_slice(&u32::MAX.to_le_bytes());
        no_directory(&past_end);

        let mut long_name = bytes.clone();
        long_name[central + 28..central + 30].copy_from_slice(&u16::MAX.to_le_bytes());
        no_directory(&long_name);

        assert_eq!(
            Archive::open(&bytes[..eocd], ArchiveLimits::default()).err(),
            Some(ArchiveError::Truncated)
        );
    }

    #[test]
    fn a_cut_off_archive_and_a_compound_file_name_their_cause() {
        let bytes = make_zip(&[("a.txt", b"one", true), ("b.txt", b"two", false)]);
        for cut in [1, EOCD_LEN, 64, bytes.len() - 4] {
            let input = &bytes[..bytes.len() - cut];
            assert_eq!(
                Archive::open(input, ArchiveLimits::default()).err(),
                Some(ArchiveError::Truncated),
                "cut {cut}"
            );
        }
        let mut prefixed = b"stub".to_vec();
        prefixed.extend(&bytes[..bytes.len() - 1]);
        assert_eq!(
            Archive::open(&prefixed, ArchiveLimits::default()).err(),
            Some(ArchiveError::NoCentralDirectory)
        );
        let mut compound = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
        compound.resize(1024, 0);
        assert_eq!(
            Archive::open(&compound, ArchiveLimits::default()).err(),
            Some(ArchiveError::CompoundFile(CompoundFile::Binary))
        );
    }

    #[test]
    fn a_cut_off_archive_with_an_end_record_signature_in_its_data_is_cut_off() {
        let zero_fields = [b"PK\x05\x06".as_slice(), &[0; 18]].concat();
        let mut bogus_fields = b"PK\x05\x06".to_vec();
        bogus_fields.extend([1, 0, 1, 0, 9, 0, 9, 0, 0xff, 0, 0, 0, 7, 0, 0, 0, 0, 0]);
        for data in [zero_fields, bogus_fields] {
            let bytes = make_zip(&[("word/document.xml", &data, true)]);
            assert_eq!(
                Archive::open(&bytes[..bytes.len() - EOCD_LEN], ArchiveLimits::default()).err(),
                Some(ArchiveError::Truncated),
                "{data:?}"
            );
        }
    }

    #[test]
    fn a_native_refusal_exists_only_in_native_mode_and_for_a_named_cause() {
        let encrypted = ArchiveError::CompoundFile(CompoundFile::Encrypted);
        assert_eq!(
            encrypted.native_refusal("DOCX", CompatMode::Pandoc3_14),
            None
        );
        let Some(Error::Parse(message)) = encrypted.native_refusal("DOCX", CompatMode::Native)
        else {
            panic!("an encrypted file has a native refusal");
        };
        assert!(message.contains("encrypted with a password"), "{message}");
        assert!(message.contains("Microsoft Word"), "{message}");
        assert_eq!(
            encrypted.to_string(),
            "Did not find end of central directory signature"
        );
        assert_eq!(ArchiveError::Truncated.to_string(), "not enough bytes");
        assert_eq!(
            ArchiveError::NoCentralDirectory.native_refusal("DOCX", CompatMode::Native),
            None
        );
    }

    #[test]
    fn reads_entries_with_data_descriptors() {
        let text = b"data descriptor payload, repeated, repeated, repeated";
        let bytes = build_raw(&[
            Raw {
                flags: 1 << 3,
                method: DEFLATED,
                ..Raw::new(b"deflated.txt", text)
            },
            Raw {
                flags: 1 << 3,
                ..Raw::new(b"stored.txt", b"stored")
            },
        ]);
        assert_eq!(le_u32(&bytes, 14), Some(0));
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        assert_eq!(
            archive.read("deflated.txt").unwrap().as_deref(),
            Some(&text[..])
        );
        assert_eq!(
            archive.read("stored.txt").unwrap().as_deref(),
            Some(&b"stored"[..])
        );
    }

    #[test]
    fn rejects_encrypted_entries_and_unsupported_methods() {
        let bytes = build_raw(&[
            Raw {
                flags: FLAG_ENCRYPTED,
                ..Raw::new(b"secret.txt", b"ciphertext")
            },
            Raw {
                method: 12,
                ..Raw::new(b"bzip2.bin", b"BZh")
            },
        ]);
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        for (name, detail) in [
            ("secret.txt", "encrypted"),
            ("bzip2.bin", "compression method 12"),
        ] {
            let Err(ArchiveError::Corrupt { detail: got, .. }) = archive.read(name) else {
                panic!("{name} must be rejected");
            };
            assert!(got.contains(detail), "{got}");
        }
        assert_eq!(archive.used_bytes(), 0);
    }

    #[test]
    fn only_utf8_flagged_or_ascii_names_are_addressable() {
        let unicode_path = |target: &[u8], raw: &[u8]| {
            let mut extra = Vec::new();
            put16(&mut extra, UNICODE_PATH_EXTRA_ID);
            put16(&mut extra, 5 + target.len() as u16);
            extra.push(1);
            put32(&mut extra, crc32_bytes(raw));
            extra.extend_from_slice(target);
            extra
        };
        let current = unicode_path(b"renamed.txt", b"plain.txt");
        let stale = unicode_path(b"renamed.txt", b"other");
        let bytes = build_raw(&[
            Raw::new(b"caf\x82.txt", b"cp437"),
            Raw::new("café-unflagged.txt".as_bytes(), b"cp437 bytes"),
            Raw {
                flags: FLAG_UTF8,
                ..Raw::new("café.txt".as_bytes(), b"utf-8")
            },
            Raw::new(b"ascii.txt", b"ascii"),
            Raw {
                extra: &current,
                ..Raw::new(b"plain.txt", b"overridden")
            },
            Raw {
                extra: &stale,
                ..Raw::new(b"stale.txt", b"kept")
            },
        ]);
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        assert_eq!(archive.len(), 6);
        assert_eq!(
            archive.entry_names(),
            ["café.txt", "ascii.txt", "stale.txt"]
        );
        assert!(!archive.contains("café-unflagged.txt"));
        assert!(!archive.contains("plain.txt"));
        assert_eq!(archive.read("plain.txt").unwrap(), None);
        assert_eq!(
            archive.read("café.txt").unwrap().as_deref(),
            Some(&b"utf-8"[..])
        );
        assert_eq!(archive.read_index(0).unwrap(), b"cp437");
    }

    #[test]
    fn writer_flags_non_ascii_names_as_utf8() {
        let bytes = make_zip(&[("café.txt", b"x", true), ("plain.txt", b"y", true)]);
        assert_eq!(le_u16(&bytes, 6), Some(FLAG_UTF8));
        let central = central_start(&bytes);
        assert_eq!(le_u16(&bytes, central + 8), Some(FLAG_UTF8));
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        assert_eq!(archive.entries[1].flags, 0);
        assert_eq!(
            archive.read("café.txt").unwrap().as_deref(),
            Some(&b"x"[..])
        );
    }

    #[test]
    fn writer_rejects_duplicate_and_overlong_names() {
        let mut writer = ArchiveWriter::new();
        writer.write_stored("a.txt", b"1").unwrap();
        assert!(matches!(
            writer.write_deflated("a.txt", b"2"),
            Err(ArchiveError::Write { .. })
        ));
        let long = "n".repeat(70_000);
        assert!(matches!(
            writer.write_stored(&long, b""),
            Err(ArchiveError::Write { .. })
        ));
        let bytes = writer.finish().unwrap();
        assert_eq!(
            Archive::open(&bytes, ArchiveLimits::default())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn rejects_out_of_bounds_and_overlapping_local_headers() {
        let bytes = make_zip(&[("a.txt", b"one", true), ("b.txt", b"two", true)]);
        let central = central_start(&bytes);
        let second = central + CENTRAL_LEN + 5;
        let corrupt_read = |input: &[u8], idx: usize| {
            let mut archive = Archive::open(input, ArchiveLimits::default()).unwrap();
            assert!(matches!(
                archive.read_index(idx),
                Err(ArchiveError::Corrupt { .. })
            ));
        };

        let mut shared = bytes.clone();
        shared[second + 42..second + 46].copy_from_slice(&0u32.to_le_bytes());
        corrupt_read(&shared, 0);
        corrupt_read(&shared, 1);

        let mut inside_directory = bytes.clone();
        let offset = (central as u32 + 4).to_le_bytes();
        inside_directory[second + 42..second + 46].copy_from_slice(&offset);
        corrupt_read(&inside_directory, 1);

        let mut bad_local = bytes.clone();
        bad_local[0] ^= 0xFF;
        corrupt_read(&bad_local, 0);

        let mut long_local_name = bytes.clone();
        long_local_name[26..28].copy_from_slice(&u16::MAX.to_le_bytes());
        corrupt_read(&long_local_name, 0);

        let archive = Archive::open(&bytes, ArchiveLimits::default());
        assert!(archive.unwrap().read_index(2).is_err());
    }

    #[test]
    fn reads_archives_with_prepended_bytes() {
        let mut bytes = b"#!/bin/sh stub\n".to_vec();
        bytes.extend(make_zip(&[
            ("a.txt", b"one", false),
            ("b.txt", b"two", true),
        ]));
        let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        assert_eq!(archive.read("a.txt").unwrap().as_deref(), Some(&b"one"[..]));
        assert_eq!(archive.read("b.txt").unwrap().as_deref(), Some(&b"two"[..]));
    }

    #[test]
    fn invalid_dos_dates_have_no_modified_time() {
        let mut bytes = make_zip(&[("a.txt", b"x", true)]);
        let central = central_start(&bytes);
        for (date, time, expected) in [
            ((1 << 5) | 1, 0, Some(315_532_800)),
            ((13 << 5) | 1, 0, None),
            ((2 << 5) | 30, 0, None),
            ((2 << 5) | 29, 0, Some(320_630_400)),
            ((1 << 5) | 1, 24 << 11, None),
            ((1 << 5) | 1, 30, Some(315_532_858)),
            ((1 << 5) | 1, 31, None),
        ] {
            bytes[central + 12..central + 14].copy_from_slice(&u16::to_le_bytes(time));
            bytes[central + 14..central + 16].copy_from_slice(&u16::to_le_bytes(date));
            let archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
            assert_eq!(archive.entry_modified(0), expected, "{date:#x} {time:#x}");
        }
    }

    #[test]
    fn reads_zip64_sizes_offsets_and_end_records() {
        let data = b"hello";
        let crc = crc32_bytes(data);
        let mut out = Vec::new();
        put32(&mut out, LOCAL_SIG);
        for value in [45, 0, STORED, DOS_EPOCH.0, DOS_EPOCH.1] {
            put16(&mut out, value);
        }
        put32(&mut out, crc);
        put32(&mut out, u32::MAX);
        put32(&mut out, u32::MAX);
        put16(&mut out, 5);
        put16(&mut out, 20);
        out.extend_from_slice(b"a.txt");
        for value in [ZIP64_EXTRA_ID, 16] {
            put16(&mut out, value);
        }
        put64(&mut out, 5);
        put64(&mut out, 5);
        out.extend_from_slice(data);

        let central = out.len() as u64;
        put32(&mut out, CENTRAL_SIG);
        for value in [HOST_UNIX | 45, 45, 0, STORED, DOS_EPOCH.0, DOS_EPOCH.1] {
            put16(&mut out, value);
        }
        put32(&mut out, crc);
        put32(&mut out, u32::MAX);
        put32(&mut out, u32::MAX);
        for value in [5, 28, 0, 0, 0] {
            put16(&mut out, value);
        }
        put32(&mut out, 0);
        put32(&mut out, u32::MAX);
        out.extend_from_slice(b"a.txt");
        for value in [ZIP64_EXTRA_ID, 24] {
            put16(&mut out, value);
        }
        for value in [5, 5, 0] {
            put64(&mut out, value);
        }

        let record = out.len() as u64;
        put32(&mut out, ZIP64_EOCD_SIG);
        put64(&mut out, 44);
        put16(&mut out, 45);
        put16(&mut out, 45);
        put64(&mut out, 0);
        for value in [1, 1, record - central, central] {
            put64(&mut out, value);
        }
        put32(&mut out, ZIP64_LOCATOR_SIG);
        put32(&mut out, 0);
        put64(&mut out, record);
        put32(&mut out, 1);
        put32(&mut out, EOCD_SIG);
        for value in [0, 0, SENTINEL16, SENTINEL16] {
            put16(&mut out, value);
        }
        put32(&mut out, u32::MAX);
        put32(&mut out, u32::MAX);
        put16(&mut out, 0);

        let mut archive = Archive::open(&out, ArchiveLimits::default()).unwrap();
        assert_eq!(archive.len(), 1);
        assert_eq!(archive.read("a.txt").unwrap().as_deref(), Some(&data[..]));

        // A ZIP64 size without its extra field value is not a valid directory.
        let mut missing = out.clone();
        let extra_len = central as usize + 30;
        missing[extra_len..extra_len + 2].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(
            Archive::open(&missing, ArchiveLimits::default()).err(),
            Some(ArchiveError::NoCentralDirectory)
        );
    }

    #[test]
    fn writer_uses_zip64_end_records_for_more_than_65534_entries() {
        let mut writer = ArchiveWriter::new();
        let count = usize::from(SENTINEL16) + 1;
        for idx in 0..count {
            writer.write_stored(&idx.to_string(), b"").unwrap();
        }
        let bytes = writer.finish().unwrap();
        let eocd = bytes.len() - EOCD_LEN;
        assert_eq!(le_u16(&bytes, eocd + 10), Some(SENTINEL16));
        assert!(zip64_eocd(&bytes, eocd).is_some());
        let limits = ArchiveLimits {
            max_entries: count,
            ..ArchiveLimits::default()
        };
        let mut archive = Archive::open(&bytes, limits).unwrap();
        assert_eq!(archive.len(), count);
        assert_eq!(archive.read("65535").unwrap(), Some(Vec::new()));
    }

    #[test]
    fn writer_records_unix_mode_and_versions() {
        let bytes = make_zip(&[("s", b"x", true), ("d", b"y", false)]);
        let central = central_start(&bytes);
        let second = central + CENTRAL_LEN + 1;
        assert_eq!(le_u16(&bytes, central + 4), Some(HOST_UNIX | 10));
        assert_eq!(le_u16(&bytes, second + 4), Some(HOST_UNIX | 20));
        assert_eq!(le_u32(&bytes, central + 38), Some(UNIX_FILE_MODE << 16));
    }
}
