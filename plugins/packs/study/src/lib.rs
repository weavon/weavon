//! The `study` plugin of Weavon. It reads one file for study or for an exam
//! and writes it as Pandoc JSON through the plugin interface
//! `weavon-plugin-1`.
//!
//! | Format | Recognised by | Output |
//! | --- | --- | --- |
//! | Anki `.apkg` and `.colpkg` | a collection in a ZIP archive | a heading for each deck, and a table of its notes for each note type |
//! | Quiz `.omr` (YAML) | a mapping with questions | the questions, an answer sheet with bubbles, and the answer key |
//!
//! [`package`] also writes Anki packages. The plugin interface has only
//! readers, so the module does not use the writer.

#![forbid(unsafe_code)]

mod anki;
pub mod package;
pub mod quiz;
mod sqlite;
mod zstd;

use weavon_plugin_kit::zip;
use weavon_plugin_sdk::{Failure, Input, Output};

/// The largest number of entries of one package. A package has one entry for
/// each media file.
pub const MAX_ENTRIES: usize = 1 << 17;
/// The size in bytes of the largest collection, before and after
/// decompression.
pub const MAX_COLLECTION_BYTES: usize = 256 << 20;
/// The largest number of notes of one collection.
pub const MAX_NOTES: usize = 1 << 20;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input in no format of the plugin,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin,
/// [`Failure::Encrypted`] for an encrypted package, and [`Failure::Input`] or
/// [`Failure::Output`] when the host refuses a read or a write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let mut magic = [0; 4];
    if input.read_exact_at(0, &mut magic).is_ok() && magic == *zip::LOCAL {
        return anki::write(input, output);
    }
    quiz::write(input, output)
}

/// Makes place for `len` more bytes. The memory doubles, so that many small
/// calls copy the bytes only a few times, but it does not pass `expected`.
fn grow(bytes: &mut Vec<u8>, len: usize, expected: usize) -> Result<(), Failure> {
    const SMALLEST: usize = 64 << 10;
    if bytes.capacity() - bytes.len() >= len {
        return Ok(());
    }
    let left = expected.saturating_sub(bytes.len());
    let len = len.max(left.min(bytes.len().max(SMALLEST)));
    bytes.try_reserve_exact(len).map_err(|_| Failure::Limit)
}

#[cfg(test)]
mod tests;
