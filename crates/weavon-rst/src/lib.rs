//! Reads and writes reStructuredText documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod gather;
mod reader;
mod writer;

use std::sync::Arc;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the reader for `rst`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Rst).then(|| {
        Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| {
                reader::read(s, o, c).map_err(Into::into)
            },
        ))
    })
}

/// Returns the writer for `rst`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Rst).then(|| {
        TemplateWriter::writer(|doc, options, context| {
            writer::write(doc, options, context).map_err(Into::into)
        })
    })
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

pub(crate) use weavon_core::error::{BoxError, app_err};

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
