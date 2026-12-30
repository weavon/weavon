use super::*;

/// The memory that counts as one byte of output. The output can drop parts of a
/// body, for example repeated spaces, but each copy keeps them in memory.
const MEMORY_PER_BYTE: usize = 128;

const MEMORY_PER_EVENT: usize = 64;

impl Write<'_> {
    pub(super) fn figure(
        &mut self,
        a: &Attr,
        caption: &Caption,
        blocks: &[Block],
        level: usize,
    ) -> Result<()> {
        let mut nested = self.dialect == Dialect::Tei;
        if self.dialect.docbook() {
            for block in blocks {
                weavon_ast::walk::query_blocks(block, |block| {
                    nested |= matches!(block, Block::Figure(_) | Block::Table(_));
                });
            }
            if !nested {
                return self.docbook_figure(a, caption, blocks, level);
            }
        }
        // Pandoc writes a TEI figure without a figure element. DocBook does not
        // permit a table or a figure in a figure.
        if nested {
            let children = blocks.iter().chain(&caption.long).cloned().collect();
            let mut attr = Attr::default();
            attr.id.clone_from(&a.id);
            return self.block(&Block::div(attr, children), level);
        }
        let group = blocks
            .iter()
            .all(|block| matches!(block, Block::Figure(..)));
        let tag = if group { "fig-group" } else { "fig" };
        // Pandoc uses the caption only as the text of an image without text.
        let mut fb_caption = self.fb() && !self.compat;
        let caption_text = blocks_to_inlines(&caption.long, self.depth).unwrap_or_default();
        if !self.fb() {
            self.open_container(tag, &self.id(&a.id));
        }
        let start = self.out.mark();
        if !caption.long.is_empty() && !self.fb() {
            self.open("caption", "");
            self.blocks(&caption.long, level)?;
            self.close("caption");
        }
        for block in blocks {
            if let Block::Para(content) | Block::Plain(content) = block
                && let [Inline::Image(b)] = content.as_slice()
            {
                let (a, alt, target) = &**b;
                let images = self.binaries.len();
                let alt = if self.dialect.jats()
                    && matches!(&caption.long[..], [Block::Para(text) | Block::Plain(text)] if text == alt)
                {
                    &[]
                } else if self.fb() && alt.is_empty() {
                    fb_caption = false;
                    &caption_text[..]
                } else {
                    alt
                };
                line!(self, start, self.image(a, alt, target, true))?;
                if self.fb() && (!target.title.is_empty() || self.binaries.len() == images) {
                    fb_caption = false;
                }
            } else if self.fb() || group {
                line!(self, start, self.block(block, level))?;
            } else {
                line!(
                    self,
                    start,
                    self.jats_blocks(from_ref(block), level, |block| {
                        matches!(
                            block,
                            Block::Para(_)
                                | Block::CodeBlock(_)
                                | Block::BlockQuote(_)
                                | Block::Table(_)
                        )
                    })
                )?;
            }
        }
        if fb_caption {
            self.blocks(&caption.long, level)?;
        }
        if !self.fb() {
            self.close_container(tag);
        }
        Ok(())
    }

    fn docbook_figure(
        &mut self,
        a: &Attr,
        caption: &Caption,
        blocks: &[Block],
        level: usize,
    ) -> Result<()> {
        let mut copy = None;
        self.out.begin();
        let start = self.out.mark();
        for block in blocks {
            crate::check_deadline(self.context)?;
            if let Block::Plain(content) = block
                && let [Inline::Image(b)] = content.as_slice()
            {
                if !self.compat && self.out.wrote_since(start) {
                    self.out.cr();
                }
                self.image(&b.0, &b.1, &b.2, true)?;
            } else if !self.compat {
                line!(self, start, self.block(block, level))?;
            } else if self.dialect == Dialect::DocBook5 {
                // Pandoc writes the full body for each block without an image.
                if copy.is_none() {
                    self.out.begin();
                    self.blocks(blocks, level)?;
                    let body = self.out.end();
                    let limit = self.output_limit();
                    let stop = self.context.layout_stop();
                    let text = body.render_limited_with_stop(self.width(), limit, stop);
                    crate::check_deadline(self.context)?;
                    let size = text
                        .ok_or_else(|| limit_error("XML output size", limit))?
                        .len();
                    let memory = body.text_len() + body.event_len() * MEMORY_PER_EVENT;
                    copy = Some((size.max(memory / MEMORY_PER_BYTE), body));
                }
                if let Some((size, body)) = &copy
                    && !body.is_empty()
                {
                    self.figure_copies_left = self
                        .figure_copies_left
                        .checked_sub(*size)
                        .ok_or_else(|| limit_error("XML output size", self.output_limit()))?;
                    self.out.append(body);
                }
            }
        }
        let children = self.out.end();
        if self.compat && children.is_empty() {
            return Ok(());
        }
        let caption = blocks_to_inlines(&caption.long, self.depth).unwrap_or_default();
        let attrs = if self.compat {
            String::new()
        } else {
            self.id(&a.id)
        };
        self.open_container("figure", &attrs);
        self.open("title", "");
        self.inlines(&caption)?;
        self.close("title");
        self.out.cr();
        self.out.append(&children);
        self.close_container("figure");
        self.out.recycle(children);
        Ok(())
    }

    pub(super) fn list(
        &mut self,
        attrs: Option<ListAttributes>,
        items: &[Vec<Block>],
        level: usize,
    ) -> Result<()> {
        if self.fb() {
            return self.fb2_list(attrs, items);
        }
        let mut attributes = String::new();
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        if items.is_empty() && (attrs.is_some() || jats) {
            return Ok(());
        }
        let default = ListAttributes::default();
        let a = attrs.as_ref().unwrap_or(&default);
        let style = roman_style(a.style);
        let tag = if db {
            if attrs.is_some() && a.style != ListNumberStyle::DefaultStyle {
                self.push_attr(&mut attributes, "numeration", style.0);
            }
            if is_tight(items) {
                attributes.push_str(" spacing=\"compact\"");
            }
            if attrs.is_some() {
                if a.start != 1 {
                    self.push_attr(
                        &mut attributes,
                        "startingnumber",
                        &weavon_data::i64_str(a.start),
                    );
                }
                "orderedlist"
            } else {
                "itemizedlist"
            }
        } else if jats {
            self.push_attr(
                &mut attributes,
                "list-type",
                if attrs.is_none() {
                    "bullet"
                } else if self.dialect == Dialect::ArticleAuthoring {
                    "order"
                } else {
                    style.1
                },
            );
            "list"
        } else {
            let typ = if attrs.is_some() {
                weavon_data::concat2("ordered:", style.0)
            } else {
                "unordered".into()
            };
            if attrs.is_none() || a.style != ListNumberStyle::DefaultStyle {
                self.push_attr(&mut attributes, "type", &typ);
            }
            "list"
        };
        let item_tag = if db {
            "listitem"
        } else if jats {
            "list-item"
        } else {
            "item"
        };
        let labels = jats
            && (a.start != 1
                || !matches!(
                    a.delim,
                    ListNumberDelim::DefaultDelim | ListNumberDelim::Period
                ));
        self.open_container(tag, &attributes);
        for (i, blocks) in items.iter().enumerate() {
            let item_attr = if self.dialect == Dialect::Tei && i == 0 && a.start != 1 {
                self.attr("n", &weavon_data::i64_str(a.start))
            } else {
                String::new()
            };
            self.open_container(item_tag, &item_attr);
            if labels {
                let label = if attrs.is_some() {
                    number_marker(*a, a.start.saturating_add(i as i64))
                } else {
                    "•".into()
                };
                self.out.text_parts(&["<label>", &label, "</label>"]);
                self.out.cr();
            }
            if db {
                self.docbook_child_blocks(blocks, level)?;
            } else if jats {
                self.jats_item(blocks, level, |block| {
                    jats::is_paragraph(block)
                        || matches!(
                            block,
                            Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_)
                        )
                })?;
            } else {
                self.blocks(blocks, level)?;
            }
            self.close_container(item_tag);
            self.out.cr();
        }
        self.close_container(tag);
        Ok(())
    }

    /// Pandoc writes a `Plain` child of a DocBook list item, definition or
    /// `Div` as a `<para>`.
    pub(super) fn docbook_child_blocks(&mut self, blocks: &[Block], level: usize) -> Result<()> {
        let start = self.out.mark();
        for block in blocks {
            line!(
                self,
                start,
                match block {
                    Block::Plain(lines) => self.paragraph(lines),
                    other => self.block(other, level),
                }
            )?;
        }
        Ok(())
    }

    pub(super) fn definitions(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
        level: usize,
    ) -> Result<()> {
        if self.fb() {
            return self.fb2_definitions(items);
        }
        let docbook = self.dialect.docbook();
        let jats = self.dialect.jats();
        let (list, attrs, entry, term_tag, item) = if docbook {
            let tight = items.iter().all(|(_, defs)| is_tight(defs));
            let attrs = if tight { " spacing=\"compact\"" } else { "" };
            ("variablelist", attrs, "varlistentry", "term", "listitem")
        } else if jats {
            ("def-list", "", "def-item", "term", "def")
        } else {
            ("list", " type=\"definition\"", "", "label", "item")
        };
        self.open_container(list, attrs);
        for (term, definitions) in items {
            if !entry.is_empty() {
                self.open_container(entry, "");
            }
            if jats {
                self.open(term_tag, "");
                self.inlines(term)?;
                self.close(term_tag);
            } else {
                container!(self, term_tag, "", self.inlines(term))?;
            }
            self.out.cr();
            let start = self.open_container(item, "");
            for blocks in definitions {
                line!(
                    self,
                    start,
                    if jats {
                        self.jats_item(blocks, level, jats::is_paragraph)
                    } else if docbook {
                        self.docbook_child_blocks(blocks, level)
                    } else {
                        self.blocks(blocks, level)
                    }
                )?;
            }
            self.close_container(item);
            if !entry.is_empty() {
                self.close_container(entry);
            }
            self.out.cr();
        }
        self.close_container(list);
        Ok(())
    }
}

