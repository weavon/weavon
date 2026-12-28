//! Reads and writes Typst documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod reader;
mod writer;

use std::sync::Arc;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the reader for Typst.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Typst).then(|| {
        Reader::Text(Arc::new(
            |sources: &weavon_core::Sources,
             options: &weavon_core::ReaderOptions,
             context: &mut weavon_core::Context| {
                reader::read(sources, options, context).map_err(Into::into)
            },
        ))
    })
}

/// Returns the writer for Typst.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Typst).then(|| {
        TemplateWriter::writer(
            |doc: &weavon_ast::Pandoc,
             options: &weavon_core::WriterOptions,
             context: &mut weavon_core::Context| {
                writer::write(doc, options, context)
                    .map(weavon_core::shared::text_owned)
                    .map_err(Into::into)
            },
        )
    })
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_owned(args.to_string()))
}

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod span_tests;
#[cfg(test)]
mod tests;
