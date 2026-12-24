use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::EditExt as _;

mod blocks;
mod inlines;
mod lists;
mod tables;
mod vimdoc;

use std::cell::RefCell;
use std::collections::HashMap;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Pandoc, Text};
use weavon_core::shared::meta_context;
use weavon_core::{Context, WrapOption, WriterOptions};
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Doc, Mark, Sink, Tape, literal, tape_to_doc};
use weavon_templates::{Template, Val};

use crate::{Format, document_budget, output_limit};
use blocks::{textile_native_code, textile_note_spacing};
use vimdoc::vim_variables;

pub(crate) fn write(
    format: Format,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<weavon_ast::Text> {
    let budget = document_budget(doc, context)?;
    let columns = usize::try_from(options.columns).unwrap_or(1).max(1);
    if columns > budget.max(1) && matches!(format, Format::Vimdoc | Format::Haddock) {
        return Err(crate::BoxError::from(output_limit()));
    }
    let vars = if options.template.is_some() {
        let max_depth = context.limits.max_nesting_depth;
        let shared = RefCell::new(&mut *context);
        Some(meta_context::meta_to_context(
            &doc.meta,
            &options.variables,
            max_depth,
            &mut |blocks| {
                let mut out = Sink::recorder();
                State::new(format, options, &mut shared.write_ref(), columns, budget)
                    .blocks(blocks, &mut out)?;
                Ok(tape_to_doc(&out.into_tape()))
            },
            &mut |xs| {
                let mut out = Sink::recorder();
                State::new(format, options, &mut shared.write_ref(), columns, budget)
                    .inlines(xs, &mut out)?;
                Ok(tape_to_doc(&out.into_tape()))
            },
        )?)
    } else {
        None
    };
    let mut state = State::new(format, options, context, columns, budget);
    if format == Format::Vimdoc
        && let Some(prefix) = doc
            .meta
            .get("vimdoc-prefix")
            .map(weavon_core::shared::stringify_meta)
        && !prefix.is_empty()
    {
        state.vim_prefix = weavon_data::concat2(&prefix, "-");
    }
    // Pandoc keeps the empty `>` lines that end a Haddock code block.
    let chomped = !matches!(format, Format::Textile | Format::T2t | Format::Haddock);
    let wrap = options.wrap_text == WrapOption::WrapAuto
        && !matches!(format, Format::Textile | Format::T2t);
    let width = wrap.then_some(columns);
    // The writer removes the final line breaks, so they can go above the budget
    // by `FINAL_BREAKS`.
    let limit = budget.saturating_add(if chomped { FINAL_BREAKS } else { 0 });
    let bare_table = format == Format::Vimdoc && has_bare_table(doc);
    let mut out = if bare_table {
        Sink::recorder()
    } else {
        Sink::new(width, limit)
    };
    state.blocks(&doc.blocks, &mut out)?;
    state.footnotes(doc.blocks.last(), &mut out)?;
    let (body, keeps_breaks) = if bare_table {
        let tape = out.into_tape();
        (
            tape.render_limited_until(width, limit, None),
            ends_with_bare_table(&tape),
        )
    } else {
        (out.finish(), false)
    };
    let mut body = body.ok_or_else(output_limit)?;
    if chomped && !keeps_breaks {
        body.truncate_at(body.trim_end_matches('\n').len());
    }
    if body.len() > budget {
        return Err(crate::BoxError::from(output_limit()));
    }
    let textile_code_end = format == Format::Textile
        && matches!(doc.blocks.last(), Some(Block::CodeBlock(b)) if textile_native_code(&b.1));
    if format == Format::Haddock
        || !chomped
            && state.notes.is_empty()
            && (textile_code_end || matches!(doc.blocks.last(), Some(Block::Plain(_))))
    {
        body.truncate_at(body.trim_end_matches('\n').len());
    }
    let trailing_lines = match format {
        Format::T2t if matches!(doc.blocks.last(), Some(Block::Figure(b)) if !b.1.long.is_empty()) => {
            2
        }
        Format::T2t
            if matches!(doc.blocks.last(), Some(Block::Div(b))
            if !body.is_empty() && !matches!(b.1.last(), Some(Block::Plain(_)))) =>
        {
            2
        }
        Format::T2t if options.template.is_none() && body.ends_with('\n') => 1,
        Format::Textile => {
            if state.notes.is_empty()
                && let Some(Block::CodeBlock(b)) = doc.blocks.last()
                && textile_native_code(&b.1)
            {
                let (_, code) = &**b;
                1 + usize::from(code.ends_with('\n')) + usize::from(options.template.is_none())
            } else if state.notes.is_empty()
                && matches!(
                    doc.blocks.last(),
                    Some(Block::BlockQuote(quote))
                        if matches!(quote.as_slice(), [Block::Para(_)] | [Block::Plain(_)])
                )
            {
                2 + usize::from(options.template.is_none())
            } else if state.notes.is_empty() && options.template.is_none() && body.ends_with('\n') {
                1
            } else {
                state.notes.last().map_or(0, |note| {
                    textile_note_spacing(note.blocks.last(), note.compact)
                        + usize::from(options.template.is_none())
                })
            }
        }
        _ => 0,
    };
    if body.len().saturating_add(trailing_lines) > budget {
        return Err(crate::BoxError::from(output_limit()));
    }
    body.extend(std::iter::repeat_n('\n', trailing_lines));

    let (Some(template), Some(mut vars)) = (&options.template, vars) else {
        if !matches!(format, Format::Opml) && !body.is_empty() && !body.ends_with('\n') {
            if body.len().saturating_add(1) > budget {
                return Err(crate::BoxError::from(output_limit()));
            }
            body.push('\n');
        }
        return Ok(weavon_core::shared::text_owned(body));
    };
    if format == Format::Vimdoc {
        vim_variables(doc, &mut vars, &mut state)?;
    }
    if format == Format::T2t && options.table_of_contents {
        vars.insert("toc", Val::Bool(true));
    }
    let body_is_empty = body.is_empty();
    let mut text = render_template(state.context, template, &mut vars, body, budget)?
        .ok_or_else(output_limit)?;
    if format == Format::Vimdoc
        && weavon_data::default_template("vimdoc").is_some_and(|source| source == template.source())
    {
        if let Some(Val::Simple(toc)) = vars.get("toc") {
            let toc = render_unwrapped(toc, budget)?;
            let offset = text.find(&toc).map(|start| start + toc.len());
            if let Some(offset) = offset
                && weavon_core::shared::str_from(&text, offset).starts_with("\n\n\n")
                && weavon_core::shared::str_from(&text, offset + 3).starts_with(['=', '-'])
            {
                text.remove_at(offset);
            }
        } else if body_is_empty && let Some(offset) = text.rfind("\n\n\n\n\n vim:tw=") {
            text.replace_range(offset..offset + 3, "");
        }
    }
    Ok(weavon_core::shared::text_owned(text))
}

/// Renders the template with `body` as the value of `body`. When it can, it
/// evaluates the template around the body, so that the body needs no layout.
/// Returns `None` when the output does not fit in the budget.
pub(crate) fn render_template(
    context: &Context,
    template: &Template,
    vars: &mut weavon_templates::Context,
    mut body: String,
    budget: usize,
) -> Result<Option<String>> {
    vars.0.remove("body");
    // The largest charge of the body against the work budget. Each line has a
    // text node and a line break node.
    let lines = body.bytes().filter(|&byte| byte == b'\n').count() + 2;
    let charge = body.capacity() + 2 * size_of::<Doc>() * lines;
    // The value of a template variable loses its final line break.
    let value = body.strip_suffix('\n').unwrap_or(&body);
    // Other line breaks at the edges join with the line breaks of the template.
    if !value.is_empty()
        && !value.starts_with('\n')
        && !value.ends_with('\n')
        && let Some(work) = budget.checked_sub(charge)
        && let Some((before, after)) =
            template.render_around_until(vars, "body", work, || context.check_deadline().is_err())
    {
        // One letter has the place of the body in the layout of each part.
        let before = (before + literal("x")).render_limited(budget);
        let after = (literal("x") + after).render_limited(budget);
        let (Some(before), Some(after)) = (before, after) else {
            return Ok(None);
        };
        let text = weavon_data::concat3(
            before.strip_suffix('x').unwrap_or(&before),
            value,
            after.strip_prefix('x').unwrap_or(&after),
        );
        return Ok((text.len() <= budget).then_some(text));
    }
    // The template charges the capacity of the text against the budget.
    body.shrink_to_fit();
    vars.insert("body", Val::text(body));
    Ok(context.render_template_limited(template, vars, None, budget, budget)?)
}

/// Whether a list item holds a table without rows. Vimdoc keeps the line
/// breaks before such a table, also at the end of the document.
fn has_bare_table(doc: &Pandoc) -> bool {
    let mut found = false;
    weavon_ast::walk::query_blocks(&doc.blocks, |block| {
        let items = match block {
            Block::BulletList(items) => items,
            Block::OrderedList(b) => &b.1,
            _ => return,
        };
        found |= items.iter().flatten().any(|block| {
            matches!(block, Block::Table(table) if table.col_specs.is_empty()
                || table.head.rows.is_empty()
                    && table.foot.rows.is_empty()
                    && table.bodies.iter().all(|body| body.head.is_empty() && body.body.is_empty()))
        });
    });
    found
}

/// Whether the last content of the tape is a table without rows.
fn ends_with_bare_table(tape: &Tape) -> bool {
    let mut bare = false;
    tape.for_each_event(|event| match event {
        TapeEvent::Flush => bare = true,
        TapeEvent::Text(..) => bare = false,
        _ => {}
    });
    bare
}

/// Writes a table without rows below an empty line. The empty region makes the
/// layout keep that line, and [`ends_with_bare_table`] finds the region.
fn bare_table(out: &mut Sink) {
    out.blankline();
    out.open_flush();
    out.cr();
    out.close();
}

/// The bytes above the budget that final line breaks can use before the writer
/// removes them.
const FINAL_BREAKS: usize = 1 << 16;

#[derive(Clone, Copy)]
enum Gap {
    None,
    Line,
    Blank(usize),
}

impl Gap {
    /// The gap after the content since `start`. A `loose` gap has an empty line.
    fn after(start: Mark, loose: bool, out: &Sink) -> Self {
        if !out.wrote_since(start) {
            Gap::None
        } else if loose {
            Gap::Blank(1)
        } else {
            Gap::Line
        }
    }

    fn write(self, out: &mut Sink) {
        match self {
            Gap::None => {}
            Gap::Line => out.cr(),
            Gap::Blank(lines) => out.blanklines(lines),
        }
    }
}

type Part<'w, 'a, 'd> = &'w mut dyn FnMut(&mut State<'a, 'd>, &mut Sink) -> Result<()>;

struct State<'a, 'd> {
    format: Format,
    options: &'a WriterOptions,
    context: &'a mut Context,
    columns: usize,
    budget: usize,
    generated: usize,
    notes: Vec<Note<'d>>,
    list: Vec<&'static str>,
    vim_prefix: String,
    textile_definition: bool,
    in_inline: bool,
    /// Whether a space cannot become a line break.
    nowrap: bool,
    muse_single_line: bool,
    /// Whether Muse inlines are written in a line block, whose `>` mark
    /// already keeps a line from reading as a list marker or a rule.
    muse_line_block: bool,
    muse_maths: HashMap<*const Text, String>,
}

#[derive(Clone, Copy)]
struct Note<'d> {
    blocks: &'d [Block],
    compact: bool,
}

