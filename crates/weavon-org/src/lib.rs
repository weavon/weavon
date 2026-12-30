//! Reads and writes Emacs Org-mode documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod gather;
mod reader;
mod shared;
mod writer;

use std::sync::Arc;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the text reader for Org.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Org).then(|| {
        Reader::Text(Arc::new(
            |sources: &weavon_core::Sources,
             options: &weavon_core::ReaderOptions,
             context: &mut weavon_core::Context| {
                reader::read(sources, options, context).map_err(Into::into)
            },
        ))
    })
}

/// Returns the text writer for Org.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Org).then(|| {
        TemplateWriter::writer(|doc, options, context| {
            writer::write(doc, options, context).map_err(Into::into)
        })
    })
}

pub(crate) use weavon_core::error::{BoxError, app_err_fmt};

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod oracle_cases;
#[cfg(test)]
mod tests;
