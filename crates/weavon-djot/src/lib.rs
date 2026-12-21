//! Reader and writer for Djot.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod attrs;
mod inlines;
mod reader;
mod writer;

use std::sync::Arc;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the Djot reader for `djot`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Djot).then(|| {
        Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| {
                reader::read(s, o, c).map_err(Into::into)
            },
        ))
    })
}

/// Returns the Djot writer for `djot`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Djot).then(|| {
        TemplateWriter::writer(
            |doc: &weavon_ast::Pandoc,
             options: &weavon_core::WriterOptions,
             context: &mut weavon_core::Context| {
                writer::write(doc, options, context).map(weavon_core::shared::text_owned)
            },
        )
    })
}

fn identifier(text: &str) -> String {
    let mut id = String::new();
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = !id.is_empty();
        } else if c.is_alphanumeric() || matches!(c, '-' | '_') {
            if space {
                id.push('-');
                space = false;
            }
            id.push(c);
        }
    }
    if id.is_empty() { "sec".into() } else { id }
}

fn depth_error() -> weavon_core::Error {
    weavon_core::Error::App(weavon_core::shared::text_from(
        "Djot exceeds the nesting limit",
    ))
}

fn size_error() -> weavon_core::Error {
    weavon_core::Error::App(weavon_core::shared::text_from(
        "Djot exceeds the conversion size limit",
    ))
}

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
