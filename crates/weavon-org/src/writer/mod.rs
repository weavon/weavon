use weavon_ast::slicing::CellExt as _;

mod blocks;
mod inlines;
mod out;
mod tables;

use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_ast::{Block, Pandoc, Text};
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::{Context, Extension, WrapOption, WriterOptions};
use weavon_layout::{Sink, literal, tape_to_doc};
use weavon_templates::Val;

use self::out::{Out, Start};
use crate::shared::STACK_LIMIT;

struct Render<'a> {
    options: &'a WriterOptions,
    context: &'a mut Context,
    /// The blocks of each note and their depth.
    notes: Vec<(Vec<Block>, usize)>,
    /// The text of a link keeps each space, also at its ends.
    fixed_spaces: bool,
    /// Each breakable space is a plain space.
    nowrap: bool,
    out: Out,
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
        nowrap: false,
        out: Out::new(Sink::recorder()),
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
            &mut |blocks| {
                let mut writer = shared.write_ref();
                let outer = writer.out.begin();
                writer.blocks(blocks, 0)?;
                Ok(tape_to_doc(&writer.out.end_tape(outer)))
            },
            &mut |inlines| {
                let mut writer = shared.write_ref();
                let outer = writer.out.begin();
                writer.inlines(inlines, 0)?;
                Ok(tape_to_doc(&writer.out.end_tape(outer)))
            },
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
    if options.template.is_none() {
        writer.out = Out::new(Sink::new(writer.width(), usize::MAX));
    }
    let start = writer.out.start();
    writer.blocks(&doc.blocks, 0)?;
    writer.notes(start)?;
    writer.out.chomp(start);
    if let Some(template) = &options.template {
        fields.0.remove("body");
        let body = writer.out.take_tape();
        let text = (writer.context)
            .render_template_body(template, fields, body, writer.width())
            .map_err(crate::BoxError::from)?;
        return Ok(Text::from(writer.out.placed(text)));
    }
    let mut out = writer.out.finish();
    if !out.is_empty() && !out.ends_with('\n') && !writer.ends_open {
        out.push('\n');
    }
    Ok(weavon_core::shared::text_owned(out))
}

fn too_deep() -> crate::BoxError {
    crate::BoxError::from(crate::parse_err("Org content is nested too deeply."))
}

impl Render<'_> {
    /// Writes the notes below the output since `start`, in the order of their
    /// numbers. A note in a note gets the next free number.
    fn notes(&mut self, start: Start) -> Result<()> {
        let mut count = 0;
        while let Some((blocks, depth)) = self.notes.get_mut(count).map(std::mem::take) {
            count += 1;
            if self.out.wrote_since(start) {
                self.out.blankline();
            }
            let label = weavon_data::wrap_u64("[fn:", count as u64, "] ");
            self.out.text(&label);
            self.out.open(label.len());
            self.blocks(&blocks, depth)?;
            self.out.close();
        }
        self.notes.clear();
        Ok(())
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