impl<'a, 'd> State<'a, 'd> {
    fn new(
        format: Format,
        options: &'a WriterOptions,
        context: &'a mut Context,
        columns: usize,
        budget: usize,
    ) -> Self {
        Self {
            format,
            options,
            context,
            columns,
            budget,
            generated: 0,
            notes: Vec::new(),
            list: Vec::new(),
            vim_prefix: String::new(),
            textile_definition: false,
            in_inline: false,
            nowrap: false,
            muse_single_line: false,
            muse_line_block: false,
            muse_maths: HashMap::new(),
        }
    }

    fn charge_generated(&mut self, bytes: usize) -> Result<()> {
        self.generated = self.generated.saturating_add(bytes);
        if self.generated > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        Ok(())
    }

    /// Returns the text of a part without line wrapping.
    fn rendered(&mut self, limit: usize, write: Part<'_, 'a, 'd>) -> Result<String> {
        let mut out = Sink::new(None, limit);
        let nowrap = std::mem::take(&mut self.nowrap);
        write(self, &mut out)?;
        self.nowrap = nowrap;
        out.finish().ok_or_else(|| output_limit().into())
    }

    fn render_tape(&self, tape: &Tape, limit: usize) -> Result<String> {
        tape.render_limited_until(None, limit, None)
            .ok_or_else(|| output_limit().into())
    }

