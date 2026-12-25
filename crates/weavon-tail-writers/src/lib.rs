//! Additional document formats for Weavon.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod ansi;
mod bbcode;
mod chunked;
mod context;
mod escapes;
mod highlight;
mod icml;
mod resource;
mod texinfo;
mod xml;

use std::sync::Arc;

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::shared::{chunks::inspect_tree, meta_context::meta_to_context};
use weavon_core::{
    Context, Error, FormatId, Reader, Result, TemplateWriter, Writer, WriterOptions,
};
use weavon_layout::{Doc, Stream};
use weavon_templates::{Template, Val};

/// Returns a reader for the requested format, if available.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Xml).then(|| {
        Reader::Text(Arc::new(
            |sources: &weavon_core::Sources,
             options: &weavon_core::ReaderOptions,
             context: &mut Context| {
                xml::read(sources, options, context).map_err(Into::into)
            },
        ))
    })
}

/// Returns a writer for the requested format, if available.
pub fn writer(format: &str) -> Option<Writer> {
    type Render = fn(&Pandoc, &WriterOptions, &mut Context) -> CrateResult<String>;
    let render: Render = match FormatId::from_name(format) {
        Some(FormatId::Xml) => xml::write,
        Some(FormatId::Chunkedhtml) => return Some(Writer::Binary(Arc::new(chunked::ChunkedHtml))),
        Some(FormatId::Ansi) => ansi::write,
        Some(FormatId::Context) => context::write,
        Some(FormatId::Icml) => icml::write,
        Some(FormatId::Texinfo) => texinfo::write,
        _ => {
            let dialect = bbcode::Dialect::from_name(format)?;
            return Some(Writer::Text(Arc::new(TemplateWriter(
                move |doc: &Pandoc, options: &WriterOptions, context: &mut Context| {
                    validate(doc, context)?;
                    bbcode::write(dialect, doc, options, context)
                        .map(weavon_core::shared::text_owned)
                        .map_err(Into::into)
                },
            ))));
        }
    };
    Some(Writer::Text(Arc::new(TemplateWriter(
        move |doc: &Pandoc, options: &WriterOptions, context: &mut Context| {
            validate(doc, context)?;
            let output = render(doc, options, context).map_err(weavon_core::Error::from)?;
            check_output(output.len(), output_limit(context))?;
            Ok(weavon_core::shared::text_owned(output))
        },
    ))))
}

fn validate(doc: &Pandoc, context: &Context) -> Result<()> {
    inspect_tree(
        &doc.blocks,
        doc.meta.0.values(),
        context.limits.max_nesting_depth,
        |_| {},
    )
}

fn columns(options: &WriterOptions) -> Option<usize> {
    (options.wrap_text == weavon_core::WrapOption::WrapAuto)
        .then(|| usize::try_from(options.columns).ok())
        .flatten()
}

fn output_limit(context: &Context) -> u64 {
    let limits = &context.limits;
    limits.max_input_size.min(limits.max_output_size)
}

fn output_limit_error() -> Error {
    crate::app_err("The output exceeds the size limit.")
}

fn charge_output(remaining: &mut u64, bytes: usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(bytes as u64)
        .ok_or_else(output_limit_error)?;
    Ok(())
}

fn check_output(bytes: usize, mut limit: u64) -> Result<()> {
    charge_output(&mut limit, bytes)
}

fn fill(pattern: &str, args: &[&str]) -> String {
    let mut out = String::new();
    fill_into(&mut out, pattern, args);
    out
}

fn fill_into(out: &mut String, pattern: &str, args: &[&str]) {
    debug_assert_eq!(pattern.matches('{').count(), args.len());
    out.reserve(filled_len(pattern, args));
    let mut args = args.iter();
    for (index, part) in pattern.split('{').enumerate() {
        if index != 0 {
            out.push_str(args.next().copied().unwrap_or_default());
        }
        out.push_str(part.strip_prefix('}').unwrap_or(part));
    }
}

fn filled_len(pattern: &str, args: &[&str]) -> usize {
    let text = pattern.len().saturating_sub(2 * args.len());
    args.iter()
        .fold(text, |bytes, arg| bytes.saturating_add(arg.len()))
}

struct Budget {
    left: u64,
    over_limit: bool,
}

