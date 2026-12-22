//! Reader and writer for Jupyter notebooks.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod place;
mod reader;
mod schema;
mod writer;

use std::sync::Arc;

use weavon_core::{FormatId, Reader, Writer};

/// Returns the Jupyter notebook reader for `ipynb`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Ipynb).then(|| Reader::Text(Arc::new(reader::read)))
}

/// Returns the Jupyter notebook writer for `ipynb`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Ipynb).then(|| Writer::Text(Arc::new(writer::write)))
}

#[cfg(test)]
mod tests;