    /// Writes a part with an indent below the content above it. An empty part
    /// writes no gap. Returns whether the part has content.
    ///
    /// `certain` tells that the part has content, so it needs no copy.
    fn below(
        &mut self,
        out: &mut Sink,
        gap: Gap,
        indent: Option<usize>,
        certain: bool,
        write: Part<'_, 'a, 'd>,
    ) -> Result<bool> {
        if certain {
            gap.write(out);
            if let Some(indent) = indent {
                out.open_nest(indent);
            }
            let start = out.mark();
            write(self, out)?;
            debug_assert!(out.wrote_since(start));
            if indent.is_some() {
                out.close();
            }
            return Ok(true);
        }
        out.begin();
        write(self, out)?;
        let part = out.end();
        let content = !part.is_empty();
        if content {
            gap.write(out);
            if let Some(indent) = indent {
                out.open_nest(indent);
            }
            out.append(&part);
            if indent.is_some() {
                out.close();
            }
        }
        out.recycle(part);
        Ok(content)
    }
}

fn render_unwrapped(doc: &Doc, limit: usize) -> Result<String> {
    (doc.render_limited(limit).ok_or_else(output_limit)).map_err(Into::into)
}

fn textile_attributes(attr: &Attr) -> String {
    let mut text = String::new();
    if !attr.classes.is_empty() || !attr.id.is_empty() {
        text.push('(');
        text.push_str(&attr.classes.join(" "));
        if !attr.id.is_empty() {
            text.push('#');
            text.push_str(&attr.id);
        }
        text.push(')');
    }
    if let Some(style) = attr.get("style") {
        text.push_str(&weavon_data::concat3("{", style, "}"));
    }
    if let Some(lang) = attr.get("lang") {
        text.push_str(&weavon_data::concat3("[", lang, "]"));
    }
    text
}

fn html_attribute(text: &mut String, name: &str, value: &str) {
    if !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":_-".contains(&c))
    {
        text.push(' ');
        text.push_str(name);
        text.push_str("=\"");
        text.push_str(&weavon_html::shared::escape_attribute(value, false));
        text.push('"');
    }
}
