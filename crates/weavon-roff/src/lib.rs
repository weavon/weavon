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

pub(crate) use weavon_core::error::{BoxError, app_err};

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::Parse(args.to_string().into())
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
