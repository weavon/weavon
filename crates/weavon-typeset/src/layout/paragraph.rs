use super::*;

/// Splits text into word and space pieces. A word with a line break
/// opportunity of UAX #14 inside, such as after a hyphen or between two CJK
/// characters, gets a [`Piece::Soft`] there.
pub(crate) fn push_words(out: &mut Vec<Piece>, text: &str, id: StyleId, caps: bool) {
    push_words_with(
        out,
        text,
        id,
        caps,
        LineBreakStrictness::Normal,
        WordBreak::Normal,
    );
}

pub(super) fn push_words_with(
    out: &mut Vec<Piece>,
    text: &str,
    id: StyleId,
    caps: bool,
    strictness: LineBreakStrictness,
    word_break: WordBreak,
) {
    let mut first = true;
    for word in text.split([' ', '\t', '\n', '\r']) {
        if !first {
            out.push(Piece::Space(id));
        }
        first = false;
        if word.is_empty() {
            continue;
        }
        let word: Cow<'_, str> = if caps {
            Cow::Owned(word.to_uppercase())
        } else {
            Cow::Borrowed(word)
        };
        let mut start = 0;
        if !word.is_ascii() || word.contains(['-', '/']) {
            for opportunity in line_break_opportunities_with(&word, strictness, word_break) {
                if opportunity.offset > start
                    && opportunity.offset < word.len()
                    && !str_to(&word, opportunity.offset).ends_with('\u{00AD}')
                {
                    push_chunk(out, str_range(&word, start, opportunity.offset), id);
                    out.push(Piece::Soft);
                    start = opportunity.offset;
                }
            }
        }
        push_chunk(out, str_from(&word, start), id);
    }
}

/// Splits any Unicode ballot-box characters (`☐`, `☑`, `☒`) out of `chunk`
/// into [`Piece::Checkbox`] items before text reaches the font shaper.
pub(super) fn push_chunk(out: &mut Vec<Piece>, chunk: &str, id: StyleId) {
    let mut text_start = 0;
    let symbols = if chunk.is_ascii() { "" } else { chunk };
    for (offset, c) in symbols.char_indices() {
        if let Some(kind) = Checkbox::from_char(c) {
            if offset > text_start {
                out.push(Piece::Text(
                    str_range(chunk, text_start, offset).to_owned(),
                    id,
                ));
            }
            out.push(Piece::Checkbox(kind, id));
            text_start = offset + c.len_utf8();
        }
    }
    if text_start < chunk.len() {
        out.push(Piece::Text(str_from(chunk, text_start).to_owned(), id));
    }
}

