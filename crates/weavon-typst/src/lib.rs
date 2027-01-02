//! Reads and writes Typst documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

#[macro_use(cold)]
extern crate weavon_data;

mod cold_text;
mod reader;
mod writer;

use weavon_core::{FormatId, Reader, Writer};

/// Returns the reader for Typst.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Typst).then(|| {
        Reader::text_fn(|sources, options, context| {
            reader::read(sources, options, context).map_err(Into::into)
        })
    })
}

/// Returns the writer for Typst.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Typst).then(|| {
        Writer::text_tagged(0, true, |_, doc, options, context| {
            writer::write(doc, options, context)
                .map(weavon_core::shared::text_owned)
                .map_err(Into::into)
        })
    })
}

pub(crate) use weavon_core::error::{BoxError, CrateResult, parse_err_fmt};

#[cfg(test)]
mod span_tests;
#[cfg(test)]
mod tests;
