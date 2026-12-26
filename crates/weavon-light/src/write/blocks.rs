use crate::CrateResult as Result;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Attr, Block, ColWidth, Inline};
use weavon_core::FormatId;
use weavon_core::WrapOption;
use weavon_core::shared::stringify;
use weavon_layout::Sink;

use super::inlines::EMPTY_VERBATIM;
use super::lists::{complex_list, textile_list_style};
use super::vimdoc::vim_heading_case;
use super::{Gap, Note, State, html_attribute, textile_attributes};
use crate::Format;

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn blocks(&mut self, blocks: &'d [Block], out: &mut Sink) -> Result<()> {
        let start = out.mark();
        let mut previous: Option<&Block> = None;
        let mut skipped_tex = false;
        let mut blocks = blocks.iter().peekable();
        while let Some(block) = blocks.next() {
            let raw = if self.format == Format::T2t
                && let Block::RawBlock(b) = block
                && b.0.as_str() == FormatId::Html
            {
                let (_, text) = &**b;
                let mut raw = text.trim_end_matches('\n').to_owned();
                while let Some(Block::RawBlock(b)) = blocks.peek()
                    && b.0.as_str() == FormatId::Html
                {
                    let (_, extra) = &**b;
                    raw.push('\n');
                    raw.push_str(extra.trim_end_matches('\n'));
                    blocks.next();
                }
                Some(raw)
            } else {
                None
            };
            let part = if raw.is_some() || self.writes(block) {
                None
            } else {
                out.begin();
                self.block(block, out)?;
                let part = out.end();
                if part.is_empty() {
                    out.recycle(part);
                    skipped_tex |= matches!(self.format, Format::Textile | Format::T2t)
                        && matches!(block, Block::RawBlock(b) if b.0.as_str() == FormatId::Latex || b.0.as_str() == "tex");
                    continue;
                }
                Some(part)
            };
            let extra_blank = usize::from(std::mem::take(&mut skipped_tex));
            let plain = match self.format {
                Format::Vimdoc | Format::Muse => previous.is_some_and(ends_plain),
                Format::Haddock => matches!(previous, Some(Block::Plain(_) | Block::RawBlock(..))),
                _ => matches!(previous, Some(Block::Plain(_))),
            };
            // A txt2tags rule stays apart from a plain block above it.
            let t2t_rule = self.format == Format::T2t && matches!(block, Block::HorizontalRule);
            if plain
                && !(self.format == Format::Muse && matches!(block, Block::RawBlock(..)))
                && !t2t_rule
                || (self.format == Format::Vimdoc && matches!(previous, Some(Block::CodeBlock(..))))
                || self.format == Format::Textile
                    && matches!(previous, Some(Block::RawBlock(..)))
                    && matches!(
                        block,
                        Block::RawBlock(..)
                            | Block::Plain(_)
                            | Block::Para(_)
                            | Block::HorizontalRule
                    )
            {
                if out.wrote_since(start) {
                    out.cr();
                }
            } else if out.wrote_since(start) {
                let blanks = match (self.format, previous, block) {
                    (Format::Textile, Some(Block::Para(_)), _) if self.textile_definition => 0,
                    (Format::Textile, Some(Block::CodeBlock(b)), _)
                        if textile_native_code(&b.1) =>
                    {
                        let (_, text) = &**b;
                        2 + usize::from(text.ends_with('\n'))
                    }
                    (Format::Textile, Some(Block::BlockQuote(quote)), _)
                        if matches!(quote.as_slice(), [Block::Para(_)] | [Block::Plain(_)]) =>
                    {
                        3
                    }
                    (Format::T2t, Some(Block::Figure(b)), _) if !b.1.long.is_empty() => 2,
                    (Format::T2t, Some(_), Block::HorizontalRule) if !plain => 2,
                    (Format::T2t, Some(Block::Div(..)), Block::Div(..)) => 3,
                    (Format::T2t, Some(Block::Div(b)), _)
                        if matches!(b.1.as_slice(), [Block::Div(..)]) =>
                    {
                        3
                    }
                    (Format::T2t, Some(Block::Div(b)), _)
                        if b.1
                            .iter()
                            .any(|child| matches!(child, Block::Div(..) | Block::Para(_))) =>
                    {
                        2
                    }
                    // A div that ends in code is followed by two empty lines.
                    (Format::T2t, Some(Block::Div(b)), _)
                        if matches!(b.1.last(), Some(Block::CodeBlock(..))) =>
                    {
                        2
                    }
                    (Format::Muse, Some(Block::Table(table)), _)
                        if table
                            .col_specs
                            .iter()
                            .any(|col| col.width != ColWidth::ColWidthDefault) =>
                    {
                        0
                    }
                    _ => 1,
                };
                out.blanklines(blanks + extra_blank);
            }
            if self.format == Format::Muse && muse_blank_before(block) {
                out.blankline();
            }
            if let Some(raw) = raw {
                out.text_parts(&["\"\"\"\n", &raw, "\n\"\"\""]);
            } else if let Some(part) = part {
                out.append(&part);
                out.recycle(part);
            } else {
                self.block(block, out)?;
            }
            previous = Some(block);
        }
        Ok(())
    }

    /// Whether the block writes content for certain. A block that possibly
    /// writes nothing gives `false`.
    pub(super) fn writes(&self, block: &Block) -> bool {
        use Format::*;
        let f = self.format;
        match block {
            Block::Plain(xs) | Block::Para(xs) => inlines_write(xs) || f == Muse && muse_empty(xs),
            Block::Header(_) => f != Muse,
            Block::HorizontalRule => f != Vimdoc,
            Block::CodeBlock(b) => !b.1.is_empty(),
            Block::BlockQuote(blocks) => {
                matches!(f, Textile | Muse) || blocks.iter().any(|block| self.writes(block))
            }
            Block::Div(b) => f == Textile || b.1.iter().any(|block| self.writes(block)),
            Block::BulletList(items) => !items.is_empty(),
            Block::OrderedList(b) => !b.1.is_empty(),
            Block::DefinitionList(items) => {
                f == Textile
                    || items
                        .first()
                        .is_some_and(|(term, _)| f != Vimdoc || inlines_write(term))
            }
            Block::Figure(b) => f == Textile || b.2.iter().any(|block| self.writes(block)),
            Block::LineBlock(lines) => match f {
                Muse => !lines.is_empty(),
                _ => lines.iter().any(|xs| inlines_write(xs)),
            },
            Block::RawBlock(_) => f == Muse,
            Block::Table(_) => false,
        }
    }

    pub(super) fn block(&mut self, b: &'d Block, out: &mut Sink) -> Result<()> {
        use Format::*;
        let f = self.format;
        if matches!(b, Block::HorizontalRule) && matches!(f, Vimdoc | Haddock) {
            self.charge_generated(self.columns)?;
        }
        match b {
            Block::Para(xs) if f == Textile && self.textile_definition => {
                out.text("<p>");
                self.inlines(xs, out)?;
                out.text("</p>");
            }
            Block::Plain(xs) | Block::Para(xs) if f == Muse && muse_empty(xs) => {
                out.text(EMPTY_VERBATIM);
            }
            Block::Plain(xs) | Block::Para(xs) => self.inlines(xs, out)?,
            Block::Header(b) => {
                let (level, attr, xs) = &**b;
                self.header(*level, attr, xs, out)?;
            }
            Block::HorizontalRule => match f {
                Textile => out.text("<hr />"),
                Muse => out.text("----"),
                T2t => out.text("--------------------"),
                Haddock => {
                    // Pandoc puts a blank line before a Haddock rule.
                    out.blankline();
                    out.text(&"_".repeat(self.columns));
                }
                Vimdoc => out.text(&self.vim_rule()),
                Opml => {}
            },
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                self.code_block(attr, code, out);
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                raw_block(f, format.as_str(), text, out);
            }
            Block::LineBlock(lines) => self.line_block(lines, out)?,
            Block::BlockQuote(blocks) => match f {
                Textile if matches!(blocks.as_slice(), [Block::Para(_)] | [Block::Plain(_)]) => {
                    out.text("bq. ");
                    self.blocks(blocks, out)?;
                }
                Textile => {
                    let close = if matches!(blocks.last(), Some(Block::BlockQuote(quote)) if matches!(quote.as_slice(), [Block::Para(_)] | [Block::Plain(_)]))
                    {
                        3
                    } else {
                        1
                    };
                    out.text("<blockquote>");
                    self.blocks_below(blocks, Gap::Blank(1), None, out)?;
                    out.blanklines(close);
                    out.text("</blockquote>");
                }
                Muse => {
                    out.text("<quote>");
                    self.blocks_below(blocks, Gap::Line, None, out)?;
                    out.cr();
                    out.text("</quote>");
                }
                Vimdoc => {
                    out.open_nest(2);
                    self.blocks(blocks, out)?;
                    out.close();
                    self.charge_generated(2)?;
                }
                _ => self.blocks(blocks, out)?,
            },
            Block::OrderedList(bx)
                if f == Textile
                    && (self.textile_definition
                        || complex_list(&bx.1)
                        || !textile_list_style(bx.0)) =>
            {
                self.html_list(b, out)?;
            }
            Block::BulletList(items) if f == Textile && complex_list(items) => {
                self.html_list(b, out)?;
            }
            Block::BulletList(items) => self.list(items, None, out)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr), out)?;
            }
            Block::DefinitionList(items) => self.definitions(items, out)?,
            Block::Table(table) => self.table(table, out)?,
            Block::Figure(bx) if f == Textile => {
                let (_, caption, contents) = &**bx;
                let html = self.html(b)?;
                out.text(html.lines().next().unwrap_or("<figure>"));
                if !caption.long.is_empty() {
                    out.blankline();
                    out.text("<figcaption>");
                    out.text("\n\n");
                    self.blocks(&caption.long, out)?;
                    out.text("\n\n");
                    out.text("</figcaption>");
                }
                self.blocks_below(contents, Gap::Blank(1), None, out)?;
                out.blanklines(if matches!(contents.last(), Some(Block::Plain(_))) {
                    1
                } else {
                    2
                });
                out.text("</figure>");
            }
            Block::Figure(b) if matches!(f, Haddock | Muse | T2t) => {
                let (_, caption, blocks) = &**b;
                let start = out.mark();
                self.blocks(blocks, out)?;
                let gap = Gap::after(start, false, out);
                self.blocks_below(&caption.long, gap, None, out)?;
            }
            Block::Div(b) if f == Textile => {
                let (attr, blocks) = &**b;
                let mut opening = String::from("<div");
                if !attr.id.is_empty() {
                    html_attribute(&mut opening, "id", &attr.id);
                }
                if !attr.classes.is_empty() {
                    html_attribute(&mut opening, "class", &attr.classes.join(" "));
                }
                for (name, value) in &attr.attributes {
                    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> applies the HTML5 writer rule: other names get a `data-` prefix.
                    if weavon_html::shared::is_html5_attribute(name) {
                        html_attribute(&mut opening, name, value);
                    } else {
                        html_attribute(&mut opening, &weavon_data::concat2("data-", name), value);
                    }
                }
                opening.push('>');
                out.text(&opening);
                self.blocks_below(blocks, Gap::Blank(1), None, out)?;
                out.blanklines(if matches!(blocks.as_slice(), [Block::Plain(_)]) {
                    1
                } else {
                    2
                });
                out.text("</div>");
            }
            Block::Figure(b) => self.blocks(&b.2, out)?,
            Block::Div(b) => self.blocks(&b.1, out)?,
        }
        Ok(())
    }

    pub(super) fn blocks_below(
        &mut self,
        blocks: &'d [Block],
        gap: Gap,
        indent: Option<usize>,
        out: &mut Sink,
    ) -> Result<bool> {
        let certain = blocks.iter().any(|block| self.writes(block));
        self.below(out, gap, indent, certain, &mut |state, out| {
            state.blocks(blocks, out)
        })
    }

    fn line_block(&mut self, lines: &'d [Vec<Inline>], out: &mut Sink) -> Result<()> {
        use Format::*;
        let f = self.format;
        let single_line = self.muse_single_line;
        let line_block = self.muse_line_block;
        if f == Muse {
            self.muse_single_line = true;
            self.muse_line_block = true;
        }
        let nowrap = self.nowrap;
        self.nowrap |= f == Muse;
        let start = out.mark();
        for (index, xs) in lines.iter().enumerate() {
            match f {
                Muse => {
                    if index > 0 {
                        out.cr();
                    }
                    out.text("> ");
                    if muse_empty(xs) {
                        out.text(EMPTY_VERBATIM);
                    } else {
                        self.inlines(xs, out)?;
                    }
                }
                Textile | T2t => {
                    if index > 0 {
                        out.text(if f == T2t { "\\\\\n" } else { "\n" });
                    }
                    self.inlines(xs, out)?;
                }
                _ => {
                    let gap = Gap::after(start, false, out);
                    self.below(out, gap, None, inlines_write(xs), &mut |state, out| {
                        state.inlines(xs, out)
                    })?;
                }
            }
        }
        self.nowrap = nowrap;
        self.muse_single_line = single_line;
        self.muse_line_block = line_block;
        Ok(())
    }

    fn header(&mut self, level: i64, attr: &Attr, xs: &'d [Inline], out: &mut Sink) -> Result<()> {
        let clamped_level = usize::try_from(level.clamp(1, 6)).unwrap_or(1);
        let markers = usize::try_from(level.max(0)).unwrap_or(usize::MAX);
        if matches!(self.format, Format::Haddock | Format::Muse) {
            self.charge_generated(markers)?;
        } else if self.format == Format::T2t {
            self.charge_generated(markers.saturating_mul(2))?;
        }
        let muse = self.format == Format::Muse;
        let prev = std::mem::replace(&mut self.muse_single_line, muse);
        let mut title = self.rendered(self.budget, &mut |state, out| {
            state.nowrap = matches!(state.format, Format::Haddock | Format::Muse);
            if muse && muse_empty(xs) {
                out.text(EMPTY_VERBATIM);
                return Ok(());
            }
            state.inlines(xs, out)
        })?;
        self.muse_single_line = prev;
        if self.format == Format::Haddock {
            if matches!(xs.first(), Some(Inline::LineBreak)) {
                title.insert(0, '\n');
            }
            title.truncate_at(title.trim_end_matches('\n').len());
        }
        let id = &attr.id;
        let text = match self.format {
            Format::Textile => weavon_data::concat5(
                "h",
                &weavon_data::i64_str(level),
                &textile_attributes(attr),
                ". ",
                &title,
            ),
            Format::Muse => {
                let default = weavon_core::shared::auto_identifier(xs, self.options.extensions);
                // Muse reads header marks only at the start of a line, so inside
                // a list item or definition the title is written as plain text.
                let mut title = if self.list.is_empty() {
                    weavon_data::concat3(&("*".repeat(markers)), " ", &title)
                } else {
                    title
                };
                if !id.is_empty() && *id != default {
                    title.insert_str(0, &weavon_data::concat3("#", id, "\n"));
                }
                title
            }
            Format::T2t => {
                let markers = "=".repeat(markers);
                // Doubled markup characters in each piece of the title read
                // as text.
                let mut xs = xs.to_vec();
                weavon_ast::walk::walk_inlines_mut(&mut xs, |inline| {
                    let text = match inline {
                        Inline::Str(text) | Inline::Math(_, text) => text,
                        Inline::Code(b) => &mut b.1,
                        _ => return,
                    };
                    if let std::borrow::Cow::Owned(escaped) = super::inlines::t2t_escape(text) {
                        *text = weavon_core::shared::text_owned(escaped);
                    }
                });
                weavon_data::concat5(&markers, " ", &stringify(&xs), " ", &markers)
            }
            Format::Haddock => {
                let mut title = weavon_data::concat3(&("=".repeat(markers)), " ", &title);
                if !id.is_empty() {
                    title.push_str(&weavon_data::concat3("\n#", id, "#"));
                }
                title
            }
            Format::Vimdoc => {
                self.charge_generated(self.columns.saturating_mul(2))?;
                // A header below level one gets no rule, like a deep header.
                let level = if level < 1 { 0 } else { clamped_level };
                let title = if level == 3 {
                    self.rendered(self.budget, &mut |state, out| {
                        for x in xs {
                            if matches!(x, Inline::Space | Inline::SoftBreak | Inline::LineBreak) {
                                state.inline(x, out)?;
                                continue;
                            }
                            let part = state
                                .rendered(state.budget, &mut |state, out| state.inline(x, out))?;
                            if let Inline::Link(b) = x {
                                let (_, label, target) = &**b;
                                let label = state.rendered(state.budget, &mut |state, out| {
                                    state.inlines(label, out)
                                })?;
                                out.text_parts(&[&vim_heading_case(&label), " ", &target.url]);
                            } else {
                                out.text(&vim_heading_case(&part));
                            }
                        }
                        Ok(())
                    })?
                } else {
                    title
                };
                // Only an explicit id becomes a tag. Without one, the title is
                // padded to the width a tag would end at.
                let body = if id.is_empty() {
                    let gap = (self.columns + 2).saturating_sub(title.chars().count());
                    weavon_data::concat2(&title, &" ".repeat(gap.max(1)))
                } else {
                    self.vim_tag(&title, id, false)
                };
                match level {
                    1 => weavon_data::concat3(&("=".repeat(self.columns)), "\n", &body),
                    2 => weavon_data::concat3(&("-".repeat(self.columns)), "\n", &body),
                    _ => body,
                }
            }
            Format::Opml => title,
        };
        // A Vimdoc header always has an empty line above it, even after a
        // plain block.
        if self.format == Format::Vimdoc {
            out.blankline();
        }
        out.text(&text);
        Ok(())
    }

    pub(super) fn code_block(&self, attr: &Attr, code: &str, out: &mut Sink) {
        let lang = attr.classes.first().map_or("", weavon_ast::Text::as_str);
        match self.format {
            Format::Textile if !textile_native_code(code) => {
                out.text("<pre");
                if !lang.is_empty() {
                    let classes =
                        weavon_html::shared::escape_attribute(&attr.classes.join(" "), false);
                    out.text_parts(&[" class=\"", &classes, "\""]);
                }
                let body = weavon_html::shared::escape_attribute(code, false);
                out.text_parts(&[">\n", &body, "\n</pre>"]);
            }
            Format::Textile => {
                out.text("bc");
                if !lang.is_empty() {
                    out.text_parts(&["(", &attr.classes.join(" "), ")"]);
                }
                out.text_parts(&[". ", code]);
            }
            Format::Muse | Format::T2t => {
                let muse = self.format == Format::Muse;
                out.text(if muse { "<example>\n" } else { "```\n" });
                out.text(code);
                if !(code.ends_with('\n') || code.is_empty() && muse) {
                    out.newline();
                }
                out.text(if muse { "</example>" } else { "```" });
            }
            Format::Haddock => {
                out.open_prefix("> ");
                out.text(code);
                out.close();
            }
            Format::Vimdoc => {
                // One final line break belongs to the code, not to the block.
                let code = code.strip_suffix('\n').unwrap_or(code);
                out.text_parts(&[">", lang, "\n", &indent_text(code, 4)]);
                out.cr();
                out.open_flush();
                out.text("<");
                out.close();
            }
            Format::Opml => out.text(code),
        }
    }

    pub(super) fn footnotes(&mut self, last_block: Option<&Block>, out: &mut Sink) -> Result<()> {
        if self.notes.is_empty() {
            return Ok(());
        }
        match self.format {
            Format::Textile => {}
            Format::Haddock => {
                out.blankline();
                out.text("#notes#");
                out.blankline();
            }
            Format::Vimdoc => {
                out.blankline();
                let start = out.mark();
                out.text(&self.vim_rule());
                if out.wrote_since(start) {
                    out.blankline();
                }
            }
            _ => out.blankline(),
        }
        let mut index = 0;
        let mut textile_spacing = textile_note_spacing(last_block, false);
        while let Some(&note) = self.notes.get(index) {
            if self.format == Format::Textile {
                out.blanklines(textile_spacing);
                textile_spacing = textile_note_spacing(note.blocks.last(), note.compact);
            } else if index > 0 {
                out.blankline();
            }
            index += 1;
            let number = weavon_data::usize_str(index);
            match self.format {
                Format::Textile => {
                    out.text_parts(&["fn", &number, ". "]);
                    self.note_body(note, out)?;
                }
                Format::Muse => {
                    let indent = number.len() + 3;
                    self.charge_generated(indent)?;
                    out.text_parts(&["[", &number, "] "]);
                    out.open_nest(indent);
                    // Like a definition, a Muse note body is nested.
                    self.list.push("");
                    self.note_body(note, out)?;
                    self.list.pop();
                    out.close();
                }
                Format::Haddock => {
                    self.charge_generated(4)?;
                    out.text_parts(&[&number, ".  "]);
                    out.open_nest(4);
                    self.note_body(note, out)?;
                    out.close();
                }
                Format::Vimdoc => {
                    self.charge_generated(self.columns)?;
                    out.text(&self.vim_tag("", &weavon_data::concat2("footnote", &number), false));
                    self.blocks_below(note.blocks, Gap::Line, None, out)?;
                }
                _ => self.note_body(note, out)?,
            }
        }
        Ok(())
    }

    fn note_body(&mut self, note: Note<'d>, out: &mut Sink) -> Result<()> {
        if !note.compact {
            return self.blocks(note.blocks, out);
        }
        let start = out.mark();
        for block in note.blocks {
            let gap = Gap::after(start, false, out);
            let certain = self.writes(block);
            self.below(out, gap, None, certain, &mut |state, out| {
                state.block(block, out)
            })?;
        }
        Ok(())
    }

    pub(super) fn html(&mut self, block: &Block) -> Result<String> {
        let mut options = self.options.clone();
        options.template = None;
        options.wrap_text = WrapOption::WrapNone;
        let html = weavon_html::render_blocks(std::slice::from_ref(block), &options, self.context)?;
        self.rendered(self.budget, &mut |_, out| {
            out.text(&html);
            Ok(())
        })
    }
}