fn roman_style(style: ListNumberStyle) -> (&'static str, &'static str) {
    match style {
        ListNumberStyle::LowerRoman => ("lowerroman", "roman-lower"),
        ListNumberStyle::UpperRoman => ("upperroman", "roman-upper"),
        ListNumberStyle::LowerAlpha => ("loweralpha", "alpha-lower"),
        ListNumberStyle::UpperAlpha => ("upperalpha", "alpha-upper"),
        _ => ("arabic", "order"),
    }
}

#[inline(never)]
pub(super) fn number_marker(attr: ListAttributes, number: i64) -> String {
    let label = match attr.style {
        ListNumberStyle::UpperAlpha | ListNumberStyle::LowerAlpha if (1..=26).contains(&number) => {
            let first = if attr.style == ListNumberStyle::UpperAlpha {
                b'A'
            } else {
                b'a'
            };
            String::from(char::from(first + (number as u8 - 1)))
        }
        ListNumberStyle::UpperRoman | ListNumberStyle::LowerRoman
            if (1..=3999).contains(&number) =>
        {
            const VALS: [i64; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
            const DIGITS: &str = "M\0CM\0D\0CD\0C\0XC\0L\0XL\0X\0IX\0V\0IV\0I";
            let mut current = number;
            let mut text = String::new();
            for (&n, ch) in VALS.iter().zip(DIGITS.split('\0')) {
                while current >= n {
                    current -= n;
                    text.push_str(ch);
                }
            }
            if attr.style == ListNumberStyle::LowerRoman {
                text.make_ascii_lowercase();
            }
            text
        }
        _ => weavon_data::i64_str(number),
    };
    match attr.delim {
        ListNumberDelim::OneParen => weavon_data::concat2(&label, ")"),
        ListNumberDelim::TwoParens => weavon_data::concat3("(", &label, ")"),
        _ => weavon_data::concat2(&label, "."),
    }
}

impl Write<'_> {
    pub(super) fn caption(&mut self, blocks: &[Block]) -> Result<()> {
        let start = self.out.mark();
        for block in blocks {
            let first = !self.out.wrote_since(start);
            if !first {
                self.out.begin();
            }
            match block {
                Block::Plain(content) | Block::Para(content) => self.inlines(content)?,
                other => self.block(other, 0)?,
            }
            if !first {
                let part = self.out.end();
                if !part.is_empty() {
                    self.out.space();
                }
                self.out.append(&part);
                self.out.recycle(part);
            }
        }
        Ok(())
    }
}

