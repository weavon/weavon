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
