//! Rich Text Format (RTF) reader and writer.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::sync::Arc;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

mod blocks;
mod lexer;
mod reader;
mod writer;

/// Returns the reader for the RTF format.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Rtf).then(|| {
        Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| { unboxed(reader::read(s, o, c)) },
        ))
    })
}

/// Returns the writer for the RTF format.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Rtf).then(|| {
        TemplateWriter::writer(
            |doc: &weavon_ast::Pandoc,
             options: &weavon_core::WriterOptions,
             context: &mut weavon_core::Context| {
                unboxed(writer::write(doc, options, context).map(weavon_core::shared::text_owned))
            },
        )
    })
}

pub(crate) use weavon_core::error::BoxError;

#[cold]
#[inline(never)]
fn app_err(message: &str) -> BoxError {
    weavon_core::error::app_err(message).into()
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[inline(never)]
fn unboxed<T>(result: CrateResult<T>) -> weavon_core::Result<T> {
    result.map_err(Into::into)
}

#[inline(never)]
fn check_deadline(context: &weavon_core::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}
