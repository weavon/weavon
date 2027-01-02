//! Reads man and mdoc documents and writes man and ms documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod escape;
mod man;
mod mdoc;
mod writer;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};
use writer::Format;

/// Returns the reader for a supported format.
pub fn reader(format: &str) -> Option<Reader> {
    match FormatId::from_name(format) {
        Some(FormatId::Man) => Some(Reader::text_fn(|s, o, c| {
            man::read(s, o, c).map_err(Into::into)
        })),
        Some(FormatId::Mdoc) => Some(Reader::text_fn(|s, o, c| {
            mdoc::read(s, o, c).map_err(Into::into)
        })),
        _ => None,
    }
}

/// Returns the writer for a supported format.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Man) => Some(TemplateWriter::writer(|doc, options, context| {
            writer::write(Format::Man, doc, options, context)
                .map(weavon_core::shared::text_owned)
                .map_err(Into::into)
        })),
        Some(FormatId::Ms) => Some(TemplateWriter::writer(|doc, options, context| {
            writer::write(Format::Ms, doc, options, context)
                .map(weavon_core::shared::text_owned)
                .map_err(Into::into)
        })),
        _ => None,
    }
}

pub(crate) use weavon_core::error::{BoxError, CrateResult, app_err, parse_err, parse_err_fmt};

#[cfg(test)]
mod tests;
