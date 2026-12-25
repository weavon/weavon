//! Lightweight text and outline formats for Weavon.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

use std::sync::Arc;

use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
use weavon_core::shared::text_from;
use weavon_core::{
    Context, Error, FormatId, Reader, ReaderOptions, Result, Sources, TemplateWriter, Writer,
    WriterOptions,
};

mod calendar;
mod contacts;
mod cues;
mod inline;
mod lines;
mod opml;
mod read;
mod records;
mod write;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Textile,
    Muse,
    T2t,
    Haddock,
    Opml,
    Vimdoc,
}

impl Format {
    fn get(name: &str) -> Option<Self> {
        Some(match FormatId::from_name(name) {
            Some(FormatId::Textile) => Self::Textile,
            Some(FormatId::Muse) => Self::Muse,
            Some(FormatId::T2t) => Self::T2t,
            Some(FormatId::Haddock) => Self::Haddock,
            Some(FormatId::Opml) => Self::Opml,
            Some(FormatId::Vimdoc) => Self::Vimdoc,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
enum NativeFormat {
    Calendar,
    Contacts,
    Cues(cues::Syntax),
}

impl NativeFormat {
    fn get(name: &str) -> Option<Self> {
        Some(match name {
            "ics" | "icalendar" => Self::Calendar,
            "vcf" | "vcard" => Self::Contacts,
            "vtt" | "webvtt" => Self::Cues(cues::Syntax::WebVtt),
            "srt" => Self::Cues(cues::Syntax::SubRip),
            _ => return None,
        })
    }

    fn read(self, sources: &Sources, context: &mut Context) -> Result<Pandoc> {
        check_input_size(sources, context)?;
        match self {
            Self::Calendar => calendar::read(sources, context),
            Self::Contacts => contacts::read(sources, context),
            Self::Cues(syntax) => cues::read(syntax, sources, context),
        }
    }
}

fn native_reader(name: &str) -> Option<Reader> {
    let format = NativeFormat::get(name)?;
    let name = text_from(name);
    Some(Reader::Text(Arc::new(
        move |sources: &Sources, _: &ReaderOptions, context: &mut Context| {
            if context.compat_mode().is_compat() {
                return Err(Error::UnknownReader(name.clone()));
            }
            format.read(sources, context)
        },
    )))
}

fn native_writer(name: &str) -> Option<Writer> {
    let NativeFormat::Cues(syntax) = NativeFormat::get(name)? else {
        return None;
    };
    let name = text_from(name);
    Some(Writer::Text(Arc::new(
        move |doc: &Pandoc, _: &WriterOptions, context: &mut Context| {
            if context.compat_mode().is_compat() {
                return Err(Error::UnknownWriter(name.clone()));
            }
            cues::write(syntax, doc, context)
        },
    )))
}

fn check_input_size(sources: &Sources, context: &Context) -> Result<()> {
    let size = sources
        .0
        .iter()
        .map(|source| source.text.len() as u64)
        .fold(0, u64::saturating_add);
    if size > context.limits.max_input_size {
        return Err(crate::app_err("The input is too large."));
    }
    Ok(())
}

/// A set of bytes for each format. Each byte has one bit for each format.
struct ByteSets([u8; 256]);

impl ByteSets {
    const fn new(sets: &[(Format, &[u8])]) -> Self {
        let mut table = [0; 256];
        let mut set = 0;
        while set < sets.len() {
            let (format, bytes) = sets[set];
            let mut index = 0;
            while index < bytes.len() {
                table[bytes[index] as usize] |= 1 << format as u8;
                index += 1;
            }
            set += 1;
        }
        Self(table)
    }

    fn has(&self, format: Format, byte: u8) -> bool {
        self.0
            .get(usize::from(byte))
            .is_some_and(|bits| bits & (1 << format as u8) != 0)
    }
}

/// Returns the reader for a supported input format.
///
/// The readers for iCalendar (`ics`, `icalendar`), vCard (`vcf`, `vcard`),
/// WebVTT (`vtt`, `webvtt`) and SubRip (`srt`) read in native mode only.
pub fn reader(name: &str) -> Option<Reader> {
    let Some(format) = Format::get(name) else {
        return native_reader(name);
    };
    if format == Format::Vimdoc {
        return None;
    }
    Some(Reader::Text(Arc::new(
        move |sources: &Sources, options: &ReaderOptions, context: &mut Context| {
            check_input_size(sources, context)?;
            let input = sources.concat();
            if format == Format::Opml {
                (opml::read(&input, options, context)).map_err(Into::into)
            } else {
                let macros = (format == Format::T2t).then(|| {
                    let input = context
                        .state
                        .input_files
                        .first()
                        .map_or("-", weavon_ast::Text::as_str)
                        .to_owned();
                    let output = context
                        .state
                        .output_file
                        .as_deref()
                        .unwrap_or_default()
                        .to_owned();
                    let clock = context.host();
                    let seconds = clock
                        .environment_variable("SOURCE_DATE_EPOCH")
                        .and_then(|value| weavon_data::parse_i64(value.trim()))
                        .unwrap_or_else(|| clock.current_time().unix_seconds);
                    let mtime = if input == "-" {
                        String::new()
                    } else {
                        clock
                            .path_times(&input)
                            .ok()
                            .map_or_else(String::new, |times| {
                                let seconds = times.modified.unix_seconds.rem_euclid(86_400) as u64;
                                weavon_data::iso_hms(seconds, true)
                            })
                    };
                    inline::T2tMacros {
                        input,
                        output,
                        date: iso_date(seconds),
                        mtime,
                    }
                });
                let names = source_starts(sources);
                (read::read(
                    format,
                    &input,
                    &names,
                    options,
                    &context.limits,
                    macros.as_ref(),
                    context.compat_mode().is_native(),
                ))
                .map_err(Into::into)
            }
        },
    )))
}

/// Returns the writer for a supported output format.
///
/// The writers for WebVTT (`vtt`, `webvtt`) and SubRip (`srt`) write in
/// native mode only.
pub fn writer(name: &str) -> Option<Writer> {
    let Some(format) = Format::get(name) else {
        return native_writer(name);
    };
    Some(Writer::Text(Arc::new(TemplateWriter(
        move |doc: &Pandoc, options: &WriterOptions, context: &mut Context| {
            if format == Format::Opml {
                opml::write(doc, options, context).map_err(Into::into)
            } else {
                write::write(format, doc, options, context).map_err(Into::into)
            }
        },
    ))))
}

fn iso_date(seconds: i64) -> String {
    let (year, month, day) = weavon_core::shared::civil_date(seconds.div_euclid(86_400));
    weavon_data::iso_date(year, month, day)
}

fn check_depth(depth: usize, limit: usize) -> Result<()> {
    if depth > limit {
        return Err(crate::app_err("The document is nested too deeply."));
    }
    Ok(())
}

pub(crate) fn expansion_budget(size: usize, limit: u64) -> usize {
    size.max(1024)
        .saturating_mul(64)
        .min(usize::try_from(limit).unwrap_or(usize::MAX))
}

fn output_limit() -> Error {
    crate::app_err("The output is too large.")
}

enum Content<'a> {
    Blocks(&'a [Block]),
    Inlines(&'a [Inline]),
    Meta(&'a MetaValue),
}

fn attr_size(attr: &Attr) -> usize {
    attr.id
        .len()
        .saturating_add(
            attr.classes
                .iter()
                .map(weavon_ast::Text::len)
                .sum::<usize>(),
        )
        .saturating_add(
            attr.attributes
                .iter()
                .map(|(key, value)| key.len() + value.len())
                .sum::<usize>(),
        )
}

pub(crate) fn document_budget(doc: &Pandoc, context: &Context) -> Result<usize> {
    use Content::*;
    let mut todo = vec![(0, Blocks(&doc.blocks))];
    todo.extend(doc.meta.0.values().map(|value| (0, Meta(value))));
    let mut size = 0usize;
    while let Some((depth, node)) = todo.pop() {
        check_depth(depth, context.limits.max_nesting_depth)?;
        let child = depth + 1;
        size = size.saturating_add(match node {
            Blocks(blocks) => {
                let mut bytes = blocks.len();
                for block in blocks {
                    bytes = bytes.saturating_add(match block {
                        Block::Plain(xs) | Block::Para(xs) => {
                            todo.push((depth, Inlines(xs)));
                            0
                        }
                        Block::Header(b) => {
                            let (_, attr, xs) = &**b;
                            todo.push((depth, Inlines(xs)));
                            attr_size(attr)
                        }
                        Block::LineBlock(lines) => {
                            todo.extend(lines.iter().map(|line| (depth, Inlines(line))));
                            0
                        }
                        Block::HorizontalRule => 0,
                        Block::CodeBlock(b) => {
                            let (attr, text) = &**b;
                            attr_size(attr).saturating_add(text.len())
                        }
                        Block::RawBlock(b) => {
                            let (format, text) = &**b;
                            format.as_str().len().saturating_add(text.len())
                        }
                        Block::BlockQuote(contents) => {
                            todo.push((child, Blocks(contents)));
                            0
                        }
                        Block::Div(b) => {
                            let (attr, contents) = &**b;
                            todo.push((child, Blocks(contents)));
                            attr_size(attr)
                        }
                        Block::Figure(b) => {
                            let (attr, caption, contents) = &**b;
                            todo.push((child, Blocks(contents)));
                            todo.push((child, Blocks(&caption.long)));
                            if let Some(short) = &caption.short {
                                todo.push((child, Inlines(short)));
                            }
                            attr_size(attr)
                        }
                        Block::BulletList(items) => {
                            todo.extend(items.iter().map(|item| (child, Blocks(item))));
                            items.len()
                        }
                        Block::OrderedList(b) => {
                            let (_, items) = &**b;
                            todo.extend(items.iter().map(|item| (child, Blocks(item))));
                            items.len()
                        }
                        Block::DefinitionList(items) => {
                            for (term, definitions) in items {
                                todo.push((child, Inlines(term)));
                                todo.extend(definitions.iter().map(|item| (child, Blocks(item))));
                            }
                            items.len()
                        }
                        Block::Table(table) => {
                            let mut bytes =
                                attr_size(&table.attr).saturating_add(table.col_specs.len());
                            todo.push((child, Blocks(&table.caption.long)));
                            if let Some(short) = &table.caption.short {
                                todo.push((child, Inlines(short)));
                            }
                            let mut rows: Vec<&weavon_ast::Row> = Vec::new();
                            rows.extend(&table.head.rows);
                            for body in &table.bodies {
                                rows.extend(&body.head);
                                rows.extend(&body.body);
                            }
                            rows.extend(&table.foot.rows);
                            for row in rows {
                                bytes = bytes
                                    .saturating_add(attr_size(&row.attr))
                                    .saturating_add(row.cells.len());
                                for cell in &row.cells {
                                    bytes = bytes.saturating_add(attr_size(&cell.attr));
                                    todo.push((child, Blocks(&cell.content)));
                                }
                            }
                            bytes
                        }
                    });
                }
                bytes
            }
            Inlines(xs) => {
                let mut bytes = xs.len();
                for x in xs {
                    bytes = bytes.saturating_add(match x {
                        Inline::Str(text) | Inline::Math(_, text) => text.len(),
                        Inline::RawInline(b) => {
                            let (format, text) = &**b;
                            format.as_str().len().saturating_add(text.len())
                        }
                        Inline::Code(b) => {
                            let (attr, text) = &**b;
                            attr_size(attr).saturating_add(text.len())
                        }
                        Inline::Emph(xs)
                        | Inline::Strong(xs)
                        | Inline::Underline(xs)
                        | Inline::Strikeout(xs)
                        | Inline::Subscript(xs)
                        | Inline::Superscript(xs)
                        | Inline::SmallCaps(xs)
                        | Inline::Quoted(_, xs) => {
                            todo.push((child, Inlines(xs)));
                            0
                        }
                        Inline::Cite(b) => {
                            let (citations, xs) = &**b;
                            todo.push((child, Inlines(xs)));
                            for citation in citations {
                                todo.push((child, Inlines(&citation.prefix)));
                                todo.push((child, Inlines(&citation.suffix)));
                                bytes = bytes.saturating_add(citation.id.len());
                            }
                            0
                        }
                        Inline::Span(b) => {
                            let (attr, xs) = &**b;
                            todo.push((child, Inlines(xs)));
                            attr_size(attr)
                        }
                        Inline::Link(b) | Inline::Image(b) => {
                            let (attr, xs, target) = &**b;
                            todo.push((child, Inlines(xs)));
                            attr_size(attr)
                                .saturating_add(target.url.len())
                                .saturating_add(target.title.len())
                        }
                        Inline::Note(blocks) => {
                            todo.push((child, Blocks(blocks)));
                            0
                        }
                        Inline::Space | Inline::SoftBreak | Inline::LineBreak => 0,
                    });
                }
                bytes
            }
            Meta(value) => match value {
                MetaValue::MetaMap(values) => {
                    todo.extend(values.values().map(|value| (child, Meta(value))));
                    values.keys().map(weavon_ast::Text::len).sum()
                }
                MetaValue::MetaList(values) => {
                    todo.extend(values.iter().map(|value| (child, Meta(value))));
                    values.len()
                }
                MetaValue::MetaBool(_) => 1,
                MetaValue::MetaString(text) => text.len(),
                MetaValue::MetaInlines(xs) => {
                    todo.push((depth, Inlines(xs)));
                    0
                }
                MetaValue::MetaBlocks(blocks) => {
                    todo.push((depth, Blocks(blocks)));
                    0
                }
            },
        });
        if size as u64 > context.limits.max_input_size {
            return Err(crate::app_err("The input is too large."));
        }
    }
    Ok(expansion_budget(size, context.limits.max_input_size))
}

/// Returns the byte offset of each source in [`Sources::concat`], and its
/// name.
fn source_starts(sources: &Sources) -> Vec<(usize, &str)> {
    let mut starts = Vec::with_capacity(sources.0.len());
    let mut offset = 0;
    for (index, source) in sources.0.iter().enumerate() {
        offset += usize::from(index > 0);
        starts.push((offset, source.name.as_str()));
        offset += source.text.len()
            + usize::from(!source.text.is_empty() && !source.text.ends_with('\n'));
    }
    starts
}

pub(crate) use weavon_core::error::{BoxError, app_err};

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
