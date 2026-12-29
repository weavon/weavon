use super::*;
use weavon_core::shared::IntoText as _;
use weavon_layout::Tape;

/// Appends the inlines of caption blocks, with a line break between two
/// blocks. A list adds the inlines of its items with no break between them.
/// The oracle gave each rule.
fn caption_blocks<'b>(
    blocks: &'b [Block],
    out: &mut Vec<Cow<'b, Inline>>,
    budget: usize,
) -> Result<()> {
    let budget = budget.checked_sub(1).ok_or_else(crate::too_deep)?;
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push(Cow::Borrowed(&LINE_BREAK));
        }
        caption_block(block, out, budget)?;
    }
    Ok(())
}

fn caption_block<'b>(
    block: &'b Block,
    out: &mut Vec<Cow<'b, Inline>>,
    budget: usize,
) -> Result<()> {
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => {
            out.extend(inlines.iter().map(Cow::Borrowed));
        }
        Block::Header(b) => {
            let (_, _, inlines) = &**b;
            out.extend(inlines.iter().map(Cow::Borrowed));
        }
        Block::LineBlock(lines) => {
            for (index, line) in lines.iter().enumerate() {
                if index > 0 {
                    out.push(Cow::Borrowed(&LINE_BREAK));
                }
                out.extend(line.iter().map(Cow::Borrowed));
            }
        }
        Block::CodeBlock(b) => {
            let (attr, code) = &**b;
            out.push(Cow::Owned(Inline::code(attr.clone(), code.clone())));
        }
        Block::RawBlock(b) => {
            let (format, text) = &**b;
            out.push(Cow::Owned(Inline::raw_inline(format.clone(), text.clone())));
        }
        Block::BlockQuote(blocks) => {
            caption_blocks(blocks, out, budget)?;
        }
        Block::Div(b) => {
            let (_, blocks) = &**b;
            caption_blocks(blocks, out, budget)?;
        }
        Block::Figure(b) => {
            let (_, _, blocks) = &**b;
            caption_blocks(blocks, out, budget)?;
        }
        Block::BulletList(items) => {
            for item in items {
                caption_blocks(item, out, budget)?;
            }
        }
        Block::OrderedList(b) => {
            let (_, items) = &**b;
            for item in items {
                caption_blocks(item, out, budget)?;
            }
        }
        Block::DefinitionList(items) => {
            for (term, definitions) in items {
                out.extend(term.iter().map(Cow::Borrowed));
                out.push(Cow::Owned(Inline::Str(":".into_text())));
                out.push(Cow::Borrowed(&SPACE));
                for definition in definitions {
                    caption_blocks(definition, out, budget)?;
                }
            }
        }
        Block::Table(table) => {
            let rows = table
                .head
                .rows
                .iter()
                .chain(
                    table
                        .bodies
                        .iter()
                        .flat_map(|body| body.head.iter().chain(&body.body)),
                )
                .chain(&table.foot.rows);
            for (index, row) in rows.enumerate() {
                if index > 0 {
                    out.push(Cow::Borrowed(&LINE_BREAK));
                }
                for cell in &row.cells {
                    caption_blocks(&cell.content, out, budget)?;
                }
            }
        }
        Block::HorizontalRule => {}
    }
    Ok(())
}

