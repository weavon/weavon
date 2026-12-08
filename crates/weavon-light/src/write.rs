mod blocks;
mod inlines;
mod tables;
mod vimdoc;

use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Pandoc};
use weavon_core::shared::meta_context;
use weavon_core::{Context, WrapOption, WriterOptions};
use weavon_layout as layout;
use weavon_layout::Doc;
use weavon_templates::Val;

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
                (State::new(format, options, &mut shared.borrow_mut(), columns, budget)
                    .blocks(blocks))
                .map_err(Into::into)
            },
            &mut |xs| {
                (State::new(format, options, &mut shared.borrow_mut(), columns, budget).inlines(xs))
                    .map_err(Into::into)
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
    state.top_level = true;
    let body = state.blocks(&doc.blocks)?;
    let notes = state.footnotes(doc.blocks.last())?;
    let mut body = if matches!(format, Format::Textile | Format::T2t) {
        let mut rendered = state.render_body(&(body + notes))?;
        // The Textile line count below for a `bc.` code block at the end
        // expects a body without a line end, as for a `Plain` at the end.
        let textile_code_end = format == Format::Textile
            && matches!(doc.blocks.last(), Some(Block::CodeBlock(b)) if textile_native_code(&b.1));
        if state.notes.is_empty()
            && (textile_code_end || matches!(doc.blocks.last(), Some(Block::Plain(_))))
        {
            rendered.truncate(rendered.trim_end_matches('\n').len());
        }
        rendered
    } else {
        state.render_body(&layout::chomp(body + notes))?
    };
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
        return Ok(weavon_core::shared::text_owned(body));
    };
    if format == Format::Vimdoc {
        vim_variables(doc, &mut vars, &mut state)?;
    }
    if format == Format::T2t && options.table_of_contents {
        vars.insert("toc", Val::Bool(true));
    }
    let body_is_empty = body.is_empty();
    vars.insert("body", Val::text(body));
    let mut text = template
        .render_limited(&vars, budget, budget)
        .ok_or_else(output_limit)?;
    if format == Format::Vimdoc
        && weavon_data::default_template("vimdoc").is_some_and(|source| source == template.source())
    {
        if let Some(Val::Simple(toc)) = vars.get("toc") {
            let toc = state.render_unwrapped(toc)?;
            let offset = text.find(&toc).map(|start| start + toc.len());
            if let Some(offset) = offset
                && weavon_core::shared::str_from(&text, offset).starts_with("\n\n\n")
                && weavon_core::shared::str_from(&text, offset + 3).starts_with(['=', '-'])
            {
                text.remove(offset);
            }
        } else if body_is_empty && let Some(offset) = text.rfind("\n\n\n\n\n vim:tw=") {
            text.replace_range(offset..offset + 3, "");
        }
    }
    Ok(weavon_core::shared::text_owned(text))
}

struct State<'a, 'd> {
    format: Format,
    options: &'a WriterOptions,
    context: &'a mut Context,
    columns: usize,
    budget: usize,
    generated: usize,
    breaks: usize,
    wrap_prefix_bytes: usize,
    notes: Vec<Note<'d>>,
    list: Vec<&'static str>,
    vim_prefix: String,
    top_level: bool,
    textile_definition: bool,
    in_inline: bool,
    muse_single_line: bool,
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
            breaks: 0,
            wrap_prefix_bytes: 0,
            notes: Vec::new(),
            list: Vec::new(),
            vim_prefix: String::new(),
            top_level: false,
            textile_definition: false,
            in_inline: false,
            muse_single_line: false,
        }
    }

    fn charge_generated(&mut self, bytes: usize) -> Result<()> {
        self.generated = self.generated.saturating_add(bytes);
        if self.generated > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        Ok(())
    }

    fn render_body(&self, doc: &Doc) -> Result<String> {
        if self.options.wrap_text != WrapOption::WrapAuto
            || matches!(self.format, Format::Textile | Format::T2t)
        {
            return self.render_unwrapped(doc);
        }
        // Each breaking space can add one newline and repeat its enclosing prefixes.
        let allowance = self.breaks.saturating_add(self.wrap_prefix_bytes);
        let unwrapped_budget = self
            .budget
            .checked_sub(allowance)
            .ok_or_else(output_limit)?;
        doc.render_limited(unwrapped_budget)
            .ok_or_else(output_limit)?;
        let text = doc.render(Some(self.columns));
        if text.len() > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        Ok(text)
    }

    fn render_unwrapped(&self, doc: &Doc) -> Result<String> {
        (doc.render_limited(self.budget).ok_or_else(output_limit)).map_err(Into::into)
    }

    fn breaking_space(&mut self) -> Doc {
        self.breaks = self.breaks.saturating_add(1);
        layout::space()
    }

    fn charge_indent(&mut self, indent: usize, breaks_before: usize) -> Result<()> {
        self.wrap_prefix_bytes = self
            .wrap_prefix_bytes
            .saturating_add(indent.saturating_mul(self.breaks.saturating_sub(breaks_before)));
        self.charge_generated(indent)
    }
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
