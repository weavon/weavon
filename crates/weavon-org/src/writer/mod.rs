use weavon_ast::slicing::CellExt as _;

mod blocks;
mod inlines;
mod tables;

use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_ast::{Block, Pandoc, Text};
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::{Context, Extension, WrapOption, WriterOptions};
use weavon_layout::{Doc, Parts, Stream, chomp, hang, literal, vsep};
use weavon_templates::Val;

use crate::shared::STACK_LIMIT;

struct Render<'a> {
    options: &'a WriterOptions,
    context: &'a mut Context,
    /// The blocks of each note and their depth.
    notes: Vec<(Vec<Block>, usize)>,
    /// The text of a link keeps each space, also at its ends.
    fixed_spaces: bool,
    /// The last block that has text has no line end.
    ends_open: bool,
    table_cells: usize,
    table_bytes: u64,
}

pub(super) fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
    let mut writer = Render {
        options,
        context,
        notes: Vec::new(),
        fixed_spaces: false,
        ends_open: false,
        table_cells: 0,
        table_bytes: 0,
    };
    let mut fields = if options.template.is_some() {
        let max_depth = writer.context.limits.max_nesting_depth.min(STACK_LIMIT);
        let shared = RefCell::new(&mut writer);
        meta_to_context(
            &doc.meta,
            &options.variables,
            max_depth,
            &mut |blocks| (shared.write_ref().blocks(blocks, 0)).map_err(Into::into),
            &mut |inlines| (shared.write_ref().inlines(inlines, 0)).map_err(Into::into),
        )?
    } else {
        weavon_templates::Context::new()
    };
    let mut org_options = weavon_templates::Context::new();
    if writer.enabled(Extension::SmartQuotes) {
        org_options.insert("'", literal("t"));
    }
    if !writer.enabled(Extension::SpecialStrings) {
        org_options.insert("-", literal("nil"));
    }
    if !org_options.0.is_empty() && fields.get("options").is_none() {
        fields.insert("options", Val::Map(org_options));
    }
    if let Some(template) = &options.template {
        let body = writer.blocks(&doc.blocks, 0)?;
        let notes = writer.notes()?;
        let body = chomp(vsep([body, notes]));
        fields.insert("body", Val::Simple(body));
        (writer
            .context
            .render_template_owned(template, fields, writer.width())
            .map(Text::from))
        .map_err(Into::into)
    } else {
        let mut stream = Stream::new(writer.width()).chomped();
        writer.blocks_into(&doc.blocks, 0, &mut stream)?;
        stream.push_below_blank(writer.notes()?);
        let mut out = stream.finish();
        if !out.is_empty() && !out.ends_with('\n') && !writer.ends_open {
            out.push('\n');
        }
        Ok(weavon_core::shared::text_owned(out))
    }
}

fn too_deep() -> crate::BoxError {
    crate::BoxError::from(crate::parse_err("Org content is nested too deeply."))
}

impl Render<'_> {
    /// Writes the notes in the order of their numbers. A note in a note gets
    /// the next free number.
    fn notes(&mut self) -> Result<Doc> {
        let mut docs = Vec::new();
        while let Some((blocks, depth)) = self.notes.get_mut(docs.len()).map(std::mem::take) {
            let label = weavon_data::wrap_u64("[fn:", docs.len() as u64 + 1, "] ");
            let body = self.blocks(&blocks, depth)?;
            docs.push(hang(label.len(), literal(label), body));
        }
        self.notes.clear();
        Ok(vsep(docs))
    }

    fn depth(&self, depth: usize) -> Result<()> {
        if depth >= self.context.limits.max_nesting_depth.min(STACK_LIMIT) {
            return Err(too_deep());
        }
        Ok(())
    }

    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto)
            .then(|| usize::try_from(self.options.columns).ok())
            .flatten()
    }

    fn enabled(&self, ext: Extension) -> bool {
        self.options.extensions.contains(ext)
    }
}