impl<'d> Layout<'d, '_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "one paragraph box needs each value"
    )]
    pub(super) fn paragraph(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
        gap: f64,
    ) -> Result<()> {
        self.flush_gap();
        // An image that is too tall for a text line goes on its own line,
        // between the text before it and the text after it.
        let mut start = 0;
        for (index, piece) in pieces.iter().enumerate() {
            if index.is_multiple_of(256) {
                self.ctx.check_deadline()?;
            }
            if let Piece::Image(image) = piece
                && image.height > image.inline_cap()
            {
                self.text_lines(
                    pieces.get(start..index).unwrap_or(&[]),
                    x,
                    w,
                    base,
                    lh,
                    align,
                )?;
                self.block_image(image, x, w)?;
                start = index + 1;
            }
        }
        let tail = pieces.get(start..).unwrap_or(&[]);
        // A table of contents entry ends its page number with a leader fill.
        if tail.iter().any(|piece| matches!(piece, Piece::TocPage(..))) {
            self.fill_toc_leaders(tail, x, w, base, lh, align)?;
        } else {
            self.text_lines(tail, x, w, base, lh, align)?;
        }
        self.gap(gap);
        Ok(())
    }

    pub(super) fn wrap_prose(
        &mut self,
        pieces: &[Piece],
        w: f64,
        base: f64,
        align: Align,
    ) -> Result<Vec<Line>> {
        let left = self.page_geom(self.page).left;
        self.wrap_prose_at(pieces, left, w, base, align)
    }

    pub(super) fn wrap_prose_at(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        align: Align,
    ) -> Result<Vec<Line>> {
        let base_dir = paragraph_base_direction(pieces, self.effective_dir());
        self.wrap_prose_with_dir(pieces, x, w, base, align, base_dir)
    }

    pub(super) fn wrap_prose_with_dir(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        align: Align,
        base_dir: Direction,
    ) -> Result<Vec<Line>> {
        let config = self.break_config(x, w, base, align);
        self.ts.wrap(pieces, config, base_dir)
    }

    pub(super) fn break_config(&self, x: f64, w: f64, base: f64, align: Align) -> BreakConfig {
        let sx = self.shift_x(x);
        let page_w = self.page_geom(self.page).width;
        BreakConfig {
            width: w,
            base_size: base,
            align,
            hyphens: self.s.hyphens,
            lang: self.s.lang,
            protrusion: self.s.protrusion,
            expansion: self.s.expansion,
            max_left_protrusion: (sx + self.col_dx).max(0.0),
            max_right_protrusion: (page_w - (sx + self.col_dx + w)).max(0.0),
            autospace: self.s.text_autospace,
            spacing_trim: self.s.text_spacing_trim,
            line_break: self.s.line_break,
            word_break: self.s.word_break,
            text_indent: self
                .drawn_para_format
                .map_or(self.s.text_indent.max(0.0), |format| format.first_line),
        }
    }

    pub(super) fn table_cell_break_config(
        &self,
        width: f64,
        base: f64,
        align: Align,
    ) -> BreakConfig {
        BreakConfig {
            width,
            base_size: base,
            align,
            hyphens: if align == Align::Center {
                Hyphens::None
            } else {
                self.s.hyphens
            },
            lang: self.s.lang,
            protrusion: false,
            expansion: self.s.expansion,
            max_left_protrusion: 0.0,
            max_right_protrusion: 0.0,
            autospace: self.s.text_autospace,
            spacing_trim: self.s.text_spacing_trim,
            line_break: self.s.line_break,
            word_break: self.s.word_break,
            text_indent: 0.0,
        }
    }

    pub(super) fn wrap_table_cell(
        &mut self,
        pieces: &[Piece],
        w: f64,
        base: f64,
        align: Align,
        cell_dir: Direction,
    ) -> Result<Vec<Line>> {
        self.wrap_cell_para(pieces, w, 0.0, base, align, cell_dir)
    }

    /// The lines of a cell paragraph whose first line has the indent `first`.
    pub(super) fn wrap_cell_para(
        &mut self,
        pieces: &[Piece],
        w: f64,
        first: f64,
        base: f64,
        align: Align,
        cell_dir: Direction,
    ) -> Result<Vec<Line>> {
        let resolved_align = align.resolve(cell_dir);
        let mut cfg = self.table_cell_break_config(w, base, resolved_align);
        cfg.text_indent = first;
        let mut lines = knuth_plass::break_paragraph(pieces, cfg, &mut self.ts)?;
        for line in &mut lines {
            line.base_dir = cell_dir;
        }
        Ok(lines)
    }

    /// Reconstructs remaining wrapped lines back into inline pieces so a
    /// paragraph breaking onto a page with a different width (`@page :first`,
    /// `:left`, `:right`) can re-wrap cleanly without overflowing `/MediaBox`.
    pub(super) fn lines_to_pieces(&self, lines: &[Line]) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut join_prev_word = false;
        for (line_idx, line) in lines.iter().enumerate() {
            for anchor in &line.anchors {
                out.push(Piece::Anchor(anchor.clone()));
            }
            let mut ended_with_disc_hyphen = false;
            let mut last_style = None;
            let mut first_seg_of_line = true;
            for seg in &line.segs {
                if seg.discretionary_hyphen {
                    ended_with_disc_hyphen = true;
                    continue;
                }
                last_style = Some(seg.style);
                match &seg.boxed {
                    Some(SegBox::Image(im)) => {
                        join_prev_word = false;
                        out.push(Piece::Image(Box::new(ImagePiece {
                            image: im.image,
                            width: seg.width,
                            height: im.height,
                            alt: im.alt.clone(),
                            style: seg.style,
                            size: self.ts.style(seg.style).font_size(),
                            align: im.align,
                            baseline: im.baseline,
                        })));
                    }
                    Some(SegBox::Math(m)) => {
                        join_prev_word = false;
                        out.push(Piece::Math(*m));
                    }
                    Some(SegBox::Checkbox(kind)) => {
                        join_prev_word = false;
                        out.push(Piece::Checkbox(*kind, seg.style));
                    }
                    Some(SegBox::Ruby(ruby)) => {
                        join_prev_word = false;
                        out.push(Piece::Ruby(ruby.clone()));
                    }
                    None => {
                        if first_seg_of_line && join_prev_word {
                            let (first_word, rest) = match seg.text.split_once(' ') {
                                Some((head, tail)) => (head, Some(tail)),
                                None => (seg.text.as_str(), None),
                            };
                            if let Some(Piece::Text(prev, prev_style)) = out.last_mut()
                                && *prev_style == seg.style
                                && !first_word.is_empty()
                            {
                                let mut combined = std::mem::take(prev);
                                combined.push_str(first_word);
                                out.pop();
                                push_words(&mut out, &combined, seg.style, false);
                                if let Some(tail) = rest {
                                    out.push(Piece::Space(seg.style));
                                    push_words(&mut out, tail, seg.style, false);
                                }
                            } else {
                                push_words(&mut out, &seg.text, seg.style, false);
                            }
                            join_prev_word = false;
                        } else {
                            push_words(&mut out, &seg.text, seg.style, false);
                        }
                    }
                }
                first_seg_of_line = false;
            }
            if line.hard_break_after {
                out.push(Piece::Break);
                join_prev_word = false;
            } else if line_idx + 1 < lines.len() {
                if ended_with_disc_hyphen {
                    join_prev_word = true;
                } else if line.join_without_space {
                    out.push(Piece::Soft);
                    join_prev_word = false;
                } else if let Some(style) = last_style {
                    out.push(Piece::Space(style));
                    join_prev_word = false;
                }
            }
        }
        out
    }

    pub(super) fn text_lines(
        &mut self,
        pieces: &[Piece],
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
    ) -> Result<()> {
        let base_dir = paragraph_base_direction(pieces, self.effective_dir());
        self.flow_lines(x, w, base, lh, align, &mut |layout, width| {
            layout.wrap_prose_with_dir(pieces, x, width, base, align, base_dir)
        })?;
        Ok(())
    }

    fn source_height(&self, line: &Line, last: bool, default: f64) -> f64 {
        let Some(format) = self.drawn_para_format else {
            return default;
        };
        let largest = line
            .segs
            .iter()
            .map(|seg| self.ts.style(seg.style).font_size())
            .fold(format.size, f64::max);
        format.measured_height(largest, last)
    }

    fn word_break(&mut self, lines: &[Line], base: f64, lh: f64) -> Result<Option<usize>> {
        use weavon_office_pagination as p;
        let Some(format) = self.drawn_para_format else {
            return Ok(None);
        };
        if lines.len() < 2 || self.foot.in_note() {
            return Ok(None);
        }
        let room = (self.y - self.content_bottom()).max(0.0);
        let fresh_body =
            (self.top() - self.page_geom(self.page).bottom - 2.0 * self.reserved_bottom_pad())
                .max(0.0);
        let already_has_notes = self.foot.has_parts(self.page);
        let has_pending = self.foot.has_pending();
        let mut measured = Vec::with_capacity(lines.len());
        let mut seen = std::collections::HashSet::new();
        let mut used = 0.0;
        for (i, line) in lines.iter().enumerate() {
            if i.is_multiple_of(64) {
                self.ctx.check_deadline()?;
            }
            let h = self.source_height(line, i + 1 == lines.len(), lh);
            let (above, below) = line.line_vertical_extra(base, h, &self.ts);
            let total_h = h + above.max(0.0) + below.max(0.0);
            let mut item = p::Line::new(total_h);
            item.notes = self.measured_notes(
                line,
                total_h,
                room,
                fresh_body,
                already_has_notes,
                has_pending,
                &mut seen,
            )?;
            used += item.height + item.notes.height;
            measured.push(item);
        }
        let separator = if already_has_notes || seen.is_empty() {
            0.0
        } else {
            self.note_separator()
        };
        if used + separator <= room + 0.01 {
            return Ok(None);
        }
        let keep = p::KeepRules {
            lines: format.keep_lines,
            widow_control: format.widow_control,
            ..Default::default()
        };
        let mut blocks = Vec::new();
        let page_height = if self.at_fresh_top() {
            room
        } else {
            let above_y = (self.top() - self.y).max(1.0);
            blocks.push(p::Block::Paragraph(p::Paragraph {
                lines: vec![p::Line::new(above_y)],
                ..Default::default()
            }));
            above_y + room
        };
        let index = blocks.len();
        blocks.push(p::Block::Paragraph(p::Paragraph {
            keep,
            lines: measured,
            ..Default::default()
        }));
        let doc = p::Document {
            section: p::Section {
                page: p::PageSetup {
                    height: page_height,
                    ..Default::default()
                },
                ..Default::default()
            },
            compat: Default::default(),
            note_separator: separator,
            blocks,
            max_pages: lines.len() * 4 + 16,
        };
        let Ok(pages) = p::paginate(&doc) else {
            return Ok(None);
        };
        Ok(pages
            .get(1)
            .and_then(|page| page.fragments.iter().find(|f| f.block == index))
            .map(|f| f.lines.start))
    }

    /// Draws the lines that `wrap` makes for a width. Returns the lines, or
    /// `None` when a page of another width changed them.
    #[inline(never)]
    pub(super) fn flow_lines(
        &mut self,
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
        wrap: &mut dyn FnMut(&mut Self, f64) -> Result<Vec<Line>>,
    ) -> Result<Option<Vec<Line>>> {
        let mut cur_w = self.effective_width(x, w);
        let mut lines = wrap(self, cur_w)?;
        if self.drawn_para_format.is_none() && lines.len() >= 2 {
            self.ensure(2.0 * lh)?;
            let next_w = self.effective_width(x, w);
            if (next_w - cur_w).abs() >= 0.5 {
                cur_w = next_w;
                lines = wrap(self, cur_w)?;
            }
        }
        let mut next_break = self.word_break(&lines, base, lh)?;
        let mut whole = true;
        let mut idx = 0usize;
        while let Some(cur_line) = lines.get(idx) {
            if idx.is_multiple_of(32) {
                self.ctx.check_deadline()?;
            }
            let line_height = self.source_height(cur_line, idx + 1 == lines.len(), lh);
            let (above, below) = cur_line.line_vertical_extra(base, line_height, &self.ts);
            let (above, below) = (above.max(0.0), below.max(0.0));
            let page_before = self.page;
            if next_break == Some(idx) && !self.at_fresh_top() {
                self.new_page()?;
            }
            self.ensure(line_height + above + below)?;
            if self.page != page_before {
                let next_w = self.effective_width(x, w);
                if (next_w - cur_w).abs() >= 0.5 {
                    let remaining = self.lines_to_pieces(lines.get(idx..).unwrap_or(&[]));
                    let base_dir = cur_line.base_dir;
                    cur_w = next_w;
                    whole = false;
                    lines =
                        self.wrap_prose_with_dir(&remaining, x, cur_w, base, align, base_dir)?;
                    idx = 0;
                    next_break = self.word_break(&lines, base, lh)?;
                    continue;
                }
                next_break = self
                    .word_break(lines.get(idx..).unwrap_or(&[]), base, lh)?
                    .map(|b| b + idx);
            }
            let page_before_notes = self.page;
            let admitted = self.admit_notes(cur_line, line_height + above + below)?;
            if !admitted {
                if self.page != page_before_notes {
                    let next_w = self.effective_width(x, w);
                    if (next_w - cur_w).abs() >= 0.5 {
                        let remaining = self.lines_to_pieces(lines.get(idx..).unwrap_or(&[]));
                        let base_dir = cur_line.base_dir;
                        cur_w = next_w;
                        whole = false;
                        lines =
                            self.wrap_prose_with_dir(&remaining, x, cur_w, base, align, base_dir)?;
                        idx = 0;
                        next_break = self.word_break(&lines, base, lh)?;
                    } else {
                        next_break = self
                            .word_break(lines.get(idx..).unwrap_or(&[]), base, lh)?
                            .map(|b| b + idx);
                    }
                }
                continue;
            }
            let top = self.y - above;
            self.draw_marked_line(cur_line, x, cur_w, top, line_height, base, align);
            self.y -= line_height + above + below;
            self.check_size()?;
            idx += 1;
        }
        Ok(whole.then_some(lines))
    }
}
