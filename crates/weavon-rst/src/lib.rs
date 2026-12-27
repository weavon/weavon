//! Reads and writes reStructuredText documents.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod reader;
mod writer;

use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the reader for `rst`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Rst).then(|| {
        Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| {
                reader::read(s, o, c).map_err(Into::into)
            },
        ))
    })
}

/// Returns the writer for `rst`.
pub fn writer(format: &str) -> Option<Writer> {
    (format == FormatId::Rst).then(|| {
        TemplateWriter::writer(|doc, options, context| {
            writer::write(doc, options, context).map_err(Into::into)
        })
    })
}

fn named_admonition(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "attention"
            | "caution"
            | "danger"
            | "error"
            | "hint"
            | "important"
            | "note"
            | "tip"
            | "warning"
    )
}

#[inline(never)]
pub(crate) fn concat_slices(parts: &[&str]) -> String {
    let mut cap = 0usize;
    for part in parts {
        cap += part.len();
    }
    let mut out = String::with_capacity(cap);
    for part in parts {
        out.push_str(part);
    }
    out
}

#[inline(never)]
pub(crate) fn u64_str(mut n: u64) -> String {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        *buf.at_mut(i) = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..])
        .unwrap_or_default()
        .to_owned()
}

#[inline(never)]
pub(crate) fn usize_str(n: usize) -> String {
    u64_str(n as u64)
}

#[inline(never)]
pub(crate) fn i64_str(n: i64) -> String {
    if n < 0 {
        let mut s = String::from("-");
        s.push_str(&u64_str(n.unsigned_abs()));
        s
    } else {
        u64_str(n as u64)
    }
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

pub(crate) use weavon_core::error::{BoxError, app_err};

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
