use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, ColWidth, Inline};
use weavon_core::WrapOption;
use weavon_core::shared::stringify;
use weavon_layout as layout;
use weavon_layout::{Doc, literal};

use super::vimdoc::vim_heading_case;
use super::{State, html_attribute, textile_attributes};
use crate::Format;

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn blocks(&mut self, blocks: &'d [Block]) -> Result<Doc> {
        let top_level = std::mem::take(&mut self.top_level);
        let mut out = Doc::default();
        let mut previous: Option<&Block> = None;
        let mut skipped_tex = false;
        let mut blocks = blocks.iter().peekable();
        while let Some(block) = blocks.next() {
            let next = if self.format == Format::T2t
                && let Block::RawBlock(b) = block
                && b.0.as_str() == "html"
            {
                let (_, text) = &**b;
                let mut raw = text.trim_end_matches('\n').to_owned();
                while let Some(Block::RawBlock(b)) = blocks.peek()
                    && b.0.as_str() == "html"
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
                    && matches!(block, Block::RawBlock(b) if matches!(b.0.as_str(), "tex" | "latex"));
                continue;
            }
            let extra_blank = usize::from(std::mem::take(&mut skipped_tex));
            let plain = if matches!(self.format, Format::Vimdoc | Format::Muse) {
                previous.is_some_and(ends_plain)
            } else {
                matches!(previous, Some(Block::Plain(_)))
            };
            out = if plain && !(self.format == Format::Muse && matches!(block, Block::RawBlock(..)))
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
                out.above(next)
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
                    (Format::T2t, Some(_), Block::HorizontalRule) => 2,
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
                    next
                } else {
                    out + layout::blanklines(blanks + extra_blank) + next
                }
            };
            previous = Some(block);
        }
        Ok(out)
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
            Block::Plain(xs) | Block::Para(xs) => self.inlines(xs)?,
            Block::Header(b) => {
                let (level, attr, xs) = &**b;
                self.header(*level, attr, xs)?
            }
            Block::HorizontalRule => literal(match f {
                Textile => "<hr />".into(),
                Muse => "----".into(),
                T2t => "--------------------".into(),
                Haddock => "_".repeat(self.columns),
                Vimdoc => self.vim_rule(),
                Opml => String::new(),
            }),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                self.code_block(attr, code)
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                if f == Muse && format.as_str() != "muse" {
                    literal(weavon_data::concat5(
                        "<literal style=\"",
                        format.as_str(),
                        "\">\n",
                        text.trim_end_matches('\n'),
                        "\n</literal>",
                    ))
                } else if format.as_str() == "html" && f == Textile
                    || Format::get(format.as_str()) == Some(f)
                {
                    literal(text)
                } else {
                    Doc::default()
                }
            }
            Block::LineBlock(lines) => {
                if f == Muse {
                    let prev = std::mem::replace(&mut self.muse_single_line, true);
                    let mut docs = Vec::new();
                    for xs in lines {
                        docs.push(literal("> ") + layout::nowrap(self.inlines(xs)?));
                    }
                    self.muse_single_line = prev;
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
                let breaks = self.breaks;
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
                        self.charge_indent(2, breaks)?;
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
                    // Pandoc 3.13 applies the HTML5 writer rule: other names get a `data-` prefix.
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
        let marker_count = usize::try_from(level.clamp(1, 6)).unwrap_or(1);
        let prev = std::mem::replace(&mut self.muse_single_line, self.format == Format::Muse);
        let doc = self.inlines(xs)?;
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
        Ok(literal(match self.format {
            Format::Textile => weavon_data::concat5(
                "h",
                &weavon_data::i64_str(level),
                &textile_attributes(attr),
                ". ",
                &title,
            ),
            Format::Muse => {
                let default = weavon_core::shared::auto_identifier(xs, self.options.extensions);
                let mut title = weavon_data::concat3(&("*".repeat(marker_count)), " ", &title);
                if !id.is_empty() && *id != default {
                    title.insert_str(0, &weavon_data::concat3("#", id, "\n"));
                }
                title
            }
            Format::T2t => {
                let markers = "=".repeat(marker_count.min(5));
                weavon_data::concat5(&markers, " ", &(stringify(xs)), " ", &markers)
            }
            Format::Haddock => {
                let mut title = weavon_data::concat3(&("=".repeat(marker_count)), " ", &title);
                if !id.is_empty() {
                    title.push_str(&weavon_data::concat3("\n#", id, "#"));
                }
                title
            }
            Format::Vimdoc => {
                self.charge_generated(self.columns.saturating_mul(2))?;
                let default = weavon_core::shared::auto_identifier(xs, self.options.extensions);
                let id = if id.is_empty() { &default } else { id };
                let level = marker_count;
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
                let body = self.vim_tag(&title, id, false);
                match level {
                    1 => weavon_data::concat3(&("=".repeat(self.columns)), "\n", &body),
                    2 => weavon_data::concat3(&("-".repeat(self.columns)), "\n", &body),
                    _ => body,
                }
            }
            Format::Opml => title,
        }))
    }

    fn code_block(&self, attr: &Attr, code: &str) -> Doc {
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
                let newline = if code.ends_with('\n') { "" } else { "\n" };
                weavon_data::concat5(open, "\n", code, newline, close)
            }
            Format::Haddock => code
                .lines()
                .map(|s| {
                    if s.is_empty() {
                        ">".into()
                    } else {
                        weavon_data::concat2("> ", s)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Format::Vimdoc => {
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

    pub(super) fn list(
        &mut self,
        items: &'d [Vec<Block>],
        ordered: Option<weavon_ast::ListAttributes>,
    ) -> Result<Doc> {
        use Format::*;
        let mut out = Doc::default();
        let kind = if ordered.is_some() { "#" } else { "*" };
        self.list.push(kind);
        let loose = matches!(self.format, Haddock | Vimdoc)
            && items
                .iter()
                .any(|item| matches!(item.first(), Some(Block::Para(_))));
        for (index, blocks) in items.iter().enumerate() {
            let prefix = match self.format {
                Textile => match ordered {
                    Some(attr) if index == 0 && attr.start > 1 => {
                        weavon_data::wrap_i64(&self.list.concat(), attr.start, " ")
                    }
                    _ => weavon_data::concat2(&(self.list.concat()), " "),
                },
                Muse | Haddock | Vimdoc => {
                    let pad = if self.format == Muse && self.list.len() == 1 {
                        " "
                    } else {
                        ""
                    };
                    if let Some(attr) = ordered {
                        let n = attr.start.saturating_add(index as i64);
                        let marker = list_marker(attr, n, self.format);
                        if self.format == Haddock {
                            format!("{marker:4}")
                        } else {
                            weavon_data::concat3(pad, &marker, " ")
                        }
                    } else if self.format == Haddock {
                        "-   ".into()
                    } else {
                        weavon_data::concat2(pad, "- ")
                    }
                }
                T2t => {
                    if ordered.is_some() {
                        "+ ".into()
                    } else {
                        "- ".into()
                    }
                }
                Opml => "- ".into(),
            };
            let mut item = Doc::default();
            for (i, block) in blocks.iter().enumerate() {
                let breaks = self.breaks;
                let body = self.block(block)?;
                let nested = matches!(block, Block::BulletList(_) | Block::OrderedList(..));
                if i == 0 {
                    item = if nested {
                        literal(prefix.trim_end()).above(body)
                    } else if self.format == Textile {
                        literal(prefix.as_str()) + body
                    } else if self.format == T2t {
                        let rendered = self.render_unwrapped(&body)?;
                        let trimmed = rendered.trim_end_matches([' ', '\n']);
                        literal(prefix.as_str()) + literal(trimmed)
                    } else {
                        self.charge_indent(prefix.len(), breaks)?;
                        layout::hang(prefix.len(), literal(prefix.as_str()), body)
                    };
                } else {
                    let indent = if self.format == Textile || self.format == T2t && !nested {
                        0
                    } else {
                        prefix.len()
                    };
                    self.charge_indent(indent, breaks)?;
                    let body = layout::nest(indent, body);
                    item = if self.format == T2t
                        || nested
                            && !(matches!(self.format, Muse | Haddock | Vimdoc)
                                && matches!(blocks.first(), Some(Block::Para(_))))
                    {
                        item.above(body)
                    } else {
                        item.above_blank(body)
                    };
                }
            }
            if blocks.is_empty() {
                // Pandoc 3.13 keeps the space after the marker of an empty
                // Textile item.
                item = if self.format == Textile {
                    literal(prefix.as_str())
                } else {
                    literal(prefix.trim_end())
                };
            }
            out = if loose {
                out.above_blank(item)
            } else {
                out.above(item)
            };
        }
        self.list.pop();
        Ok(out)
    }

    fn definitions(&mut self, items: &'d [(Vec<Inline>, Vec<Vec<Block>>)]) -> Result<Doc> {
        let mut out = Doc::default();
        let loose = matches!(self.format, Format::Haddock | Format::Vimdoc)
            && items
                .iter()
                .flat_map(|(_, definitions)| definitions)
                .any(|blocks| matches!(blocks.first(), Some(Block::Para(_))));
        for (term, definitions) in items {
            let term = match (self.format, term.as_slice()) {
                (Format::Vimdoc, [Inline::Code(b)]) if !b.0.id.is_empty() => {
                    let (attr, code) = &**b;
                    self.charge_generated(self.columns)?;
                    literal(self.vim_tag(code, &attr.id, true))
                }
                (Format::Vimdoc, [Inline::Span(b)]) if !b.0.id.is_empty() => {
                    let (attr, xs) = &**b;
                    let doc = self.inlines(xs)?;
                    let label = self.render_unwrapped(&doc)?;
                    self.charge_generated(self.columns)?;
                    literal(self.vim_tag(&label, &attr.id, true))
                }
                _ => {
                    let prev =
                        std::mem::replace(&mut self.muse_single_line, self.format == Format::Muse);
                    let doc = self.inlines(term)?;
                    self.muse_single_line = prev;
                    if matches!(self.format, Format::Muse | Format::Vimdoc) {
                        layout::nowrap(doc)
                    } else {
                        doc
                    }
                }
            };
            let mut row = match self.format {
                Format::Textile => literal("<dt>") + term + literal("</dt>"),
                Format::T2t => literal(": **") + term + literal("**"),
                Format::Haddock => literal("[") + term + literal("]"),
                Format::Muse => literal(" ") + term + literal(" :: "),
                _ => term,
            };
            let muse_indent = row.offset();
            for (index, blocks) in definitions.iter().enumerate() {
                let breaks = self.breaks;
                if self.format == Format::Muse {
                    self.list.push("");
                }
                let prior_definition = self.textile_definition;
                self.textile_definition |= self.format == Format::Textile;
                let body = if self.format == Format::T2t {
                    let mut body = Doc::default();
                    for (i, block) in blocks.iter().enumerate() {
                        let rendered = self.block(block)?;
                        body = if i == 0 {
                            if matches!(block, Block::OrderedList(..) | Block::BulletList(_)) {
                                body.above(layout::nest(2, rendered))
                            } else {
                                let text = self.render_unwrapped(&rendered)?;
                                let trimmed = text.trim_end_matches([' ', '\n']);
                                body.above(literal("  ") + literal(trimmed))
                            }
                        } else if matches!(block, Block::BlockQuote(_)) {
                            body.above_blank(rendered)
                        } else if matches!(block, Block::OrderedList(..) | Block::BulletList(_)) {
                            body.above(layout::nest(2, rendered))
                        } else {
                            body.above(rendered)
                        };
                    }
                    body
                } else {
                    self.blocks(blocks)?
                };
                self.textile_definition = prior_definition;
                if self.format == Format::Muse {
                    self.list.pop();
                }
                let indent = match self.format {
                    Format::Muse => muse_indent,
                    Format::Haddock | Format::Vimdoc => 4,
                    _ => 0,
                };
                self.charge_indent(indent, breaks)?;
                row = match self.format {
                    Format::Textile => {
                        let body = if matches!(
                            blocks.last(),
                            Some(Block::BlockQuote(_) | Block::CodeBlock(..))
                        ) {
                            body + layout::blankline()
                        } else if matches!(
                            blocks.last(),
                            Some(Block::OrderedList(..) | Block::BulletList(_))
                        ) {
                            body + layout::cr()
                        } else {
                            body
                        };
                        row.above(literal("<dd>") + body + literal("</dd>"))
                    }
                    Format::Muse if index == 0 => row + layout::nest(muse_indent, body),
                    Format::Muse => row.above(layout::hang(
                        muse_indent,
                        literal(weavon_data::concat2(
                            &(" ".repeat(muse_indent.saturating_sub(3))),
                            ":: ",
                        )),
                        body,
                    )),
                    Format::T2t => row.above(body),
                    _ if loose && index > 0 => row.above_blank(layout::nest(4, body)),
                    _ => row.above(layout::nest(4, body)),
                };
            }
            out = if loose {
                out.above_blank(row)
            } else {
                out.above(row)
            };
        }
        Ok(if self.format == Format::Textile {
            literal("<dl>").above(out).above(literal("</dl>"))
        } else {
            out
        })
    }

    pub(super) fn footnotes(&mut self, last_block: Option<&Block>) -> Result<Doc> {
        let mut out = Doc::default();
        let mut index = 0;
        let mut textile_spacing = textile_note_spacing(last_block, false);
        while let Some(&note) = self.notes.get(index) {
            let breaks = self.breaks;
            let text = if note.compact {
                let mut doc = Doc::default();
                for block in note.blocks {
                    doc = doc.above(self.block(block)?);
                }
                doc
            } else {
                self.blocks(note.blocks)?
            };
            let n = index + 1;
            let entry = match self.format {
                Format::Textile => literal(weavon_data::wrap_u64("fn", (n) as u64, ". ")) + text,
                Format::Muse => {
                    let marker = weavon_data::wrap_u64("[", (n) as u64, "] ");
                    self.charge_indent(marker.len(), breaks)?;
                    layout::hang(marker.len(), literal(marker), text)
                }
                Format::Haddock => {
                    self.charge_indent(4, breaks)?;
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

    fn html_list(&mut self, block: &Block) -> Result<Doc> {
        let mut block = block.clone();
        weavon_ast::walk::walk_inlines_mut(&mut block, |inline| {
            if let Inline::Str(text) = inline {
                *text = weavon_core::shared::text_owned(text.replace('’', "'"));
            }
        });
        weavon_ast::walk::walk_blocks_mut(&mut block, |block| {
            if let Block::CodeBlock(b) = block
                && textile_native_code(&b.1)
            {
                let (attr, code) = &**b;
                let raw = self.code_block(attr, code).render(None);
                *block = Block::raw_block(
                    weavon_ast::Format::new("html"),
                    weavon_core::shared::text_owned(weavon_data::concat2(&raw, "\n\n")),
                );
            }
        });
        let doc = self.html(&block)?;
        let source = self.render_unwrapped(&doc)?;
        let out = source
            .lines()
            .map(|line| {
                let line = line.trim_start();
                if !line.starts_with("<ol ") {
                    return line.to_owned();
                }
                line.replace("type=\"1\"", "style=\"list-style-type: decimal;\"")
                    .replace("type=\"i\"", "style=\"list-style-type: lower-roman;\"")
                    .replace("type=\"I\"", "style=\"list-style-type: upper-roman;\"")
                    .replace("type=\"a\"", "style=\"list-style-type: lower-alpha;\"")
                    .replace("type=\"A\"", "style=\"list-style-type: upper-alpha;\"")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let out = out
            .replace("</ol></li>", "</ol>\n</li>")
            .replace("</ul></li>", "</ul>\n</li>");
        // Pandoc 3.13 writes a blank line after a nested list when another
        // block of the same item follows it.
        let lines: Vec<&str> = out.split('\n').collect();
        let mut spaced = String::with_capacity(out.len());
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                spaced.push('\n');
            }
            spaced.push_str(line);
            if matches!(*line, "</ul>" | "</ol>")
                && lines
                    .get(index + 1)
                    .is_some_and(|next| !next.is_empty() && *next != "</li>")
            {
                spaced.push('\n');
            }
        }
        Ok(literal(spaced))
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

fn list_marker(attr: weavon_ast::ListAttributes, value: i64, format: Format) -> String {
    use weavon_ast::{ListNumberDelim as Delim, ListNumberStyle as Style};
    let label = match (format, attr.style) {
        (Format::Muse | Format::Vimdoc, Style::LowerAlpha | Style::UpperAlpha)
            if (1..=26).contains(&value) =>
        {
            let first = if attr.style == Style::LowerAlpha {
                b'a'
            } else {
                b'A'
            };
            char::from(first + value as u8 - 1).to_string()
        }
        (Format::Muse | Format::Vimdoc, Style::LowerRoman | Style::UpperRoman)
            if (1..=3999).contains(&value) =>
        {
            let mut value = value;
            let mut roman = String::new();
            for (number, letters) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while value >= number {
                    roman.push_str(letters);
                    value -= number;
                }
            }
            if attr.style == Style::LowerRoman {
                roman.to_ascii_lowercase()
            } else {
                roman
            }
        }
        _ => value.to_string(),
    };
    match (format, attr.delim) {
        (Format::Muse, _) => weavon_data::concat2(&label, "."),
        (_, Delim::TwoParens) => weavon_data::concat3("(", &label, ")"),
        (_, Delim::OneParen) => weavon_data::concat2(&label, ")"),
        _ => weavon_data::concat2(&label, "."),
    }
}

/// Returns true when Pandoc 3.13 writes the list as HTML and not as Textile
/// list markup. Each item of a Textile list is empty, one paragraph, one
/// list, or one paragraph and one list, and each nested list at any depth
/// must be a Textile list too.
fn complex_list(items: &[Vec<Block>]) -> bool {
    let mut lists = vec![items];
    while let Some(items) = lists.pop() {
        for item in items {
            let nested = match item.as_slice() {
                [] | [Block::Plain(_) | Block::Para(_)] => continue,
                [list] | [Block::Plain(_) | Block::Para(_), list] => list,
                _ => return true,
            };
            match nested {
                Block::BulletList(nested) => lists.push(nested),
                Block::OrderedList(b) if !textile_list_style(b.0) => return true,
                Block::OrderedList(b) => lists.push(&b.1),
                _ => return true,
            }
        }
    }
    false
}

/// Returns true when Textile list markup can show the numbers of the
/// ordered list: decimal numbers. A start number above 1 follows the
/// markers of the first item, for example `##2`.
fn textile_list_style(attr: weavon_ast::ListAttributes) -> bool {
    use weavon_ast::ListNumberStyle as Style;
    matches!(attr.style, Style::DefaultStyle | Style::Decimal)
}

fn ends_plain(mut block: &Block) -> bool {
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