pub(super) fn textile_note_spacing(last: Option<&Block>, compact: bool) -> usize {
    match last {
        Some(Block::Plain(_)) => 1,
        Some(Block::Para(_)) if compact => 1,
        Some(Block::CodeBlock(b)) if !b.1.contains("\n\n") => 3,
        Some(Block::BlockQuote(quote))
            if matches!(quote.as_slice(), [Block::Plain(_)] | [Block::Para(_)]) =>
        {
            4
        }
        _ => 2,
    }
}

fn raw_block(f: Format, format: &str, text: &str, out: &mut Sink) {
    if f == Format::Muse {
        out.text_parts(&["<literal style=\"", format, "\">\n", text]);
        if !(text.is_empty() || text.ends_with('\n')) {
            out.newline();
        }
        out.text("</literal>");
    } else if f == Format::T2t && format.eq_ignore_ascii_case(FormatId::Html.as_str()) {
        // Lists and definitions write their blocks one at a time, so a raw
        // HTML block there is tagged here, with its text as is.
        out.text_parts(&["\"\"\"\n", text, "\n\"\"\""]);
    } else if format == FormatId::Html && f == Format::Textile || Format::get(format) == Some(f) {
        out.text(text);
    }
}

/// Whether the inlines write content for certain.
fn inlines_write(xs: &[Inline]) -> bool {
    xs.iter().any(|x| match x {
        Inline::Str(text) => !text.is_empty(),
        Inline::Space
        | Inline::SoftBreak
        | Inline::Quoted(..)
        | Inline::Code(_)
        | Inline::Note(_) => true,
        Inline::Emph(xs)
        | Inline::Strong(xs)
        | Inline::Underline(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs) => inlines_write(xs),
        Inline::Link(b) => !b.2.url.is_empty() && inlines_write(&b.1),
        _ => false,
    })
}

