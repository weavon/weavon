//! Reads and writes reStructuredText documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub(crate) use weavon_core::gather;
mod reader;
mod writer;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the reader for `rst`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Rst)
        .then(|| Reader::text_fn(|s, o, c| reader::read(s, o, c).map_err(Into::into)))
}

/// Returns the writer for `rst`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Rst).then(|| {
        TemplateWriter::writer(|doc, options, context| {
            writer::write(doc, options, context).map_err(Into::into)
        })
    })
}

pub(crate) use weavon_core::error::{BoxError, CrateResult, app_err, parse_err, parse_err_fmt};

#[cfg(test)]
mod tests;