impl LatexWriter<'_> {
    pub(super) fn write_figure(
        &mut self,
        attr: &Attr,
        caption: &Caption,
        blocks: &[Block],
    ) -> Result<()> {
        // The caption comes first, also when the figure writes no caption, for
        // the numbers of the notes, the order of the warnings and the line of
        // the body.
        let was_in_minipage = std::mem::replace(&mut self.in_minipage, true);
        let cap_res = (|| -> Result<(Tape, Tape)> {
            let long = self.record_caption_text(caption)?;
            let caption = record!(self, self.write_caption(caption, &long, &attr.id))?;
            Ok((long, caption))
        })();
        self.in_minipage = was_in_minipage;
        let (long, caption) = cap_res?;
        if blocks_any(blocks, self.max_depth, crate::shared::no_inline, |b| {
            matches!(b, Block::Table(_))
        }) {
            self.out.recycle(caption);
            self.out.recycle(long);
            // A `longtable` cannot be in a float, so the figure gives no float
            // around a table, also when the table is deeper in the blocks.
            self.out.cr();
            return self.write_figure_body(blocks);
        }
        let contents = record!(self, self.write_figure_body(blocks))?;
        if self.in_minipage_env {
            self.out.recycle(caption);
            // A float cannot be in a minipage: the figure is centered text.
            self.out.cr();
            self.out.text("\\begin{center}");
            self.out.cr();
            if contents.is_empty() {
                self.out.recycle(contents);
            } else {
                self.emit(contents);
                self.out.blankline();
            }
            self.emit(long);
            self.out.cr();
            self.out.text("\\end{center}");
            return Ok(());
        }
        self.out.recycle(long);
        let nested = self.in_figure_body;
        // A float starts on a new line, also after the text of a note.
        if nested {
            self.out.text("\\centering");
        } else {
            self.out.cr();
            self.out.text("\\begin{figure}");
            self.out.cr();
            self.out.text("\\centering");
        }
        let (first, second) =
            if self.options.figure_caption_position == weavon_core::CaptionPosition::CaptionAbove {
                (caption, contents)
            } else {
                (contents, caption)
            };
        for tape in [first, second] {
            if tape.is_empty() {
                self.out.recycle(tape);
            } else {
                self.out.cr();
                self.emit(tape);
            }
        }
        self.out.cr();
        if !nested {
            self.out.text("\\end{figure}");
        }
        Ok(())
    }

    fn write_figure_body(&mut self, blocks: &[Block]) -> Result<()> {
        let [block] = blocks else {
            return self.write_subfigures(blocks);
        };
        let was_in_body = std::mem::replace(&mut self.in_figure_body, true);
        let result = self.write_block_on_line(block);
        self.in_figure_body = was_in_body;
        result
    }

    /// Renders the blocks of a figure that holds figures side by side.
    fn write_subfigures(&mut self, blocks: &[Block]) -> Result<()> {
        let width = crate::shared::show_fl(0.9 / blocks.len() as f64);
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                self.out.cr();
                self.out.text("\\hfill");
                self.out.cr();
            }
            let is_figure = matches!(block, Block::Figure(..));
            let environment = if is_figure { "subfigure" } else { "minipage" };
            self.out
                .text_parts(&["\\begin{", environment, "}[t]{", &width, "\\linewidth}"]);
            self.out.cr();
            self.usage.subfigure |= is_figure;
            let was_in_body = std::mem::replace(&mut self.in_figure_body, true);
            let result = self.write_block_on_line(block);
            self.in_figure_body = was_in_body;
            result?;
            self.out.cr();
            self.out.text_parts(&["\\end{", environment, "}"]);
        }
        Ok(())
    }

    /// Renders the text of a long caption and starts the caption state.
    /// [`Self::write_caption`] ends the state, or the caller when the text is
    /// empty.
    pub(crate) fn record_caption_text(&mut self, caption: &Caption) -> Result<Tape> {
        self.in_caption = true;
        record!(self, self.write_caption_text(&caption.long))
    }

    /// Renders `\caption[short]{long}\label{id}`. The end of a caption in a
    /// note also ends the caption state of the outer caption.
    pub(crate) fn write_caption(
        &mut self,
        caption: &Caption,
        long: &Tape,
        identifier: &str,
    ) -> Result<()> {
        // A note anywhere in the caption gives a short caption, also a note
        // that is not rendered.
        let has_note = blocks_any(
            &caption.long,
            self.max_depth,
            |i| matches!(i, Inline::Note(_)),
            crate::shared::no_block,
        );
        self.out.text("\\caption");
        if caption.short.is_some() || has_note {
            self.out.text("[");
            match &caption.short {
                Some(short) => self.write_inlines(short)?,
                None => self.write_caption_text_without_notes(&caption.long)?,
            }
            self.out.text("]");
        }
        self.in_caption = false;
        self.out.text("{");
        self.out.append(long);
        self.out.text("}");
        if !identifier.is_empty() {
            let label = to_label(identifier);
            self.out.text_parts(&["\\label{", &label, "}"]);
        }
        Ok(())
    }

    /// Renders a repeated longtable caption `\caption[]{long}` with notes omitted.
    pub(crate) fn write_repeated_caption(&mut self, caption: &Caption) -> Result<()> {
        let was_in_caption = std::mem::replace(&mut self.in_caption, true);
        self.empty_line = true;
        self.out.text("\\caption[]{");
        let result = self.write_caption_text_without_notes(&caption.long);
        self.in_caption = was_in_caption;
        result?;
        self.out.text("}");
        Ok(())
    }

    fn write_caption_text_without_notes(&mut self, blocks: &[Block]) -> Result<()> {
        let was_skipping = std::mem::replace(&mut self.skip_notes, true);
        let result = self.write_caption_text(blocks);
        self.skip_notes = was_skipping;
        result
    }

    pub(crate) fn write_caption_text(&mut self, blocks: &[Block]) -> Result<()> {
        let mut inlines: Vec<Cow<'_, Inline>> = Vec::new();
        let budget = self.max_depth.saturating_sub(self.depth);
        caption_blocks(blocks, &mut inlines, budget)?;
        self.write_inline_seq(&inlines)
    }
}
