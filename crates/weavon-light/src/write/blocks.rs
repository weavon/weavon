use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, ColWidth, Inline};
use weavon_core::FormatId;
use weavon_core::WrapOption;
use weavon_core::shared::stringify;
use weavon_layout as layout;
use weavon_layout::{Doc, Parts, literal};

use super::lists::{complex_list, textile_list_style};
use super::vimdoc::vim_heading_case;
use super::{State, html_attribute, textile_attributes};
use crate::Format;

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn blocks(&mut self, blocks: &'d [Block]) -> Result<Doc> {
        let mut out = Doc::default();
        self.blocks_into(blocks, &mut out)?;
        Ok(out)
    }

    pub(super) fn blocks_into(&mut self, blocks: &'d [Block], out: &mut impl Parts) -> Result<()> {
        let top_level = std::mem::take(&mut self.top_level);
        let mut previous: Option<&Block> = None;
        let mut skipped_tex = false;
        let mut blocks = blocks.iter().peekable();
        while let Some(block) = blocks.next() {
            let next = if self.format == Format::T2t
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
                literal(weavon_data::concat3("\"\"\"\n", &raw, "\n\"\"\""))
            } else {
                self.block(block)?
            };
            if next.is_empty() {
                skipped_tex |= matches!(self.format, Format::Textile | Format::T2t)
                    && matches!(block, Block::RawBlock(b) if b.0.as_str() == FormatId::Latex || b.0.as_str() == "tex");
                continue;
            }
            let next = if self.format == Format::Muse && muse_blank_before(block) {
                layout::blankline() + next
            } else {
                next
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
                out.push_below(next);
            } else {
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
                    (Format::T2t, Some(Block::CodeBlock(..)), _)
                        if top_level && !matches!(block, Block::Para(_) | Block::CodeBlock(..)) =>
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
                if out.is_empty() {
                    out.push(next);
                } else {
                    out.push(layout::blanklines(blanks + extra_blank) + next);
                }
            }
            previous = Some(block);
        }
        Ok(())
    }

    pub(super) fn block(&mut self, b: &'d Block) -> Result<Doc> {
        use Format::*;
        let f = self.format;
        if matches!(b, Block::HorizontalRule) && matches!(f, Vimdoc | Haddock) {
            self.charge_generated(self.columns)?;
        }
        Ok(match b {
            Block::Para(xs) if f == Textile && self.textile_definition => {
                literal("<p>") + self.inlines(xs)? + literal("</p>")
            }
            Block::Plain(xs) | Block::Para(xs) if f == Muse && muse_empty(xs) => {
                literal("<verbatim></verbatim>")
            }
            Block::Plain(xs) | Block::Para(xs) => self.inlines(xs)?,
            Block::Header(b) => {
                let (level, attr, xs) = &**b;
                self.header(*level, attr, xs)?
            }
            // Pandoc puts a blank line before a Haddock rule.
            Block::HorizontalRule => literal(match f {
                Textile => "<hr />".into(),
                Muse => "----".into(),
                T2t => "--------------------".into(),
                Haddock => return Ok(layout::blankline() + literal("_".repeat(self.columns))),
                Vimdoc => self.vim_rule(),
                Opml => String::new(),
            }),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                self.code_block(attr, code)
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                raw_block(f, format.as_str(), text)
            }
            Block::LineBlock(lines) => {
                if f == Muse {
                    let prev = std::mem::replace(&mut self.muse_single_line, true);
                    let prev_line_block = std::mem::replace(&mut self.muse_line_block, true);
                    let mut docs = Vec::new();
                    for xs in lines {
                        let line = if muse_empty(xs) {
                            literal("<verbatim></verbatim>")
                        } else {
                            self.inlines(xs)?
                        };
                        docs.push(literal("> ") + layout::nowrap(line));
                    }
                    self.muse_single_line = prev;
                    self.muse_line_block = prev_line_block;
                    layout::vcat(docs)
                } else if matches!(f, Textile | T2t) {
                    let sep = if f == T2t { "\\\\\n" } else { "\n" };
                    let mut out = Doc::default();
                    for (index, xs) in lines.iter().enumerate() {
                        if index > 0 {
                            out += literal(sep);
                        }
                        out += self.inlines(xs)?;
                    }
                    out
                } else {
                    let mut docs = Vec::new();
                    for xs in lines {
                        docs.push(self.inlines(xs)?);
                    }
                    layout::vcat(docs)
                }
            }
            Block::BlockQuote(blocks) => {
                let body = self.blocks(blocks)?;
                match f {
                    Textile
                        if matches!(blocks.as_slice(), [Block::Para(_)] | [Block::Plain(_)]) =>
                    {
                        literal("bq. ") + body
                    }
                    Textile => {
                        let close = if matches!(blocks.last(), Some(Block::BlockQuote(quote)) if matches!(quote.as_slice(), [Block::Para(_)] | [Block::Plain(_)]))
                        {
                            3
                        } else {
                            1
                        };
                        literal("<blockquote>").above_blank(body)
                            + layout::blanklines(close)
                            + literal("</blockquote>")
                    }
                    Muse => literal("<quote>").above(body).above(literal("</quote>")),
                    Vimdoc => {
                        self.charge_generated(2)?;
                        layout::nest(2, body)
                    }
                    _ => body,
                }
            }
            Block::OrderedList(bx)
                if f == Textile
                    && (self.textile_definition
                        || complex_list(&bx.1)
                        || !textile_list_style(bx.0)) =>
            {
                self.html_list(b)?
            }
            Block::BulletList(items) if f == Textile && complex_list(items) => self.html_list(b)?,
            Block::BulletList(items) => self.list(items, None)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr))?
            }
            Block::DefinitionList(items) => self.definitions(items)?,
            Block::Table(table) => self.table(table)?,
            Block::Figure(bx) if f == Textile => {
                let (_, caption, contents) = &**bx;
                let doc = self.html(b)?;
                let html = self.render_unwrapped(&doc)?;
                let start = html.lines().next().unwrap_or("<figure>");
                let mut figure = literal(start);
                if !caption.long.is_empty() {
                    figure = figure.above_blank(literal("<figcaption>"))
                        + literal("\n\n")
                        + self.blocks(&caption.long)?
                        + literal("\n\n")
                        + literal("</figcaption>");
                }
                let blanks = if matches!(contents.last(), Some(Block::Plain(_))) {
                    1
                } else {
                    2
                };
                figure.above_blank(self.blocks(contents)?)
                    + layout::blanklines(blanks)
                    + literal("</figure>")
            }
            Block::Figure(b) if matches!(f, Haddock | Muse | T2t) => {
                let (_, caption, blocks) = &**b;
                self.blocks(blocks)?.above(self.blocks(&caption.long)?)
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
                    // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> applies the HTML5 writer rule: other names get a `data-` prefix.
                    if weavon_html::shared::is_html5_attribute(name) {
                        html_attribute(&mut opening, name, value);
                    } else {
                        html_attribute(&mut opening, &weavon_data::concat2("data-", name), value);
                    }
                }
                opening.push('>');
                let blanks = if matches!(blocks.as_slice(), [Block::Plain(_)]) {
                    1
                } else {
                    2
                };
                literal(opening).above_blank(self.blocks(blocks)?)
                    + layout::blanklines(blanks)
                    + literal("</div>")
            }
            Block::Figure(b) => {
                let (_, _, blocks) = &**b;
                self.blocks(blocks)?
            }
            Block::Div(b) => {
                let (_, blocks) = &**b;
                self.blocks(blocks)?
            }
        })
    }

    fn header(&mut self, level: i64, attr: &Attr, xs: &'d [Inline]) -> Result<Doc> {
        let clamped_level = usize::try_from(level.clamp(1, 6)).unwrap_or(1);
        let markers = usize::try_from(level.max(0)).unwrap_or(usize::MAX);
        if matches!(self.format, Format::Haddock | Format::Muse) {
            self.charge_generated(markers)?;
        } else if self.format == Format::T2t {
            self.charge_generated(markers.saturating_mul(2))?;
        }
        let prev = std::mem::replace(&mut self.muse_single_line, self.format == Format::Muse);
        let doc = if self.format == Format::Muse && muse_empty(xs) {
            literal("<verbatim></verbatim>")
        } else {
            self.inlines(xs)?
        };
        self.muse_single_line = prev;
        let title = if matches!(self.format, Format::Haddock | Format::Muse) {
            let mut rendered = self.render_unwrapped(&layout::nowrap(doc))?;
            if self.format == Format::Haddock {
                if matches!(xs.first(), Some(Inline::LineBreak)) {
                    rendered.insert(0, '\n');
                }
                while rendered.ends_with('\n') {
                    rendered.pop();
                }
            }
            rendered
        } else {
            self.render_unwrapped(&doc)?
        };
        let id = &attr.id;
        let doc = literal(match self.format {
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
                    let mut title = Doc::default();
                    for x in xs {
                        let part = self.inline(x)?;
                        let part = match x {
                            Inline::Link(b) => {
                                let (_, label, target) = &**b;
                                let label = {
                                    let doc = self.inlines(label)?;
                                    vim_heading_case(&self.render_unwrapped(&doc)?)
                                };
                                literal(weavon_data::concat3(&label, " ", &(target.url)))
                            }
                            Inline::Space | Inline::SoftBreak | Inline::LineBreak => part,
                            _ => literal(vim_heading_case(&self.render_unwrapped(&part)?)),
                        };
                        title += part;
                    }
                    self.render_unwrapped(&title)?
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
        });
        // A Vimdoc header always has an empty line above it, even after a
        // plain block.
        Ok(if self.format == Format::Vimdoc {
            layout::blankline() + doc
        } else {
            doc
        })
    }

    pub(super) fn code_block(&self, attr: &Attr, code: &str) -> Doc {
        let lang = attr.classes.first().map_or("", weavon_ast::Text::as_str);
        literal(match self.format {
            Format::Textile if !textile_native_code(code) => {
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    weavon_data::concat3(
                        " class=\"",
                        &(weavon_html::shared::escape_attribute(&attr.classes.join(" "), false)),
                        "\"",
                    )
                };
                let body = weavon_html::shared::escape_attribute(code, false);
                weavon_data::concat5("<pre", &class, ">\n", &body, "\n</pre>")
            }
            Format::Textile => {
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    weavon_data::concat3("(", &(attr.classes.join(" ")), ")")
                };
                weavon_data::concat4("bc", &class, ". ", code)
            }
            Format::Muse | Format::T2t => {
                let (open, close) = if self.format == Format::Muse {
                    ("<example>", "</example>")
                } else {
                    ("```", "```")
                };
                let newline =
                    if code.ends_with('\n') || code.is_empty() && self.format == Format::Muse {
                        ""
                    } else {
                        "\n"
                    };
                weavon_data::concat5(open, "\n", code, newline, close)
            }
            Format::Haddock => {
                return layout::prefixed("> ", literal(code));
            }
            Format::Vimdoc => {
                // One final line break belongs to the code, not to the block.
                let code = code.strip_suffix('\n').unwrap_or(code);
                return literal(weavon_data::concat4(
                    ">",
                    lang,
                    "\n",
                    &(indent_text(code, 4)),
                ))
                .above(layout::flush(literal("<")));
            }
            _ => code.into(),
        })
    }

    pub(super) fn footnotes(&mut self, last_block: Option<&Block>) -> Result<Doc> {
        let mut out = Doc::default();
        let mut index = 0;
        let mut textile_spacing = textile_note_spacing(last_block, false);
        while let Some(&note) = self.notes.get(index) {
            // Like a definition, a Muse note body is nested.
            if self.format == Format::Muse {
                self.list.push("");
            }
            let text = if note.compact {
                let mut doc = Doc::default();
                for block in note.blocks {
                    doc = doc.above(self.block(block)?);
                }
                doc
            } else {
                self.blocks(note.blocks)?
            };
            if self.format == Format::Muse {
                self.list.pop();
            }
            let n = index + 1;
            let entry = match self.format {
                Format::Textile => literal(weavon_data::wrap_u64("fn", (n) as u64, ". ")) + text,
                Format::Muse => {
                    let marker = weavon_data::wrap_u64("[", (n) as u64, "] ");
                    self.charge_generated(marker.len())?;
                    layout::hang(marker.len(), literal(marker), text)
                }
                Format::Haddock => {
                    self.charge_generated(4)?;
                    layout::hang(
                        4,
                        literal(weavon_data::concat2(&weavon_data::usize_str(n), ".  ")),
                        text,
                    )
                }
                Format::Vimdoc => {
                    self.charge_generated(self.columns)?;
                    literal(self.vim_tag(
                        "",
                        &weavon_data::prefix_u64("footnote", (n) as u64),
                        false,
                    ))
                    .above(text)
                }
                _ => text,
            };
            out = if self.format == Format::Textile {
                let doc = out + layout::blanklines(textile_spacing) + entry;
                textile_spacing = textile_note_spacing(note.blocks.last(), note.compact);
                doc
            } else {
                out.above_blank(entry)
            };
            index += 1;
        }
        Ok(if out.is_empty() {
            out
        } else {
            match self.format {
                Format::Textile => out,
                Format::Haddock => layout::blankline() + literal("#notes#").above_blank(out),
                Format::Vimdoc => layout::blankline() + literal(self.vim_rule()).above_blank(out),
                _ => layout::blankline() + out,
            }
        })
    }

    pub(super) fn html(&mut self, block: &Block) -> Result<Doc> {
        let mut options = self.options.clone();
        options.template = None;
        options.wrap_text = WrapOption::WrapNone;
        Ok(literal(weavon_html::render_blocks(
            std::slice::from_ref(block),
            &options,
            self.context,
        )?))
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

/// Tells whether Muse inlines write nothing, so Pandoc marks the line with an
/// empty `<verbatim>` tag.
fn raw_block(f: Format, format: &str, text: &str) -> Doc {
    if f == Format::Muse {
        let end = if text.is_empty() || text.ends_with('\n') {
            "</literal>"
        } else {
            "\n</literal>"
        };
        literal(weavon_data::concat5(
            "<literal style=\"",
            format,
            "\">\n",
            text,
            end,
        ))
    } else if f == Format::T2t && format.eq_ignore_ascii_case(FormatId::Html.as_str()) {
        // Lists and definitions write their blocks one at a time, so a raw
        // HTML block there is tagged here, with its text as is.
        literal(weavon_data::concat3("\"\"\"\n", text, "\n\"\"\""))
    } else if format == FormatId::Html && f == Format::Textile || Format::get(format) == Some(f) {
        literal(text)
    } else {
        Doc::default()
    }
}

fn muse_empty(xs: &[Inline]) -> bool {
    xs.iter()
        .all(|x| matches!(x, Inline::Str(text) if text.is_empty()))
}

pub(super) fn textile_native_code(code: &str) -> bool {
    !code.starts_with('\n') && !code.contains("\n\n")
}

pub(super) fn indent_text(text: &str, width: usize) -> String {
    let prefix = " ".repeat(width);
    text.split('\n')
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                weavon_data::concat2(&prefix, line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn section_number(sections: &[i64]) -> String {
    let mut out = sections
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(".");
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
