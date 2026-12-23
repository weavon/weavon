use super::*;

/// The memory that counts as one byte of output. The output can drop parts of a
/// body, for example repeated spaces, but each copy keeps them in memory.
const MEMORY_PER_BYTE: usize = 128;

impl Write<'_> {
    pub(super) fn figure(
        &mut self,
        a: &Attr,
        caption: &Caption,
        blocks: &[Block],
        level: usize,
    ) -> Result<Doc> {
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
        let mut children = Vec::new();
        // Pandoc uses the caption only as the text of an image without text.
        let mut fb_caption = self.fb() && !self.compat;
        let caption_text = blocks_to_inlines(&caption.long, self.depth).unwrap_or_default();
        if !caption.long.is_empty() && !self.fb() {
            children.push(tagged("caption", "", self.blocks(&caption.long, level)?));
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
                children.push(self.image(a, alt, target, true)?);
                if self.fb() && (!target.title.is_empty() || self.binaries.len() == images) {
                    fb_caption = false;
                }
            } else if self.fb() || group {
                children.push(self.block(block, level)?);
            } else {
                children.push(self.jats_blocks(from_ref(block), level, |block| {
                    matches!(
                        block,
                        Block::Para(_)
                            | Block::CodeBlock(_)
                            | Block::BlockQuote(_)
                            | Block::Table(_)
                    )
                })?);
            }
        }
        if self.fb() {
            if fb_caption {
                children.push(self.blocks(&caption.long, level)?);
            }
            return Ok(hcat(children));
        }
        let tag = if group { "fig-group" } else { "fig" };
        Ok(container(tag, &self.id(&a.id), vcat(children)))
    }

    fn docbook_figure(
        &mut self,
        a: &Attr,
        caption: &Caption,
        blocks: &[Block],
        level: usize,
    ) -> Result<Doc> {
        let mut children = Vec::new();
        let mut copy = None;
        for block in blocks {
            crate::check_deadline(self.context)?;
            if let Block::Plain(content) = block
                && let [Inline::Image(b)] = content.as_slice()
            {
                children.push(self.image(&b.0, &b.1, &b.2, true)?);
            } else if !self.compat {
                children.push(self.block(block, level)?);
            } else if self.dialect == Dialect::DocBook5 {
                // Pandoc writes the full body for each block without an image.
                if copy.is_none() {
                    let body = self.blocks(blocks, level)?;
                    let size = self.render(&body)?.len();
                    copy = Some((size.max(body.estimated_size() / MEMORY_PER_BYTE), body));
                }
                if let Some((size, body)) = &copy
                    && !body.is_empty()
                {
                    self.figure_copies_left = self
                        .figure_copies_left
                        .checked_sub(*size)
                        .ok_or_else(|| limit_error("XML output size", self.output_limit()))?;
                    children.push(body.clone());
                }
            }
        }
        let children = if self.compat {
            hcat(children)
        } else {
            vcat(children)
        };
        if self.compat && children.is_empty() {
            return Ok(children);
        }
        let caption = blocks_to_inlines(&caption.long, self.depth).unwrap_or_default();
        let title = tagged("title", "", self.inlines(&caption)?);
        let attrs = if self.compat {
            String::new()
        } else {
            self.id(&a.id)
        };
        Ok(container("figure", &attrs, vcat([title, children])))
    }

    pub(super) fn list(
        &mut self,
        attrs: Option<ListAttributes>,
        items: &[Vec<Block>],
        level: usize,
    ) -> Result<Doc> {
        if self.fb() {
            return self.fb2_list(attrs, items);
        }
        let mut attributes = String::new();
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        if items.is_empty() && (attrs.is_some() || jats) {
            return Ok(Doc::default());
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
                    self.push_attr(&mut attributes, "startingnumber", &a.start.to_string());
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
        let mut result = Vec::new();
        for (i, blocks) in items.iter().enumerate() {
            let number = a.start.saturating_add(i as i64);
            let prefix = if attrs.is_some() {
                number_marker(*a, number)
            } else {
                "•".into()
            };
            let mut content = if db {
                self.docbook_child_blocks(blocks, level)?
            } else if jats {
                self.jats_item(blocks, level, |block| {
                    jats::is_paragraph(block)
                        || matches!(
                            block,
                            Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_)
                        )
                })?
            } else {
                self.blocks(blocks, level)?
            };
            if jats
                && (a.start != 1
                    || !matches!(
                        a.delim,
                        ListNumberDelim::DefaultDelim | ListNumberDelim::Period
                    ))
            {
                content = vcat([tagged("label", "", literal(prefix)), content]);
            }
            let item_attr = if self.dialect == Dialect::Tei && i == 0 && a.start != 1 {
                self.attr("n", &a.start.to_string())
            } else {
                String::new()
            };
            result.push(container(item_tag, &item_attr, content));
        }
        Ok(container(tag, &attributes, vcat(result)))
    }

    /// Pandoc writes a `Plain` child of a DocBook list item, definition or
    /// `Div` as a `<para>`.
    pub(super) fn docbook_child_blocks(&mut self, blocks: &[Block], level: usize) -> Result<Doc> {
        let mut item_docs = Vec::with_capacity(blocks.len());
        for block in blocks {
            item_docs.push(match block {
                Block::Plain(lines) => self.paragraph(lines)?,
                other => self.block(other, level)?,
            });
        }
        Ok(vcat(item_docs))
    }

    pub(super) fn definitions(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
        level: usize,
    ) -> Result<Doc> {
        let mut output = Vec::new();
        for (term, definitions) in items {
            if self.fb() {
                let mut content = Vec::new();
                for blocks in definitions {
                    content.push(self.fb2_indented(blocks, fb2::INDENT, fb2::INDENT, false)?);
                }
                // Pandoc numbers the notes of the term after the notes of the definition.
                let title = self.inlines(term)?;
                output.push(tagged("p", "", compact_tag("strong", "", title)));
                output.extend(content);
                continue;
            }
            let title = self.inlines(term)?;
            let mut content = Vec::new();
            for blocks in definitions {
                let rendered = if self.dialect.jats() {
                    self.jats_item(blocks, level, jats::is_paragraph)?
                } else if self.dialect.docbook() {
                    self.docbook_child_blocks(blocks, level)?
                } else {
                    self.blocks(blocks, level)?
                };
                content.push(rendered);
            }
            if self.dialect.docbook() {
                output.push(container(
                    "varlistentry",
                    "",
                    vcat([
                        container("term", "", title),
                        container("listitem", "", vcat(content)),
                    ]),
                ));
            } else if self.dialect.jats() {
                output.push(container(
                    "def-item",
                    "",
                    vcat([
                        tagged("term", "", title),
                        container("def", "", vcat(content)),
                    ]),
                ));
            } else {
                output.push(container("label", "", title));
                output.push(container("item", "", vcat(content)));
            }
        }
        Ok(if self.dialect.docbook() {
            let tight = is_tight(items.iter().flat_map(|(_, defs)| defs));
            container(
                "variablelist",
                if tight { " spacing=\"compact\"" } else { "" },
                vcat(output),
            )
        } else if self.dialect.jats() {
            container("def-list", "", vcat(output))
        } else if self.fb() {
            hcat(output)
        } else {
            container("list", " type=\"definition\"", vcat(output))
        })
    }
}
