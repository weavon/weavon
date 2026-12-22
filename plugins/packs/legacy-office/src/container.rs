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

pub(crate) struct Container<'a>(CfbArchive<'a>);

impl<'a> Container<'a> {
    pub(crate) fn open(source: &'a PluginSource<'a>) -> Result<Self, Failure> {
        let limits = CfbLimits {
            max_entries: MAX_ENTRIES,
            max_depth: MAX_STORAGE_DEPTH,
            max_stream_bytes: MAX_STREAM_BYTES,
            max_total_bytes: MAX_TOTAL_BYTES,
            ..CfbLimits::from_limits(&Limits {
                max_input_size: MAX_INPUT_BYTES,
                ..Limits::default()
            })
        };
        CfbArchive::open(source, limits)
            .map(Container)
            .map_err(failure)
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.0
            .entry(name)
            .is_some_and(|entry| entry.kind == CfbEntryKind::Stream)
    }

    pub(crate) fn stream(&self, name: &str) -> Result<Vec<u8>, Failure> {
        self.0.read_stream(name).map_err(failure)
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
