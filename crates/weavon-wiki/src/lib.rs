//! Readers and writers for wiki markup.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

mod dialect_inline;
mod dialect_reader;
mod dialect_writer;
pub(crate) use weavon_core::gather;
mod inline;
mod reader;
mod scan;
mod table;
mod tikiwiki;
mod twiki;
mod vimwiki;
mod writer;
mod xwiki;
mod zimwiki;

use weavon_core::{
    Context, FormatId, Reader, ReaderOptions, Sources, TemplateWriter, Writer, WriterOptions,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wiki {
    Media,
    Doku,
    Jira,
    Creole,
}

impl Wiki {
    fn from_name(name: &str) -> Option<Self> {
        match FormatId::from_name(name) {
            Some(FormatId::Mediawiki) => Some(Self::Media),
            Some(FormatId::Dokuwiki) => Some(Self::Doku),
            Some(FormatId::Jira) => Some(Self::Jira),
            Some(FormatId::Creole) => Some(Self::Creole),
            _ => None,
        }
    }
}

/// Returns the text reader for the selected wiki format.
pub fn reader(format: &str) -> Option<Reader> {
    match FormatId::from_name(format) {
        Some(FormatId::Tikiwiki) => {
            return Some(Reader::text_fn(|s, o, c| {
                tikiwiki::read(s, o, c).map_err(Into::into)
            }));
        }
        Some(FormatId::Twiki) => {
            return Some(Reader::text_fn(|s, o, c| {
                twiki::read(s, o, c).map_err(Into::into)
            }));
        }
        Some(FormatId::Vimwiki) => {
            return Some(Reader::text_fn(|s, o, c| {
                vimwiki::read(s, o, c).map_err(Into::into)
            }));
        }
        _ => {}
    }
    let wiki = Wiki::from_name(format)?;
    Some(Reader::text_tagged(wiki as u8, read_wiki_tagged))
}

fn wiki_from_tag(tag: u8) -> Wiki {
    match tag {
        0 => Wiki::Media,
        1 => Wiki::Doku,
        2 => Wiki::Jira,
        _ => Wiki::Creole,
    }
}

fn read_wiki_tagged(
    tag: u8,
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> weavon_core::Result<weavon_ast::Pandoc> {
    reader::read(wiki_from_tag(tag), sources, options, context).map_err(Into::into)
}

fn write_wiki_tagged(
    tag: u8,
    doc: &weavon_ast::Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> weavon_core::Result<weavon_ast::Text> {
    writer::write(wiki_from_tag(tag), doc, options, context).map_err(Into::into)
}

/// Returns the text writer for the selected wiki format.
pub fn writer(format: &str) -> Option<Writer> {
    match FormatId::from_name(format) {
        Some(FormatId::Xwiki) => {
            return Some(TemplateWriter::writer(|doc, options, context| {
                xwiki::write(doc, options, context).map_err(Into::into)
            }));
        }
        Some(FormatId::Zimwiki) => {
            return Some(TemplateWriter::writer(|doc, options, context| {
                zimwiki::write(doc, options, context).map_err(Into::into)
            }));
        }
        _ => {}
    }
    let wiki = Wiki::from_name(format)?;
    if wiki == Wiki::Creole {
        return None;
    }
    Some(Writer::text_tagged(wiki as u8, true, write_wiki_tagged))
}

fn output_limit(context: &Context) -> u64 {
    let limits = &context.limits;
    (limits.max_input_size.min(limits.max_output_size)).min(64 << 20)
}

fn depth_error() -> weavon_core::Error {
    crate::parse_err("Wiki nesting depth limit exceeded")
}

fn cell_error() -> weavon_core::Error {
    crate::parse_err("Wiki table cell limit exceeded")
}

#[cold]
#[inline(never)]
pub(crate) fn parse_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::Parse(weavon_core::shared::text_from(msg))
}

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod dialect_limits;
#[cfg(test)]
mod tests;
