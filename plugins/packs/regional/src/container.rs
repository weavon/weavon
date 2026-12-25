use std::io;

use weavon_archive::cfb::{CfbArchive, CfbEntryKind, CfbError, CfbLimits};
use weavon_core::Limits;
use weavon_core::byte_source::ByteSource;
use weavon_plugin_kit::work::{Work, check_fuel};
use weavon_plugin_sdk::{Failure, Input};

use crate::{MAX_INPUT_BYTES, MAX_STREAM_BYTES, MAX_STREAMS, MAX_TOTAL_BYTES};

const MAX_STORAGE_DEPTH: usize = 32;
/// The measured fuel to open one storage or stream, and each character of its
/// name.
const UNITS_PER_STREAM: u64 = 4_500;
const UNITS_PER_NAME_CHAR: u64 = 760;
/// The streams that are shorter are in the mini stream.
const MIN_STREAM_BYTES: u64 = 4_096;
/// The measured fuel to read one byte of a stream.
const UNITS_PER_BYTE: u64 = 3;
const UNITS_PER_MINI_STREAM_BYTE: u64 = 14;

pub(crate) struct PluginSource<'a>(pub(crate) &'a Input);

impl ByteSource for PluginSource<'_> {
    fn len(&self) -> u64 {
        self.0.len()
    }

    /// Asks for fuel before each read, because the archive reads each of its sectors and
    /// each of its entries with one call.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        check_fuel(buf.len() as u64).map_err(|_| io::ErrorKind::QuotaExceeded)?;
        Ok(self.0.read_at(offset, buf)?)
    }
}

pub(crate) struct Container<'a> {
    archive: CfbArchive<'a>,
    file_len: u64,
    work: Work,
}

impl<'a> Container<'a> {
    pub(crate) fn open(source: &'a PluginSource<'a>) -> Result<Self, Failure> {
        let file_len = source.len();
        let limits = CfbLimits {
            max_entries: MAX_STREAMS,
            max_depth: MAX_STORAGE_DEPTH,
            max_stream_bytes: MAX_STREAM_BYTES,
            // Streams that are together longer than the file share sectors.
            max_total_bytes: MAX_TOTAL_BYTES.min(file_len),
            ..CfbLimits::from_limits(&Limits {
                max_input_size: MAX_INPUT_BYTES,
                ..Limits::default()
            })
        };
        let archive = CfbArchive::open(source, limits).map_err(failure)?;
        let work = Work::of(source.0);
        for entry in archive.entries() {
            work.spend(1, UNITS_PER_STREAM)?;
            work.spend(entry.name.chars().count(), UNITS_PER_NAME_CHAR)?;
        }
        Ok(Container {
            archive,
            file_len,
            work,
        })
    }

    pub(crate) fn work(&self) -> &Work {
        &self.work
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.archive
            .entry(name)
            .is_some_and(|entry| entry.kind == CfbEntryKind::Stream)
    }

    pub(crate) fn stream(&self, name: &str) -> Result<Vec<u8>, Failure> {
        let size = self.archive.entry(name).map_or(0, |entry| entry.size);
        let units = if size < MIN_STREAM_BYTES {
            UNITS_PER_MINI_STREAM_BYTE
        } else {
            UNITS_PER_BYTE
        };
        let size = size.min(self.file_len) as usize;
        self.work.spend(size, units)?;
        let mut stream = Vec::new();
        stream.try_reserve_exact(size).map_err(|_| Failure::Limit)?;
        self.archive
            .read_stream_to_writer(name, &mut stream)
            .map_err(failure)?;
        Ok(stream)
    }
}

fn failure(error: CfbError) -> Failure {
    match error {
        CfbError::NotCompoundFile => Failure::UnknownFormat,
        // The error does not tell if the host refused the read or had no fuel for it.
        CfbError::Io { .. } => check_fuel(0).err().unwrap_or(Failure::Input),
        CfbError::InputTooLarge { .. }
        | CfbError::TooManyEntries { .. }
        | CfbError::TooDeep { .. }
        | CfbError::TooManyFatSectors { .. }
        | CfbError::StreamTooLarge { .. }
        | CfbError::TotalTooLarge { .. } => Failure::Limit,
        _ => Failure::Malformed,
    }
}