/// Tells whether Muse inlines write nothing, so Pandoc marks the line with an
/// empty `<verbatim>` tag.
fn muse_empty(xs: &[Inline]) -> bool {
    xs.iter()
        .all(|x| matches!(x, Inline::Str(text) if text.is_empty()))
}

pub(super) fn textile_native_code(code: &str) -> bool {
    !code.starts_with('\n') && !code.contains("\n\n")
}

pub(super) fn indent_text(text: &str, width: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if !line.is_empty() {
            out.extend(std::iter::repeat_n(' ', width));
            out.push_str(line);
        }
    }
    out
}

pub(super) fn section_number(sections: &[i64]) -> String {
    let mut out = String::new();
    for (index, &n) in sections.iter().enumerate() {
        if index > 0 {
            out.push('.');
        }
        out.push_str(&weavon_data::i64_str(n));
    }
    if sections.len() == 1 {
        out.push('.');
    }
    out
}

/// Tells whether Pandoc puts an empty line before this Muse block even at the
/// start of a list item or a quote.
pub(super) fn muse_blank_before(block: &Block) -> bool {
    matches!(
        block,
        Block::BlockQuote(_) | Block::HorizontalRule | Block::RawBlock(_) | Block::Header(_)
    )
}

/// Tells whether a block ends with a plain block, looking inside divs.
pub(super) fn ends_plain(mut block: &Block) -> bool {
    while let Block::Div(b) = block {
        let (_, blocks) = &**b;
        let Some(last) = blocks.last() else {
            return false;
        };
        block = last;
    }
    matches!(block, Block::Plain(_))
        || matches!(block, Block::Figure(b) if matches!(b.1.long.last(), Some(Block::Plain(_))))
}
