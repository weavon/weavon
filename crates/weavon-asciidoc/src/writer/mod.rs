use weavon_ast::slicing::CellExt as _;

mod blocks;
mod inlines;
mod marks;
mod ordered;
mod tables;

use crate::CrateResult as Result;
use weavon_ast::walk::query_inlines;
use weavon_ast::{Inline, Pandoc, Text};
use weavon_core::shared::chunks::inspect_tree;
use weavon_core::{Context, LogMessage, WrapOption, WriterOptions};
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Doc, Sink, Tape, doc_to_tape, literal, tape_to_doc};
use weavon_templates::{Context as TemplateContext, Val};

use crate::limit;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Modern,
    Asciidoctor,
    Legacy,
}

pub(super) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    dialect: Dialect,
) -> Result<Text> {
    let depth = context.limits.max_nesting_depth.saturating_add(1);
    if inspect_tree(&doc.blocks, doc.meta.0.values(), depth, |_| {}).is_err() {
        return Err(limit("nesting depth"));
    }
    let mut math = false;
    query_inlines(doc, |inline| math |= matches!(inline, Inline::Math(..)));
    let max = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let new_renderer = || Renderer {
        options,
        dialect,
        context: &*context,
        messages: Vec::new(),
        ids: Default::default(),
        in_list: false,
    };
    let mut renderer = new_renderer();
    let mut sink = Sink::with_stop(renderer.width(), max, context.layout_stop());
    renderer.blocks_into(&doc.blocks, blocks::ListDepth::default(), 0, &mut sink);
    let body = sink.finish();
    crate::check_deadline(context)?;
    let mut body = body.ok_or_else(|| limit("output size"))?;
    if let Some(template) = &options.template {
        let meta_renderer = std::cell::RefCell::new(new_renderer());
        let mut variables = TemplateContext::from_meta(
            &doc.meta,
            &mut |blocks| {
                let mut rec = Sink::recorder();
                meta_renderer.write_ref().blocks_into(
                    blocks,
                    blocks::ListDepth::default(),
                    0,
                    &mut rec,
                );
                tape_to_doc(&rec.into_tape()).into()
            },
            &mut |inlines| {
                let mut rec = Sink::recorder();
                meta_renderer
                    .read_ref()
                    .inlines_into(inlines, false, false, &mut rec);
                tape_to_doc(&rec.into_tape()).into()
            },
        );
        renderer
            .messages
            .extend(meta_renderer.into_inner().messages);
        variables.0.extend(options.variables.0.clone());
        let titled = variables.get("title").is_some()
            || variables.get("author").is_some()
            || variables.get("date").is_some();
        for (key, value) in [
            ("titleblock", titled),
            ("toc", options.table_of_contents),
            ("math", math && dialect != Dialect::Legacy),
        ] {
            if value {
                variables.insert(key, Val::Bool(true));
            }
        }
        variables.insert("body", literal(body));
        body = context.render_template(template, &variables, None)?;
    } else {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        if body.len() > max {
            return Err(limit("output size"));
        }
    }
    for message in renderer.messages {
        context.report(message);
    }
    Ok(body.into())
}

struct Renderer<'a> {
    options: &'a WriterOptions,
    dialect: Dialect,
    context: &'a Context,
    messages: Vec<LogMessage>,
    ids: weavon_core::shared::IdentifierSet,
    in_list: bool,
}

impl Renderer<'_> {
    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto && self.options.columns > 0)
            .then_some(self.options.columns as usize)
    }
}

#[inline(never)]
pub(super) fn append_doc(out: &mut Sink, doc: &Doc) {
    if !doc.is_empty()
        && let Some(tape) = doc_to_tape(doc)
    {
        out.append(&tape);
    }
}

#[inline(never)]
pub(super) fn append_chomped(out: &mut Sink, tape: Tape) {
    if !tape.is_empty() {
        let doc = weavon_layout::chomp(tape_to_doc(&tape));
        append_doc(out, &doc);
    }
    out.recycle(tape);
}

#[inline(never)]
pub(super) fn append_nowrap(out: &mut Sink, tape: &Tape) {
    tape.for_each_event(|ev| match ev {
        TapeEvent::Text(text, width) => out.text_sized(text, width.max(0) as usize),
        TapeEvent::Space => out.text_sized(" ", 1),
        TapeEvent::Cr => out.cr(),
        TapeEvent::NewLine => out.newline(),
        TapeEvent::Blank(n) => out.blanklines(n),
        TapeEvent::Prefix(prefix) => out.open_prefix(prefix),
        TapeEvent::Flush => out.open_flush(),
        TapeEvent::AfterBreak(text) => out.after_break(text),
        TapeEvent::Close => out.close(),
    });
}
