use std::fmt;

use weavon_core::{Diagnostic, DiagnosticEntry};

/// An error of [`CfbArchive`](super::CfbArchive).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CfbError {
    /// The input is larger than [`CfbLimits::max_input_bytes`](super::CfbLimits::max_input_bytes).
    InputTooLarge {
        /// The length of the input.
        size: u64,
        /// The limit.
        limit: u64,
    },
    /// The input does not start with the compound file signature.
    NotCompoundFile,
    /// The header names a major version and a sector shift that MS-CFB does
    /// not define together.
    UnsupportedVersion {
        /// The major version.
        major: u16,
        /// The sector shift.
        sector_shift: u16,
    },
    /// The structure of the file breaks a rule of MS-CFB.
    Malformed(CfbFault),
    /// The directory has more entries than [`CfbLimits::max_entries`](super::CfbLimits::max_entries).
    TooManyEntries {
        /// The limit.
        limit: usize,
    },
    /// The storages nest deeper than [`CfbLimits::max_depth`](super::CfbLimits::max_depth).
    TooDeep {
        /// The limit.
        limit: usize,
    },
    /// The FAT has more sectors than
    /// [`CfbLimits::max_fat_sectors`](super::CfbLimits::max_fat_sectors), or
    /// the mini FAT has more sectors than
    /// [`CfbLimits::max_mini_fat_sectors`](super::CfbLimits::max_mini_fat_sectors).
    TooManyFatSectors {
        /// The limit.
        limit: usize,
    },
    /// No entry has the path.
    NotFound {
        /// The path that the caller gave.
        path: String,
    },
    /// The entry is a storage, so it has no bytes to read.
    NotAStream {
        /// The path of the entry.
        path: String,
    },
    /// The stream is larger than [`CfbLimits::max_stream_bytes`](super::CfbLimits::max_stream_bytes).
    StreamTooLarge {
        /// The path of the stream.
        path: String,
        /// The size of the stream.
        size: u64,
        /// The limit.
        limit: u64,
    },
    /// The streams read from one archive are larger in total than
    /// [`CfbLimits::max_total_bytes`](super::CfbLimits::max_total_bytes).
    TotalTooLarge {
        /// The limit.
        limit: u64,
    },
    /// The byte source failed to read.
    Io {
        /// The error of the source.
        detail: String,
    },
    /// The writer of [`CfbArchive::read_stream_to_writer`](super::CfbArchive::read_stream_to_writer) failed.
    Write {
        /// The error of the writer.
        detail: String,
    },
}

/// A rule of MS-CFB that the file breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CfbFault {
    /// The file ends before the end of the header or of a sector that the
    /// file needs.
    Truncated,
    /// The byte order mark of the header is not `0xFFFE`.
    ByteOrder,
    /// The mini sector shift of the header is not 6.
    MiniSectorShift,
    /// The mini stream cutoff of the header is not 4096.
    MiniStreamCutoff,
    /// The header names more FAT sectors than the file or the DIFAT holds.
    FatCount,
    /// A sector chain names a sector that the file or the table does not
    /// hold, or a special value such as the free sector marker.
    SectorOutOfRange {
        /// The sector number.
        sector: u32,
    },
    /// A sector chain reaches a sector a second time.
    ChainLoop {
        /// The sector that the chain reaches again.
        sector: u32,
    },
    /// A sector chain ends before it holds the bytes of its stream.
    ChainTooShort,
    /// The first directory entry is not the root storage.
    RootEntry,
    /// The name of a directory entry has a length that is odd, zero, or
    /// larger than the field, has no terminating null character, or holds a
    /// null character or a slash.
    EntryName {
        /// The directory entry number.
        id: u32,
    },
    /// The tree names a directory entry whose object type is not a storage
    /// or a stream.
    EntryKind {
        /// The directory entry number.
        id: u32,
    },
    /// The tree names a directory entry after the end of the directory.
    EntryOutOfRange {
        /// The directory entry number.
        id: u32,
    },
    /// The tree reaches a directory entry a second time, through a cycle or
    /// through two parents.
    EntryRevisited {
        /// The directory entry number.
        id: u32,
    },
    /// A directory entry has the same name as another entry of its storage,
    /// when MS-CFB compares the names.
    DuplicateName {
        /// The directory entry number.
        id: u32,
    },
}

