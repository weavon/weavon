//! Reads man and mdoc documents and writes man and ms documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod escape;
mod man;
mod mdoc;
mod writer;

use std::sync::Arc;

use weavon_core::{Reader, TemplateWriter, Writer};
use writer::Format;

/// Returns the reader for a supported format.
pub fn reader(format: &str) -> Option<Reader> {
    match format {
        "man" => Some(Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| { man::read(s, o, c).map_err(Into::into) },
        ))),
        "mdoc" => Some(Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| { mdoc::read(s, o, c).map_err(Into::into) },
        ))),
        _ => None,
    }
}

/// Returns the writer for a supported format.
pub fn writer(format: &str) -> Option<Writer> {
    let format = match format {
        "man" => Format::Man,
        "ms" => Format::Ms,
        _ => return None,
    };
    Some(Writer::Text(Arc::new(TemplateWriter(
        move |doc: &weavon_ast::Pandoc,
              options: &weavon_core::WriterOptions,
              context: &mut weavon_core::Context| {
            writer::write(format, doc, options, context)
                .map(weavon_core::shared::text_owned)
                .map_err(Into::into)
        },
    ))))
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
