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

use weavon_plugin_kit::source::PluginSource;
use weavon_plugin_kit::work::{Kept, Work, check_fuel};
use weavon_plugin_kit::zip;
use weavon_plugin_sdk::{Failure, Input, Output};

use container::Container;

/// The size in bytes of the largest file that the plugin reads.
pub const MAX_INPUT_BYTES: u64 = 1 << 30;
/// The largest number of storages and streams of one compound file.
pub const MAX_STREAMS: usize = 768;
/// The largest number of entries of one ZIP archive.
pub const MAX_ENTRIES: usize = 4_096;
/// The size in bytes of the largest stream or ZIP entry that the plugin
/// reads, before and after decompression.
pub const MAX_STREAM_BYTES: u64 = 64 << 20;
/// The largest sum in bytes of the streams or ZIP entries that the plugin
/// reads, after decompression.
pub const MAX_TOTAL_BYTES: u64 = 128 << 20;
/// The largest number of characters that the plugin reads from the text of
/// one document. A character counts each time that the document shows it.
pub const MAX_TEXT_CHARS: usize = 16 << 20;
/// The largest compression ratio of all HWP streams that the plugin reads
/// from one document. It applies to more than [`zip::RATIO_MIN_BYTES`] bytes
/// after decompression.
pub const MAX_RATIO: u64 = 200;
/// The largest sum in bytes of the formulas of one document. A part of a
/// formula counts each time that the plugin copies it to a larger part.
pub const MAX_FORMULA_BYTES: usize = 1 << 20;
/// The largest number of elements in the tag files of one OFD file, and of the
/// pieces of text that the tags name. A piece counts one time for each tag that
/// names it.
pub const MAX_TAGS: usize = 1 << 14;
/// The largest sum in bytes of the names and the texts of all tags of one OFD
/// file.
pub const MAX_TAG_BYTES: usize = 256 << 10;
/// The largest number of places in the grids of all tables of one document.
pub const MAX_TABLE_CELLS: usize = 1 << 15;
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
    let source = PluginSource::new(input);
    let container = Kept::new(Container::open(&source)?);
    if container.has(hwp::HEADER) {
        hwp::write(&container, output)
    } else if container.has(jtd::TEXT) {
        jtd::write(&container, output)
    } else {
        Err(Failure::UnknownFormat)
    }
}

struct Budget {
    work: Work,
    chars: usize,
    cells: usize,
    formula_bytes: usize,
    tags: usize,
    tag_bytes: usize,
}

fn spend(left: &mut usize, count: usize) -> Result<(), Failure> {
    *left = left.checked_sub(count).ok_or(Failure::Limit)?;
    Ok(())
}

/// Asks the host for the fuel to decode `chars` characters. The parts that make the
/// inlines and write them ask for their own fuel.
fn check_text(chars: usize) -> Result<(), Failure> {
    const UNITS_PER_CHAR: u64 = 200;
    check_fuel(chars as u64 * UNITS_PER_CHAR)
}

impl Budget {
    fn new(work: &Work) -> Self {
        Budget {
            work: work.clone(),
            chars: MAX_TEXT_CHARS,
            cells: MAX_TABLE_CELLS,
            formula_bytes: MAX_FORMULA_BYTES,
            tags: MAX_TAGS,
            tag_bytes: MAX_TAG_BYTES,
        }
    }

    /// Takes the characters of a text that the plugin reads next.
    fn spend_text(&mut self, chars: usize) -> Result<(), Failure> {
        check_text(chars)?;
        spend(&mut self.chars, chars)
    }

    /// Takes the fuel of the spaces that the output does not have, and asks the host for the
    /// fuel of the other characters.
    fn spend_repeated_spaces(&self, run: &[u16]) -> Result<(), Failure> {
        const UNITS_PER_SPACE: u64 = 130;
        const UNITS_PER_OTHER_SPACE: u64 = 400;
        /// The measured fuel to see whether a unit is a space.
        const UNITS_PER_UNIT: u64 = 60;
        check_fuel(run.len() as u64 * UNITS_PER_UNIT)?;
        let is_space = |unit: u16| char::from_u32(unit.into()).is_some_and(char::is_whitespace);
        for pair in run.windows(2) {
            if pair.iter().all(|&unit| is_space(unit)) {
                let is_ascii = pair.starts_with(&[u16::from(b' ')]);
                let units = if is_ascii {
                    UNITS_PER_SPACE
                } else {
                    UNITS_PER_OTHER_SPACE
                };
                self.work.spend(1, units)?;
            }
        }
        check_text(run.len())
    }

    fn spend_cells(&mut self, cells: usize) -> Result<(), Failure> {
        const UNITS_PER_EMPTY_CELL: u64 = 360;
        spend(&mut self.cells, cells)?;
        self.work.spend(cells, UNITS_PER_EMPTY_CELL)
    }

    fn spend_formula(&mut self, bytes: usize) -> Result<(), Failure> {
        const UNITS_PER_BYTE: u64 = 45;
        spend(&mut self.formula_bytes, bytes)?;
        self.work.spend(bytes, UNITS_PER_BYTE)
    }

    fn spend_tag(&mut self, text: &str) -> Result<(), Failure> {
        const UNITS_PER_TAG: u64 = 600;
        const UNITS_PER_BYTE: u64 = 40;
        spend(&mut self.tags, 1)?;
        spend(&mut self.tag_bytes, text.len())?;
        self.work.spend(1, UNITS_PER_TAG)?;
        self.work.spend(text.len(), UNITS_PER_BYTE)?;
        self.spend_text(text.len())
    }
}

#[cfg(test)]
mod tests;
