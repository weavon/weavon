//! Additional document formats for Weavon.

#![forbid(unsafe_code)]

mod ansi;
mod bbcode;
mod chunked;
mod context;
mod highlight;
mod icml;
mod resource;
mod texinfo;
mod xml;

use std::sync::Arc;

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::shared::{chunks::inspect_tree, meta_context::meta_to_context};
use weavon_core::{Context, Error, Reader, Result, TemplateWriter, Writer, WriterOptions};
use weavon_layout::Doc;
use weavon_templates::{Template, Val};

/// Returns a reader for the requested format, if available.
pub fn reader(format: &str) -> Option<Reader> {
    (format == "xml").then(|| {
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
    let render: Render = match format {
        "xml" => xml::write,
        "chunkedhtml" => return Some(Writer::Binary(Arc::new(chunked::ChunkedHtml))),
        "ansi" => ansi::write,
        "context" => context::write,
        "icml" => icml::write,
        "texinfo" => texinfo::write,
        name => {
            let dialect = bbcode::Dialect::from_name(name)?;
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
            if output.len() as u64 > context.limits.max_input_size {
                return Err(output_limit_error());
            }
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

fn append_output(output: &mut String, text: &str, limit: u64) -> Result<()> {
    check_output(output.len().saturating_add(text.len()), limit)?;
    output.push_str(text);
    Ok(())
}

#[inline(never)]
fn push_joined(
    output: &mut String,
    first: &mut bool,
    part: &str,
    separator: &str,
    limit: u64,
    skip_empty: bool,
) -> Result<()> {
    if skip_empty && part.is_empty() {
        return Ok(());
    }
    if !*first {
        append_output(output, separator, limit)?;
    }
    append_output(output, part, limit)?;
    *first = false;
    Ok(())
}

#[inline(never)]
fn join_two(a: &str, b: &str, separator: &str, limit: u64, skip_empty: bool) -> Result<String> {
    let mut out = String::new();
    let mut first = true;
    push_joined(&mut out, &mut first, a, separator, limit, skip_empty)?;
    push_joined(&mut out, &mut first, b, separator, limit, skip_empty)?;
    Ok(out)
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

#[allow(clippy::too_many_arguments)]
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
    let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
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
    context.render_template(template, &scope, width)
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

#[cold]
#[inline(never)]
pub(crate) fn app_err(msg: &str) -> weavon_core::Error {
    weavon_core::Error::App(weavon_core::shared::text_from(msg))
}

#[cold]
#[inline(never)]
pub(crate) fn app_err_fmt(args: std::fmt::Arguments<'_>) -> weavon_core::Error {
    weavon_core::Error::App(args.to_string().into())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BoxError(pub(crate) Box<weavon_core::Error>);

impl std::fmt::Display for BoxError {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

impl std::ops::Deref for BoxError {
    type Target = weavon_core::Error;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<weavon_core::Error> for BoxError {
    #[cold]
    #[inline(never)]
    fn from(err: weavon_core::Error) -> Self {
        Self(Box::new(err))
    }
}

impl From<BoxError> for weavon_core::Error {
    #[cold]
    #[inline(never)]
    fn from(err: BoxError) -> Self {
        *err.0
    }
}

#[cfg(test)]
mod tests;
