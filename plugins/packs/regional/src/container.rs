use std::io;

use weavon_archive::cfb::{CfbArchive, CfbEntryKind, CfbError, CfbLimits};
use weavon_core::Limits;
use weavon_core::byte_source::ByteSource;
use weavon_plugin_sdk::{Failure, Input};

use crate::{MAX_ENTRIES, MAX_INPUT_BYTES, MAX_STREAM_BYTES, MAX_TOTAL_BYTES};

const MAX_STORAGE_DEPTH: usize = 32;

pub(crate) struct PluginSource<'a>(pub(crate) &'a Input);

impl ByteSource for PluginSource<'_> {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        Ok(self.0.read_at(offset, buf)?)
    }
}

pub(crate) struct Container<'a> {
    archive: CfbArchive<'a>,
    file_len: u64,
}

impl<'a> Container<'a> {
    pub(crate) fn open(source: &'a PluginSource<'a>) -> Result<Self, Failure> {
        let file_len = source.len();
        let limits = CfbLimits {
            max_entries: MAX_ENTRIES,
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
        Ok(Container { archive, file_len })
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.archive
            .entry(name)
            .is_some_and(|entry| entry.kind == CfbEntryKind::Stream)
    }

    pub(crate) fn stream(&self, name: &str) -> Result<Vec<u8>, Failure> {
        let size = self.archive.entry(name).map_or(0, |entry| entry.size);
        let mut stream = Vec::new();
        stream
            .try_reserve_exact(size.min(self.file_len) as usize)
            .map_err(|_| Failure::Limit)?;
        self.archive
            .read_stream_to_writer(name, &mut stream)
            .map_err(failure)?;
        Ok(stream)
    }
}

fn failure(error: CfbError) -> Failure {
    match error {
        CfbError::NotCompoundFile => Failure::UnknownFormat,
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
