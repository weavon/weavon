//! The `regional` plugin of Weavon. It reads one document in a format of
//! an East Asian office program and writes it as Pandoc JSON through the
//! plugin interface `weavon-plugin-1`.
//!
//! | Format | Recognised by | Output |
//! | --- | --- | --- |
//! | Hangul word processor `.hwp` (HWP 5.0) | the stream `FileHeader` of a compound file | the headings, paragraphs, lists, tables, equations, links, notes, and text boxes |
//! | OFD `.ofd` (GB/T 33190) | the entry `OFD.xml` of a ZIP archive | the paragraphs and tables of each page, in reading order |
//! | Ichitaro `.jtd` | the stream `DocumentText` of a compound file | the paragraphs and tables |
//!
//! Each reader checks each offset and each count of the file against the
//! bytes that the file has, and the caps below, before it allocates memory.
//!
//! The HWP reader follows the public specification of Hancom, which asks
//! for this sentence. 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개
//! 문서를 참고하여 개발하였습니다.

#![forbid(unsafe_code)]

mod bytes;
mod container;
mod cp932;
mod flow;
mod grid;
mod hwp;
mod inline;
mod jtd;
mod ofd;
mod rules;
mod summary;

use weavon_plugin_kit::zip;
use weavon_plugin_sdk::{Failure, Input, Output};

use container::{Container, PluginSource};

/// The size in bytes of the largest file that the plugin reads.
pub const MAX_INPUT_BYTES: u64 = 1 << 30;
/// The largest number of storages, streams, or ZIP entries of one file.
pub const MAX_ENTRIES: usize = 8_192;
/// The size in bytes of the largest stream or ZIP entry that the plugin
/// reads, before and after decompression.
pub const MAX_STREAM_BYTES: u64 = 64 << 20;
/// The largest sum in bytes of the streams or ZIP entries that the plugin
/// reads, after decompression.
pub const MAX_TOTAL_BYTES: u64 = 128 << 20;
/// The largest number of characters that the plugin reads from the text of
/// one document. A character counts each time that the document shows it.
pub const MAX_TEXT_CHARS: usize = 16 << 20;
/// The largest number of places in the grids of all tables of one document.
pub const MAX_TABLE_CELLS: usize = 1 << 20;
/// The largest number of tables, text boxes, and notes in each other.
pub const MAX_NESTING: usize = 16;
/// The largest number of pages of one OFD document.
pub const MAX_PAGES: usize = 1 << 14;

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
    let mut magic = [0; 4];
    if input.read_exact_at(0, &mut magic).is_ok() && magic == *zip::LOCAL {
        return ofd::write(input, output);
    }
    let source = PluginSource(input);
    let container = Container::open(&source)?;
    if container.has(hwp::HEADER) {
        hwp::write(&container, output)
    } else if container.has(jtd::TEXT) {
        jtd::write(&container, output)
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
