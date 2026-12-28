//! The input of a plugin as the [`ByteSource`] of a library.

use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use weavon_archive::cfb::{CfbArchive, CfbError, CfbLimits};
use weavon_core::byte_source::ByteSource;
use weavon_plugin_sdk::{Failure, Input, has_room};

use crate::work::check_fuel;

/// The bytes of an [`Input`]. A library reads each part of a file with one call, so the
/// source asks the host for fuel before each read.
#[derive(Debug)]
pub struct PluginSource<'a> {
    input: &'a Input,
    is_out_of_fuel: AtomicBool,
    /// While the library opens a compound file, the entries that it read of the directory.
    entries: AtomicU64,
    is_opening: AtomicBool,
}

impl<'a> PluginSource<'a> {
    /// The source of the bytes of `input`.
    pub fn new(input: &'a Input) -> Self {
        PluginSource {
            input,
            is_out_of_fuel: AtomicBool::new(false),
            entries: AtomicU64::new(0),
            is_opening: AtomicBool::new(false),
        }
    }

    /// The input of the source.
    pub fn input(&self) -> &'a Input {
        self.input
    }

    /// The failure of a plugin for an `error` of a read of this source. The end of the
    /// input inside a part of the file is [`Failure::Malformed`].
    pub fn read_failure(&self, error: &io::Error) -> Failure {
        match error.kind() {
            _ if self.is_out_of_fuel.load(Relaxed) => Failure::Limit,
            ErrorKind::UnexpectedEof => Failure::Malformed,
            _ => Failure::Input,
        }
    }

    /// The compound file in this source.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for a different file, [`Failure::Limit`] for a file above
    /// `limits`, without the fuel to open it also, and [`Failure::Malformed`] or
    /// [`Failure::Input`].
    pub fn open_cfb(&self, limits: CfbLimits) -> Result<CfbArchive<'_>, Failure> {
        const SECTOR_BYTES: u64 = 512;
        /// The library follows the sectors of the tables between two reads.
        const UNITS_PER_SECTOR: u64 = 130;
        check_fuel(self.input.len() / SECTOR_BYTES * UNITS_PER_SECTOR)?;
        self.is_opening.store(true, Relaxed);
        let archive = CfbArchive::open(self, limits);
        self.is_opening.store(false, Relaxed);
        archive.map_err(|error| self.cfb_failure(error))
    }

    /// The failure of a plugin for an `error` of a compound file in this source.
    fn cfb_failure(&self, error: CfbError) -> Failure {
        match error {
            CfbError::NotCompoundFile => Failure::UnknownFormat,
            CfbError::Io { .. } if self.is_out_of_fuel.load(Relaxed) => Failure::Limit,
            CfbError::Io { .. } => Failure::Input,
            CfbError::InputTooLarge { .. }
            | CfbError::TooManyEntries { .. }
            | CfbError::TooDeep { .. }
            | CfbError::TooManyFatSectors { .. }
            | CfbError::StreamTooLarge { .. }
            | CfbError::TotalTooLarge { .. } => Failure::Limit,
            _ => Failure::Malformed,
        }
    }

    /// Reads the stream `name` of `archive`, a compound file in this source.
    ///
    /// # Errors
    ///
    /// The errors of [`PluginSource::open_cfb`], and [`Failure::Limit`] when the host does
    /// not have the fuel or the memory for the stream.
    pub fn read_stream(&self, archive: &CfbArchive<'_>, name: &str) -> Result<Vec<u8>, Failure> {
        /// The streams that are shorter are in the mini stream.
        const MIN_STREAM_BYTES: u64 = 4_096;
        const UNITS_PER_BYTE: u64 = 3;
        const UNITS_PER_MINI_STREAM_BYTE: u64 = 14;
        let size = archive.entry(name).map_or(0, |entry| entry.size);
        let size = size.min(self.input.len());
        let units = if size < MIN_STREAM_BYTES {
            UNITS_PER_MINI_STREAM_BYTE
        } else {
            UNITS_PER_BYTE
        };
        check_fuel(size * units)?;
        let mut stream = Vec::new();
        let size = usize::try_from(size).map_err(|_| Failure::Limit)?;
        if !has_room(stream.try_reserve_exact(size)) {
            return Err(Failure::Limit);
        }
        let result = archive.read_stream_to_writer(name, &mut stream);
        result.map_err(|error| self.cfb_failure(error))?;
        Ok(stream)
    }
}

impl ByteSource for PluginSource<'_> {
    fn len(&self) -> u64 {
        self.input.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        /// The measured fuel of the steps of a library between two reads.
        const UNITS_PER_READ: u64 = 50_000;
        const ENTRY_BYTES: usize = 128;
        /// The library can read all entries of a directory before it makes their paths.
        const UNITS_PER_ENTRY: u64 = 10_000;
        let mut units = UNITS_PER_READ + buf.len() as u64;
        if buf.len() == ENTRY_BYTES && self.is_opening.load(Relaxed) {
            units += (self.entries.fetch_add(1, Relaxed) + 1) * UNITS_PER_ENTRY;
        }
        if check_fuel(units).is_err() {
            self.is_out_of_fuel.store(true, Relaxed);
            return Err(ErrorKind::QuotaExceeded.into());
        }
        Ok(self.input.read_at(offset, buf)?)
    }

    /// The errors of this function have no message, because the first message of a run
    /// needs much fuel. See [`UNITS_PER_MESSAGES`](crate::work::UNITS_PER_MESSAGES).
    fn read_exact_at(&self, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let count = match self.read_at(offset, buf) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let rest = std::mem::take(&mut buf).get_mut(count..);
            buf = rest.ok_or(ErrorKind::InvalidData)?;
            offset = offset.saturating_add(count as u64);
        }
        Ok(())
    }
}
