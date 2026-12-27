//! The `legacy-office` plugin of Weavon. It reads one document in a binary
//! format of Microsoft Office 97 to 2003 and writes it as Pandoc JSON
//! through the plugin interface `weavon-plugin-1`.
//!
//! | Format | Recognised by the stream | Output |
//! | --- | --- | --- |
//! | Word `.doc` (MS-DOC) | `WordDocument` | the headings, paragraphs, lists, tables, links, notes, and text boxes |
//! | Excel `.xls` (MS-XLS, BIFF8) | `Workbook` or `Book` | a level 2 heading and a table for each worksheet |
//! | PowerPoint `.ppt` (MS-PPT) | `PowerPoint Document` | a level 2 heading for each slide, its text and tables, and a `notes` division |
//!
//! Each reader follows the Microsoft Open Specifications. It checks each
//! offset and each count of the file against the bytes that the file has,
//! and the caps below, before it allocates memory.

#![forbid(unsafe_code)]

mod bytes;
mod charset;
mod container;
mod doc;
mod flow;
mod grid;
mod inline;
mod ppt;
mod summary;
mod symbol;
mod xls;

use weavon_plugin_kit::source::PluginSource;
use weavon_plugin_sdk::{Failure, Input, Output};

use container::Container;

/// The size in bytes of the largest file that the plugin reads.
pub const MAX_INPUT_BYTES: u64 = 1 << 30;
/// The largest number of storages and streams of one file.
pub const MAX_ENTRIES: usize = 8_192;
/// The size in bytes of the largest stream that the plugin reads.
pub const MAX_STREAM_BYTES: u64 = 64 << 20;
/// The largest sum in bytes of the streams that the plugin reads.
pub const MAX_TOTAL_BYTES: u64 = 128 << 20;
/// The largest number of characters that the plugin reads from the text of
/// one document. A character counts each time that the document shows it.
pub const MAX_TEXT_CHARS: usize = 16 << 20;
/// The largest number of places in the grids of all tables of one document.
pub const MAX_TABLE_CELLS: usize = 1 << 20;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input in no format of the plugin,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin,
/// [`Failure::Encrypted`] for an encrypted document, and [`Failure::Input`]
/// or [`Failure::Output`] when the host refuses a read or a write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let source = PluginSource::new(input);
    let container = Container::open(&source)?;
    if let Some(name) = ["Workbook", "Book"]
        .into_iter()
        .find(|name| container.has(name))
    {
        xls::write(&container, name, output)
    } else if container.has(doc::STREAM) {
        doc::write(&container, output)
    } else if container.has(ppt::STREAM) {
        ppt::write(&container, output)
    } else {
        Err(Failure::UnknownFormat)
    }
}

struct Budget {
    chars: usize,
    cells: usize,
}

impl Budget {
    fn new() -> Self {
        Budget {
            chars: MAX_TEXT_CHARS,
            cells: MAX_TABLE_CELLS,
        }
    }

    fn spend_text(&mut self, chars: usize) -> Result<(), Failure> {
        self.chars = self.chars.checked_sub(chars).ok_or(Failure::Limit)?;
        Ok(())
    }

    fn spend_cells(&mut self, cells: usize) -> Result<(), Failure> {
        self.cells = self.cells.checked_sub(cells).ok_or(Failure::Limit)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