impl Budget {
    fn new(left: u64) -> Self {
        Self {
            left,
            over_limit: false,
        }
    }

    fn fits(&mut self, bytes: usize) -> bool {
        self.over_limit |= bytes as u64 > self.left;
        !self.over_limit
    }

    fn charge(&mut self, bytes: usize) -> bool {
        let fits = self.fits(bytes);
        if fits {
            self.left -= bytes as u64;
        }
        fits
    }
}

fn check_layout(doc: &Doc, limit: u64) -> Result<()> {
    check_output(doc.estimated_size(), limit)
}

fn render_template(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &Context,
    body: Doc,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
    fields: impl IntoIterator<Item = (&'static str, Val)>,
) -> Result<String> {
    render_template_with(doc, options, context, body, blocks, inlines, |scope| {
        set_template_defaults(scope, fields);
    })
}

fn set_template_defaults(
    scope: &mut weavon_templates::Context,
    fields: impl IntoIterator<Item = (&'static str, Val)>,
) {
    for (name, value) in fields {
        if scope.get(name).is_none() {
            scope.insert(name, value);
        }
    }
}

fn render_template_unwrapped(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &Context,
    body: Doc,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
    fields: impl IntoIterator<Item = (&'static str, Val)>,
) -> Result<String> {
    render_template_width(
        doc,
        options,
        context,
        body,
        blocks,
        inlines,
        None,
        |scope| {
            set_template_defaults(scope, fields);
        },
    )
}

fn render_template_with(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &Context,
    body: Doc,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
    set_fields: impl FnOnce(&mut weavon_templates::Context),
) -> Result<String> {
    render_template_width(
        doc,
        options,
        context,
        body,
        blocks,
        inlines,
        columns(options),
        set_fields,
    )
}

fn fragment_stream(context: &Context, width: Option<usize>) -> Stream {
    Stream::limited(
        width,
        usize::try_from(output_limit(context)).unwrap_or(usize::MAX),
    )
}

fn finish_fragment(stream: Stream) -> Result<String> {
    stream.finish_limited().ok_or_else(output_limit_error)
}

#[allow(
    clippy::too_many_arguments,
    reason = "each tail writer gives its own block and inline callbacks, line width and template fields"
)]
fn render_template_width(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &Context,
    body: Doc,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
    width: Option<usize>,
    set_fields: impl FnOnce(&mut weavon_templates::Context),
) -> Result<String> {
    let limit = usize::try_from(output_limit(context)).unwrap_or(usize::MAX);
    let Some(template) = &options.template else {
        return if width.is_none() {
            body.render_limited(limit).ok_or_else(output_limit_error)
        } else {
            Ok(body.render(width))
        };
    };
    let mut scope = meta_to_context(
        &doc.meta,
        &options.variables,
        context.limits.max_nesting_depth,
        blocks,
        inlines,
    )?;
    set_fields(&mut scope);
    scope.insert("body", Val::Simple(body));
    context.render_template_owned(template, scope, width)
}

fn default_template(format: &str, depth: usize) -> Result<Template> {
    let source = weavon_data::default_template(format).ok_or_else(|| {
        Error::Template(weavon_core::shared::text_owned(weavon_data::concat3(
            "No template is available for ",
            &*format,
            ".",
        )))
    })?;
    Template::compile(format, source, depth, &mut |name: &str| {
        weavon_data::data_file(&weavon_data::concat2("templates/", name))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
            .ok_or_else(|| {
                weavon_data::concat3("The template partial ", &*name, " is unavailable.")
            })
    })
    .map_err(|error| Error::Template(error.to_string().into()))
}

#[inline(never)]
fn rows(table: &weavon_ast::Table) -> Vec<(bool, &weavon_ast::Row)> {
    let mut out = Vec::new();
    for row in &table.head.rows {
        out.push((true, row));
    }
    for body in &table.bodies {
        for row in &body.head {
            out.push((true, row));
        }
        for row in &body.body {
            out.push((false, row));
        }
    }
    for row in &table.foot.rows {
        out.push((false, row));
    }
    out
}

pub(crate) use weavon_core::error::{BoxError, app_err, app_err_fmt};

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

#[cfg(test)]
mod tests;