impl fmt::Display for CfbFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CfbFault::Truncated => {
                f.write_str(cold!("the file ends before a sector that it needs"))
            }
            CfbFault::ByteOrder => f.write_str(cold!("the byte order mark is not 0xFFFE")),
            CfbFault::MiniSectorShift => f.write_str(cold!("the mini sector shift is not 6")),
            CfbFault::MiniStreamCutoff => f.write_str(cold!("the mini stream cutoff is not 4096")),
            CfbFault::FatCount => f.write_str(cold!(
                "the header names more FAT sectors than the file holds"
            )),
            CfbFault::SectorOutOfRange { sector } => {
                f.write_str(cold!("a sector chain names sector "))?;
                fmt::Display::fmt(sector, f)?;
                f.write_str(cold!(", which is not in the file"))
            }
            CfbFault::ChainLoop { sector } => {
                f.write_str(cold!("a sector chain reaches sector "))?;
                fmt::Display::fmt(sector, f)?;
                f.write_str(cold!(" a second time"))
            }
            CfbFault::ChainTooShort => {
                f.write_str(cold!("a sector chain ends before the end of its stream"))
            }
            CfbFault::RootEntry => f.write_str(cold!("the first directory entry is not the root")),
            CfbFault::EntryName { id } => {
                f.write_str(cold!("directory entry "))?;
                fmt::Display::fmt(id, f)?;
                f.write_str(cold!(" has a name that is not valid"))
            }
            CfbFault::EntryKind { id } => {
                f.write_str(cold!("directory entry "))?;
                fmt::Display::fmt(id, f)?;
                f.write_str(cold!(" is not a storage or a stream"))
            }
            CfbFault::EntryOutOfRange { id } => {
                f.write_str(cold!("the directory has no entry "))?;
                fmt::Display::fmt(id, f)
            }
            CfbFault::EntryRevisited { id } => {
                f.write_str(cold!("the directory tree reaches entry "))?;
                fmt::Display::fmt(id, f)?;
                f.write_str(cold!(" a second time"))
            }
            CfbFault::DuplicateName { id } => {
                f.write_str(cold!("directory entry "))?;
                fmt::Display::fmt(id, f)?;
                f.write_str(cold!(" has the same name as another entry of its storage"))
            }
        }
    }
}

impl fmt::Display for CfbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CfbError::InputTooLarge { size, limit } => {
                f.write_str(cold!("the compound file has "))?;
                fmt::Display::fmt(size, f)?;
                f.write_str(cold!(" bytes, more than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            CfbError::NotCompoundFile => f.write_str(cold!(
                "the input does not start with the compound file signature"
            )),
            CfbError::UnsupportedVersion {
                major,
                sector_shift,
            } => {
                f.write_str(cold!("the compound file has major version "))?;
                fmt::Display::fmt(major, f)?;
                f.write_str(cold!(" and sector shift "))?;
                fmt::Display::fmt(sector_shift, f)?;
                f.write_str(cold!(", which MS-CFB does not define"))
            }
            CfbError::Malformed(fault) => {
                f.write_str(cold!("the compound file is malformed because "))?;
                fmt::Display::fmt(fault, f)
            }
            CfbError::TooManyEntries { limit } => {
                f.write_str(cold!(
                    "the compound file has more directory entries than the limit of "
                ))?;
                fmt::Display::fmt(limit, f)
            }
            CfbError::TooDeep { limit } => {
                f.write_str(cold!(
                    "the storages of the compound file nest deeper than the limit of "
                ))?;
                fmt::Display::fmt(limit, f)
            }
            CfbError::TooManyFatSectors { limit } => {
                f.write_str(
                    "a sector table of the compound file has more sectors than the limit of ",
                )?;
                fmt::Display::fmt(limit, f)
            }
            CfbError::NotFound { path } => {
                f.write_str(cold!("the compound file has no entry '"))?;
                f.write_str(path)?;
                f.write_str("'")
            }
            CfbError::NotAStream { path } => {
                f.write_str("the entry '")?;
                f.write_str(path)?;
                f.write_str(cold!("' of the compound file is not a stream"))
            }
            CfbError::StreamTooLarge { path, size, limit } => {
                f.write_str("the stream '")?;
                f.write_str(path)?;
                f.write_str("' has ")?;
                fmt::Display::fmt(size, f)?;
                f.write_str(cold!(" bytes, more than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            CfbError::TotalTooLarge { limit } => {
                f.write_str(cold!(
                    "the streams read from the compound file pass the limit of "
                ))?;
                fmt::Display::fmt(limit, f)?;
                f.write_str(cold!(" bytes in total"))
            }
            CfbError::Io { detail } => {
                f.write_str(cold!("the compound file cannot be read ("))?;
                f.write_str(detail)?;
                f.write_str(")")
            }
            CfbError::Write { detail } => {
                f.write_str(cold!("the stream cannot be written ("))?;
                f.write_str(detail)?;
                f.write_str(")")
            }
        }
    }
}

impl std::error::Error for CfbError {}

impl From<CfbFault> for CfbError {
    fn from(fault: CfbFault) -> Self {
        CfbError::Malformed(fault)
    }
}

impl CfbError {
    /// Returns the stable diagnostic code of the error.
    ///
    /// Each limit error has the code `E_CFB_LIMIT`, and a failed read or
    /// write has the code `E_IO`.
    pub fn code(&self) -> &'static str {
        match self {
            CfbError::InputTooLarge { .. }
            | CfbError::TooManyEntries { .. }
            | CfbError::TooDeep { .. }
            | CfbError::TooManyFatSectors { .. }
            | CfbError::StreamTooLarge { .. }
            | CfbError::TotalTooLarge { .. } => "E_CFB_LIMIT",
            CfbError::NotCompoundFile => "E_CFB_NOT_COMPOUND_FILE",
            CfbError::UnsupportedVersion { .. } => "E_CFB_UNSUPPORTED_VERSION",
            CfbError::Malformed(_) => "E_CFB_MALFORMED",
            CfbError::NotFound { .. } => "E_CFB_NOT_FOUND",
            CfbError::NotAStream { .. } => "E_CFB_NOT_A_STREAM",
            CfbError::Io { .. } | CfbError::Write { .. } => "E_IO",
        }
    }

    /// Returns the error diagnostic of `docs/adr/0011-errors.md`. It has no
    /// `loc`, because the reader does not know the path of the input.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        DiagnosticEntry::from(Diagnostic::error(self.code(), self.to_string()))
    }
}
