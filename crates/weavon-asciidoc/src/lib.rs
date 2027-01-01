//! AsciiDoc readers and writers.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod reader;
mod writer;

use weavon_core::{Error, FormatId, Reader, TemplateWriter, Writer};

/// Returns the reader for a supported format.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Asciidoc)
        .then(|| Reader::text_fn(|s, o, c| unboxed(reader::read(s, o, c))))
}

/// Returns the writer for a supported format.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Asciidoc) => Some(TemplateWriter::writer(|d, o, c| {
            unboxed(writer::write(d, o, c, writer::Dialect::Modern))
        })),
        Some(FormatId::Asciidoctor) => Some(TemplateWriter::writer(|d, o, c| {
            unboxed(writer::write(d, o, c, writer::Dialect::Asciidoctor))
        })),
        Some(FormatId::AsciidocLegacy) => Some(TemplateWriter::writer(|d, o, c| {
            unboxed(writer::write(d, o, c, writer::Dialect::Legacy))
        })),
        _ => None,
    }
}

#[cold]
fn limit(kind: &str) -> BoxError {
    Error::Parse(weavon_core::shared::text_owned(weavon_data::concat3(
        "AsciiDoc ",
        kind,
        " limit exceeded",
    )))
    .into()
}

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[inline(never)]
fn unboxed<T>(result: CrateResult<T>) -> weavon_core::Result<T> {
    result.map_err(Into::into)
}

#[inline(never)]
fn check_deadline(context: &weavon_core::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}

#[cfg(test)]
mod tests;
