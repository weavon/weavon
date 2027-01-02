//! Reader and writer for Jupyter notebooks.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod base64;
mod place;
mod reader;
mod schema;
mod writer;

use weavon_core::{FormatId, Reader, Writer};

pub(crate) use weavon_core::error::{BoxError, CrateResult, check_deadline, unboxed};

/// Returns the Jupyter notebook reader for `ipynb`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Ipynb).then(|| {
        Reader::text_fn(|sources, options, context| {
            unboxed(reader::read(sources, options, context))
        })
    })
}

/// Returns the Jupyter notebook writer for `ipynb`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Ipynb).then(|| {
        Writer::text_fn(|doc, options, context| unboxed(writer::write(doc, options, context)))
    })
}

#[cfg(test)]
mod tests;
