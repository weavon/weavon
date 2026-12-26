//! The writes of a build into its output folder.

use std::path::Path;

use crate::Result;
use crate::staged::{StagedFile, TEMPORARY, replaced_permissions};

/// Writes `bytes` beside the output `path`. The new file gets the access mode of
/// the output that it replaces.
pub(in crate::subcommands) fn stage_output(path: &Path, bytes: &[u8]) -> Result<StagedFile> {
    let replaced = replaced_permissions(path, "An output needs")?;
    StagedFile::write(TEMPORARY, path, replaced, bytes)
}

pub(in crate::subcommands) fn publish(mut staged: StagedFile) -> Result<()> {
    let published = staged.publish();
    #[cfg(windows)]
    if published.is_err() && std::fs::remove_file(&staged.target).is_ok() {
        return staged.publish();
    }
    published
}

pub(in crate::subcommands) fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(stage_output(path, bytes)?)
}

/// Writes a file that only Weavon reads, such as the record of the outputs.
pub(in crate::subcommands) fn write_state(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(StagedFile::write(TEMPORARY, path, None, bytes)?)
}
