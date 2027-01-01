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

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::shared::{chunks::inspect_tree, meta_context::meta_to_context};
use weavon_core::{Context, Error, FormatId, Reader, Result, Writer, WriterOptions};
use weavon_layout::{Doc, Stream};
use weavon_templates::{Template, Val};

/// Returns a reader for the requested format, if available.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Xml)
        .then(|| Reader::text_fn(|s, o, c| xml::read(s, o, c).map_err(Into::into)))
}

/// Returns a writer for the requested format, if available.
pub fn writer(format: &str) -> Option<Writer> {
    let tag = match FormatId::from_name(format) {
        Some(FormatId::Xml) => 0,
        Some(FormatId::Chunkedhtml) => return Some(Writer::binary_template_fn(chunked::write)),
        Some(FormatId::Ansi) => 1,
        Some(FormatId::Context) => 2,
        Some(FormatId::Icml) => 3,
        Some(FormatId::Texinfo) => 4,
        _ => {
            let dialect = bbcode::Dialect::from_name(format)?;
            return Some(Writer::text_tagged(
                dialect as u8,
                true,
                write_bbcode_tagged,
            ));
        }
    };
    Some(Writer::text_tagged(tag, true, write_tail_tagged))
}

fn write_bbcode_tagged(
    tag: u8,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<weavon_ast::Text> {
    let dialect = match tag {
        0 => bbcode::Dialect::Base,
        1 => bbcode::Dialect::Fluxbb,
        2 => bbcode::Dialect::Hubzilla,
        3 => bbcode::Dialect::Phpbb,
        4 => bbcode::Dialect::Steam,
        _ => bbcode::Dialect::Xenforo,
    };
    validate(doc, context)?;
    bbcode::write(dialect, doc, options, context)
        .map(weavon_core::shared::text_owned)
        .map_err(Into::into)
}

fn write_tail_tagged(
    tag: u8,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<weavon_ast::Text> {
    let render: fn(&Pandoc, &WriterOptions, &mut Context) -> CrateResult<String> = match tag {
        0 => xml::write,
        1 => ansi::write,
        2 => context::write,
        3 => icml::write,
        _ => texinfo::write,
    };
    validate(doc, context)?;
    let output = render(doc, options, context).map_err(weavon_core::Error::from)?;
    check_output(output.len(), output_limit(context))?;
    Ok(weavon_core::shared::text_owned(output))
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

/// Adds `doc` to `out` after a separator. An empty document adds nothing.
fn stack(out: &mut Doc, doc: Doc, separator: fn() -> Doc) {
    if !doc.is_empty() {
        if !out.is_empty() {
            *out += separator();
        }
        *out += doc;
    }
}

/// Makes the template variables of the metadata, with `fields` as defaults.
/// Without a template the result is `None`.
fn template_scope(
    doc: &Pandoc,
    options: &WriterOptions,
    depth: usize,
    blocks: &mut dyn FnMut(&[Block]) -> Result<Doc>,
    inlines: &mut dyn FnMut(&[Inline]) -> Result<Doc>,
    fields: Vec<(&'static str, Val)>,
) -> Result<Option<weavon_templates::Context>> {
    if options.template.is_none() {
        return Ok(None);
    }
    let mut scope = meta_to_context(&doc.meta, &options.variables, depth, blocks, inlines)?;
    for (name, value) in fields {
        if scope.get(name).is_none() {
            scope.insert(name, value);
        }
    }
    Ok(Some(scope))
}

fn render_template(
    options: &WriterOptions,
    context: &Context,
    body: Doc,
    scope: Option<weavon_templates::Context>,
    width: Option<usize>,
) -> Result<String> {
    if let (Some(template), Some(mut scope)) = (&options.template, scope) {
        scope.insert("body", Val::from(body));
        context.render_template_owned(template, scope, width)
    } else if width.is_none() {
        let limit = usize::try_from(output_limit(context)).unwrap_or(usize::MAX);
        body.render_limited(limit).ok_or_else(output_limit_error)
    } else {
        Ok(body.render(width))
    }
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

fn default_template(format: &str, depth: usize) -> Result<Template> {
    let source = weavon_data::default_template(format).ok_or_else(|| {
        Error::Template(weavon_core::shared::text_owned(weavon_data::concat3(
            "No template is available for ",
            format,
            ".",
        )))
    })?;
    Template::compile(format, source, depth, &mut |name: &str| {
        weavon_data::data_file(&weavon_data::concat2("templates/", name))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_owned)
            .ok_or_else(|| weavon_data::concat3("The template partial ", name, " is unavailable."))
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
