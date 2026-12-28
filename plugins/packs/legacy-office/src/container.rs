use weavon_archive::cfb::{CfbArchive, CfbEntryKind, CfbLimits};
use weavon_core::Limits;
use weavon_plugin_kit::source::PluginSource;
use weavon_plugin_sdk::Failure;

use crate::{MAX_ENTRIES, MAX_INPUT_BYTES, MAX_STREAM_BYTES, MAX_TOTAL_BYTES};

const MAX_STORAGE_DEPTH: usize = 32;

pub(crate) struct Container<'a> {
    source: &'a PluginSource<'a>,
    archive: CfbArchive<'a>,
}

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
        let archive = source.open_cfb(limits)?;
        Ok(Container { source, archive })
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.archive
            .entry(name)
            .is_some_and(|entry| entry.kind == CfbEntryKind::Stream)
    }

    pub(crate) fn stream(&self, name: &str) -> Result<Vec<u8>, Failure> {
        self.source.read_stream(&self.archive, name)
    }
}
