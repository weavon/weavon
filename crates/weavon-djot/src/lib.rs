//! Reader and writer for Djot.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod attrs;
mod inlines;
mod reader;
mod writer;

use std::sync::Arc;

use weavon_ast::walk::walk_inlines_mut;
use weavon_ast::{Inline, Text};
use weavon_core::shared::stringify;
use weavon_core::{FormatId, Reader, TemplateWriter, Writer};

/// Returns the Djot reader for `djot`.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Djot).then(|| {
        Reader::Text(Arc::new(
            |s: &weavon_core::Sources,
             o: &weavon_core::ReaderOptions,
             c: &mut weavon_core::Context| { unboxed(reader::read(s, o, c)) },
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
                unboxed(writer::write(doc, options, context).map(weavon_core::shared::text_owned))
            },
        )
    })
}

fn heading_text(nodes: &[Inline]) -> Text {
    let mut nodes = nodes.to_vec();
    walk_inlines_mut(&mut nodes, |node| {
        let text = match node {
            Inline::Math(_, text) => weavon_data::concat3("$`", text, "`"),
            Inline::RawInline(b) if b.0.0 == inlines::NOTE => weavon_data::concat3("[^", &b.1, "]"),
            Inline::Span(b) if b.0.has_class("symbol") => {
                weavon_data::concat3(":", &stringify(&b.1), ":")
            }
            Inline::Span(b) => match b.0.get("data-emoji") {
                Some(name) => weavon_data::concat3(":", name, ":"),
                None => return,
            },
            _ => return,
        };
        *node = Inline::Str(weavon_core::shared::text_owned(text));
    });
    stringify(&nodes)
}

fn identifier(text: &str) -> String {
    let removed = |c: char| {
        c.is_whitespace()
            || c.is_ascii_punctuation() && !matches!(c, '-' | '_' | ':' | ';' | '?' | '\'' | '"')
    };
    let mut id = String::new();
    for part in text.split(removed).filter(|part| !part.is_empty()) {
        if !id.is_empty() {
            id.push('-');
        }
        id.push_str(part);
    }
    if id.is_empty() { "sec".into() } else { id }
}

const STARTS_MARKUP: u8 = 1;
const NEEDS_ESCAPE: u8 = 2;

static BYTE_CLASSES: [u8; 256] = {
    let classes = with_class([0; 256], b" \t\n\\`$[]!{}_*~^+=-<:'\".", STARTS_MARKUP);
    with_class(classes, b" \n\\`*_^~[]{}<>|'\"!$-.:\xe2", NEEDS_ESCAPE)
};

const fn with_class(mut classes: [u8; 256], mut bytes: &[u8], class: u8) -> [u8; 256] {
    while let [byte, rest @ ..] = bytes {
        classes[*byte as usize] |= class;
        bytes = rest;
    }
    classes
}

fn can_start_markup(byte: u8) -> bool {
    BYTE_CLASSES[usize::from(byte)] & STARTS_MARKUP != 0
}

fn can_need_escape(byte: u8) -> bool {
    BYTE_CLASSES[usize::from(byte)] & NEEDS_ESCAPE != 0
}

fn depth_error() -> BoxError {
    weavon_core::error::app_err("Djot exceeds the nesting limit").into()
}

fn size_error() -> BoxError {
    weavon_core::error::app_err("Djot exceeds the conversion size limit").into()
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
