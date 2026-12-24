//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compatible ODT, FODT, and OpenDocument readers and writers.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod ns;
mod ods;
mod reader;

pub use ods::sheet_cells;

use std::sync::Arc;

use weavon_ast::Pandoc;
use weavon_core::{
    BinaryReader, Context, FormatId, Reader, ReaderOptions, Result, Sources, TextReader,
};

/// Returns the ODT or FODT reader for `"odt"` and `"fodt"`.
pub fn reader(format: &str) -> Option<Reader> {
    match FormatId::from_name(format) {
        Some(FormatId::Odt) => Some(Reader::Binary(Arc::new(OdtReader))),
        Some(FormatId::Fodt) => Some(Reader::Text(Arc::new(FodtReader))),
        _ => None,
    }
}

struct OdtReader;

impl BinaryReader for OdtReader {
    fn read(&self, bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
        (reader::read_odt(bytes, options, context)).map_err(Into::into)
    }
}

struct FodtReader;

impl TextReader for FodtReader {
    fn read(
        &self,
        sources: &Sources,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        (reader::read_fodt(sources, options, context)).map_err(Into::into)
    }
}

mod writer;

/// Returns an OpenDocument writer for a supported format.
pub fn writer(format: &str) -> Option<weavon_core::Writer> {
    writer::writer(format)
}

pub(crate) use weavon_core::error::{BoxError, app_err_fmt};

/// Returns `false` for a text that has only white space, control characters,
/// and characters that Unicode ignores by default or uses only as a format
/// control.
pub(crate) fn has_visible_text(text: &str) -> bool {
    let is_invisible = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                u32::from(c),
                0xAD | 0x34F
                    | 0x61C
                    | 0x115F..=0x1160
                    | 0x17B4..=0x17B5
                    | 0x180B..=0x180F
                    | 0x200B..=0x200F
                    | 0x202A..=0x202E
                    | 0x2060..=0x206F
                    | 0x3164
                    | 0xFE00..=0xFE0F
                    | 0xFEFF
                    | 0xFFA0
                    | 0xFFF0..=0xFFFB
                    | 0x13430..=0x1343F
                    | 0x1BCA0..=0x1BCA3
                    | 0x1D173..=0x1D17A
                    | 0xE0000..=0xE0FFF
            )
    };
    !text.chars().all(is_invisible)
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_owned(args.to_string()))
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
const INVISIBLE_TEXTS: [&str; 21] = [
    "\u{200b}",
    "\u{200c}\u{200d}",
    "\u{feff}",
    "\u{ad}",
    "\u{200e}\u{200f}\u{202a}\u{202e}\u{2060}\u{2064}",
    "\u{2066}\u{2067}\u{2068}\u{2069}",
    "\u{206a} \u{206f}",
    "\u{61c}",
    "\u{180e}",
    "\u{34f}",
    "\u{fe0f}",
    "\u{e0061}\u{e007f}",
    "\u{e0100}",
    "\u{fff9}\u{fffb}",
    "\u{13430}",
    "\u{1bca0}",
    "\u{1d173}",
    "\u{3164}",
    "\u{7f}",
    "\u{85}\u{9f}",
    "\u{a0}\u{2003}\u{3000}",
];