fn is_tight(items: &[Vec<Block>]) -> bool {
    for item in items {
        let tight = match item.as_slice() {
            [] | [Block::Plain(_), ..] => true,
            [Block::BulletList(nested)] => is_tight(nested),
            [Block::OrderedList(nested)] => is_tight(&nested.1),
            _ => false,
        };
        if !tight {
            return false;
        }
    }
    true
}

pub(super) fn may_have_hard_break(inline: &Inline) -> bool {
    match inline {
        Inline::LineBreak | Inline::Math(..) | Inline::Image(_) => true,
        Inline::Emph(items)
        | Inline::Underline(items)
        | Inline::Strong(items)
        | Inline::Strikeout(items)
        | Inline::Superscript(items)
        | Inline::Subscript(items)
        | Inline::SmallCaps(items)
        | Inline::Quoted(_, items) => items.iter().any(may_have_hard_break),
        Inline::Cite(b) => b.1.iter().any(may_have_hard_break),
        Inline::Link(b) => b.1.iter().any(may_have_hard_break),
        Inline::Span(b) => b.1.iter().any(may_have_hard_break),
        _ => false,
    }
}

pub(super) fn is_order_independent(inlines: &[Inline]) -> bool {
    let mut movable = true;
    for inline in inlines {
        weavon_ast::walk::query_inlines(inline, |inline| {
            movable &= !matches!(
                inline,
                Inline::Note(_) | Inline::Image(_) | Inline::Math(..)
            );
        });
    }
    movable
}

pub(super) fn meta_items(value: &MetaValue) -> std::slice::Iter<'_, MetaValue> {
    match value {
        MetaValue::MetaList(items) => items.iter(),
        other => from_ref(other).iter(),
    }
}
