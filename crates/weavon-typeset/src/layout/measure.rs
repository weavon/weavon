use super::*;

/// The height of blocks under each other, without the space after the last.
#[derive(Default)]
struct Stack {
    height: f64,
    gap: f64,
}

impl Stack {
    fn push(&mut self, (height, gap): (f64, f64)) {
        if self.height > 0.0 {
            self.height += self.gap;
        }
        self.height += height;
        self.gap = gap;
    }
}

impl<'d> Layout<'d, '_> {
    /// Pure, side-effect-free measurement of the full vertical height of a
    /// slice of blocks at width `w`.
    pub(super) fn measure_blocks_height(
        &mut self,
        blocks: &'d [Block],
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        let mut stack = Stack::default();
        for block in blocks {
            self.ctx.check_deadline()?;
            stack.push(self.measure_block_height_with_gap(block, w, depth)?);
        }
        Ok(stack.height)
    }

    /// The height of the children of a `.columns` div. Tracks side by side
    /// take the height of the tallest one.
    fn measure_tracks_height(
        &mut self,
        children: &'d [Block],
        gap: f64,
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        let mut stack = Stack::default();
        let mut index = 0;
        while index < children.len() {
            self.ctx.check_deadline()?;
            let cols = side_by_side(children, index);
            if let Some((widths, _)) = track_widths(&cols, gap, w) {
                let mut tallest = 0.0f64;
                for (track, width) in children.iter().skip(index).zip(widths) {
                    tallest = tallest.max(self.measure_block_height(track, width, depth)?);
                }
                stack.push((tallest, self.para_gap()));
                index += cols.len();
            } else {
                let end = index + cols.len().max(1);
                for block in children.get(index..end).unwrap_or(&[]) {
                    stack.push(self.measure_block_height_with_gap(block, w, depth)?);
                }
                index = end;
            }
        }
        Ok(stack.height)
    }

    /// Pure full-height measurement of one block (excluding trailing margin).
    pub(super) fn measure_block_height(
        &mut self,
        block: &'d Block,
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        let (h, _) = self.measure_block_height_with_gap(block, w, depth)?;
        Ok(h)
    }

    pub(super) fn measure_block_height_with_gap(
        &mut self,
        block: &'d Block,
        w: f64,
        depth: usize,
    ) -> Result<(f64, f64)> {
        if self.is_hidden_block(block) {
            return Ok((0.0, 0.0));
        }
        let lh = self.body_lh();
        let para_gap = self.para_gap();
        if depth > self.max_depth {
            return Ok((lh, para_gap));
        }
        match block {
            Block::Para(inlines) | Block::Plain(inlines) => {
                self.measure_para_height(block, inlines, w, para_gap)
            }
            Block::LineBlock(lines) => Ok((lines.len() as f64 * lh, para_gap)),
            Block::Header(b) => {
                let (level, attr, inlines) = &**b;
                let (idx, heading_lh, line_count) =
                    self.measure_heading_lines(*level, attr, inlines, w)?;
                let heading = self.heading_style_for(idx, attr);
                let before = if self.at_top() { 0.0 } else { heading.before };
                Ok((before + line_count as f64 * heading_lh, heading.after))
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                let (rule, size, code_lh) = self.code_block_metrics(attr);
                let pad = FrameKind::CODE_PADDING;
                let inset = (pad + 2.0).min((w - 1.0).max(0.0) / 2.0);
                let mut inner_w = (w - 2.0 * inset).max(1.0);
                let mut style = self.style(size);
                style.mono = true;
                self.apply_code_rule_text(&rule, &mut style);
                if has_number_lines(attr) {
                    let line_count = text.split('\n').count().max(1);
                    let digits = code_line_number_digits(code_start_from(attr), line_count);
                    let char_font = if rule.family.is_some() {
                        style.font()
                    } else {
                        Font::MONO
                    };
                    let char_width = self.ts.fonts.measure(" ", char_font) * size;
                    let raw_gutter = (digits as f64 + 1.5) * char_width;
                    if raw_gutter < inner_w * 0.4 {
                        inner_w = (inner_w - raw_gutter).max(1.0);
                    }
                }
                let id = self.ts.intern(&style)?;
                let mut total_lines = 0usize;
                for raw_line in text.split('\n') {
                    let expanded = raw_line.replace('\t', "    ");
                    let pieces = vec![Piece::Text(expanded, id)];
                    let wrapped = wrap(&pieces, inner_w, &mut self.ts)?;
                    total_lines += wrapped.len().max(1);
                }
                Ok((2.0 * pad + total_lines.max(1) as f64 * code_lh, para_gap))
            }
            Block::BlockQuote(children) => {
                let pad = FrameKind::Quote.padding();
                let (_, cw) = indent(0.0, w, 14.0);
                let inner_h = self.measure_blocks_height(children, cw, depth + 1)?;
                Ok((2.0 * pad + inner_h, para_gap))
            }
            Block::BulletList(items) => {
                let node = self.css_tree.node_for_block(block);
                let h = self.measure_list_height(items, w, 22.0, depth, node)?;
                Ok((h, para_gap))
            }
            Block::OrderedList(b) => {
                let (_, items) = &**b;
                let node = self.css_tree.node_for_block(block);
                let h = self.measure_list_height(items, w, 26.0, depth, node)?;
                Ok((h, para_gap))
            }
            Block::DefinitionList(items) => {
                let (_, cw) = indent(0.0, w, 18.0);
                let mut h = 0.0f64;
                let mut term_style = self.style(self.s.font_size);
                term_style.bold = true;
                for (term, defs) in items {
                    let term_lines = self.measure_inlines_lines(term, &term_style, w, 0)?;
                    h += term_lines.max(1) as f64 * lh + self.s.font_size * 0.2;
                    for def in defs {
                        h += self.measure_blocks_height(def, cw, depth + 1)?;
                    }
                    h += para_gap;
                }
                Ok((h, para_gap))
            }
            Block::HorizontalRule => Ok(match self.s.source.block(block) {
                Some(format) => (format.before + format.line_height(), format.after),
                None => (self.s.font_size, para_gap),
            }),
            Block::Figure(b) => {
                let (_, caption, children) = &**b;
                let mut h = self.measure_blocks_height(children, w, depth + 1)?;
                if !caption.long.is_empty() {
                    h += self.measure_blocks_height(&caption.long, w, depth + 1)?;
                }
                Ok((h, para_gap))
            }
            Block::Table(table) => {
                let mut h = 0.0f64;
                if !table.caption.long.is_empty() {
                    h += self.measure_blocks_height(&table.caption.long, w, depth + 1)?;
                }
                h += self.measure_table_total_height(table, w, depth)?;
                let word = self.word_table(table).is_some();
                Ok((h, if word { 0.0 } else { para_gap }))
            }
            Block::Div(b) => {
                if let Some((attr, inner, inlines)) = unwrap_wrapper_para(block) {
                    self.measure_wrapper_para_height(attr, inner, inlines, w, depth, lh, para_gap)
                } else {
                    self.measure_div_height(b, w, depth, lh, para_gap)
                }
            }
            Block::RawBlock(_) => {
                let (h, _) = self.block_initial_fit_height(block, w, 0.0, depth)?;
                Ok((h, para_gap))
            }
        }
    }

    fn measure_para_height(
        &mut self,
        block: &'d Block,
        inlines: &'d [Inline],
        w: f64,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        let rule = self.paragraph_box_rule(block);
        let source = self.s.source.block(block).copied();
        let (size, _, _) = self.paragraph_metrics_with(Some(&rule), source.as_ref());
        let (body_h, default_gap) =
            self.measure_para_body(block, inlines, w, Some(&rule), para_gap)?;
        let gap = self
            .paragraph_margin_bottom(Some(&rule), size)
            .unwrap_or(default_gap);
        let top = self.paragraph_margin_top(Some(&rule), size).unwrap_or(0.0);
        Ok((top + body_h, gap))
    }

    fn measure_callout_height(
        &mut self,
        children: &'d [Block],
        w: f64,
        depth: usize,
        lh: f64,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        let pad = FrameKind::Callout {
            accent: TEXT,
            fill: TEXT,
        }
        .padding();
        let cw = if w - 20.0 >= MIN_WIDTH { w - 20.0 } else { w };
        let inner_h = self.measure_blocks_height(children, cw, depth + 1)?;
        Ok((2.0 * pad + lh + self.s.font_size * 0.3 + inner_h, para_gap))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "wrapper paragraph measurement needs attributes, inner block, geometry, depth and metrics"
    )]
    fn measure_wrapper_para_height(
        &mut self,
        attr: &Attr,
        inner: &'d Block,
        inlines: &'d [Inline],
        w: f64,
        depth: usize,
        lh: f64,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        if callout_for_attr(attr).is_some() {
            return self.measure_callout_height(slice::from_ref(inner), w, depth, lh, para_gap);
        }
        let style = self.resolve_wrapper_para_style(attr, inner);
        if style.display.or(self.s.sheet.para.display) == Some(Display::None) {
            return Ok((0.0, 0.0));
        }
        let pushed = self.push_div_mods(attr, &style, false);
        let own_size = self.inherited_font_size(self.s.font_size);
        let (padding, cw) = style.content_padding(w);
        let measured = self.measure_para_body(inner, inlines, cw, None, para_gap);
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        let (inner_h, default_gap) = measured?;
        let mt = style
            .margin_top
            .or_else(|| self.s.sheet.para.margin_top.map(|m| m.resolve(own_size)))
            .unwrap_or(0.0);
        let gap = style
            .margin_bottom
            .or_else(|| self.s.sheet.para.margin_bottom.map(|m| m.resolve(own_size)))
            .unwrap_or(default_gap);
        Ok((mt + padding.vertical() + inner_h, gap))
    }

    pub(super) fn measure_para_body(
        &mut self,
        block: &'d Block,
        inlines: &'d [Inline],
        w: f64,
        rule: Option<&BoxRule>,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        let source = self.s.source.block(block).copied();
        let (size, lh, align) = self.paragraph_metrics_with(rule, source.as_ref());
        let gap = match source {
            Some(format) => format.after,
            None if matches!(block, Block::Plain(_)) => size * 0.25,
            None => para_gap,
        };
        if let Some((img_attr, _, target)) = single_image(inlines)
            && let Some(ih) = self.measure_block_image_height(img_attr, &target.url, w, 0.0)?
        {
            return Ok((ih, gap));
        }
        let w = source.map_or(w, |f| f.frame(0.0, w).3);
        let mut style = self.para_style(size, source);
        if let Some(rule) = rule {
            self.apply_box_text(rule, &mut style);
        }
        let inline_block = self.css_tree.node_for_block(block);
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        let item_pseudo = self
            .item_pseudo_for(block)
            .map(|(before, after)| (before.to_vec(), after.to_vec()));
        let has_pseudo = item_pseudo.is_some()
            || self.has_node_pseudo(inline_block, LinkPseudoPos::Before)
            || self.has_node_pseudo(inline_block, LinkPseudoPos::After);
        let mut h = 0.0f64;
        let measured = if has_pseudo {
            let mut pieces = Vec::new();
            if let Some((before, _)) = &item_pseudo {
                pieces.extend(before.iter().cloned());
            }
            self.emit_node_pseudo(
                inline_block,
                LinkPseudoPos::Before,
                &style,
                &mut pieces,
                true,
            )?;
            self.measure_inlines_into(inlines, &style, 0, &mut pieces)?;
            self.emit_node_pseudo(
                inline_block,
                LinkPseudoPos::After,
                &style,
                &mut pieces,
                true,
            )?;
            if let Some((_, after)) = &item_pseudo {
                pieces.extend(after.iter().cloned());
            }
            let lines = self.wrap_prose(&pieces, w, size, align)?;
            let ts = &self.ts;
            h = lines
                .iter()
                .map(|line| {
                    let (a, b) = line.line_vertical_extra(size, lh, ts);
                    lh + a.max(0.0) + b.max(0.0)
                })
                .sum();
            Ok(())
        } else {
            self.measure_lines(inlines, &style, w, size, align, &mut |layout, lines| {
                let height = |line: &Line| {
                    let (a, b) = line.line_vertical_extra(size, lh, &layout.ts);
                    lh + a.max(0.0) + b.max(0.0)
                };
                h = lines.iter().map(height).sum();
            })
        };
        self.inline_block = prev_inline_block;
        measured?;
        let top = source.map_or(0.0, |f| f.before);
        Ok((top + h, gap))
    }

    fn measure_div_height(
        &mut self,
        b: &'d (Attr, Vec<Block>),
        w: f64,
        depth: usize,
        lh: f64,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        let (attr, children) = b;
        if callout_for_attr(attr).is_some() {
            return self.measure_callout_height(children, w, depth, lh, para_gap);
        }
        let style = self.resolve_div_style(attr);
        let pushed = self.push_div_mods(attr, &style, false);
        let prev = self.push_ancestors(attr);
        let measured = self.measure_div_box(attr, &style, children, w, depth, para_gap);
        self.pop_ancestors(prev);
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        measured
    }

    fn measure_div_box(
        &mut self,
        attr: &Attr,
        style: &DivStyle,
        children: &'d [Block],
        w: f64,
        depth: usize,
        para_gap: f64,
    ) -> Result<(f64, f64)> {
        let (padding, cw) = style.content_padding(w);
        let pseudo_h = self.div_pseudo_height(attr, cw)?;
        let inner_h = pseudo_h
            + if attr.classes.iter().any(|class| class == "columns") {
                self.measure_tracks_height(children, column_gap(attr), cw, depth + 1)?
            } else if style.display == Some(Display::Flex) {
                let col_gap = style.column_gap.unwrap_or(0.0).clamp(0.0, cw * 0.5);
                let row_gap = style.row_gap.unwrap_or(0.0).clamp(0.0, 144.0);
                match style.flex_direction {
                    FlexDirection::Column => {
                        let mut ch = 0.0f64;
                        let mut visible_idx = 0usize;
                        for child in children {
                            if self.is_hidden_block(child) {
                                continue;
                            }
                            if visible_idx > 0 {
                                ch += row_gap;
                            }
                            visible_idx += 1;
                            let cs = self.flex_item_style(child);
                            let iw = cs
                                .width
                                .and_then(|b| b.resolve(cw))
                                .or_else(|| cs.flex_basis.and_then(|b| b.resolve(cw)))
                                .map_or(cw, |bw| bw.clamp(MIN_COLUMN_WIDTH.min(cw), cw));
                            ch += self.measure_block_height(child, iw, depth + 1)?;
                        }
                        ch
                    }
                    FlexDirection::Row => {
                        let rows = self.partition_flex_rows(
                            children,
                            cw,
                            col_gap,
                            style.flex_wrap,
                            depth + 1,
                        )?;
                        let mut ch = 0.0f64;
                        for (r_idx, row_indices) in rows.iter().enumerate() {
                            if r_idx > 0 {
                                ch += row_gap;
                            }
                            let boxes = self.resolve_flex_row_boxes(
                                children,
                                row_indices,
                                0.0,
                                cw,
                                col_gap,
                                style.justify_content,
                                depth + 1,
                            )?;
                            let mut rh = 0.0f64;
                            for (&ci, &(_, iw)) in row_indices.iter().zip(&boxes) {
                                if let Some(child) = children.get(ci) {
                                    rh = rh.max(self.measure_block_height(child, iw, depth + 1)?);
                                }
                            }
                            ch += rh;
                        }
                        ch
                    }
                }
            } else {
                self.measure_blocks_height(children, cw, depth + 1)?
            };
        let mt = style.margin_top.unwrap_or(0.0);
        let gap = style.margin_bottom.unwrap_or(para_gap);
        Ok((mt + padding.vertical() + inner_h, gap))
    }

    #[inline(never)]
    fn div_pseudo_height(&mut self, attr: &Attr, cw: f64) -> Result<f64> {
        let node = self.css_tree.node_for_attr(attr);
        if node.is_none()
            || !(self.has_node_pseudo(node, LinkPseudoPos::Before)
                || self.has_node_pseudo(node, LinkPseudoPos::After))
        {
            return Ok(0.0);
        }
        let size = self.inherited_font_size(self.s.font_size);
        let lh = self.body_lh();
        let base = self.style(size);
        let align = self.s.text_align;
        let before =
            self.pseudo_flow_height(node, LinkPseudoPos::Before, &base, cw, size, lh, align)?;
        let after =
            self.pseudo_flow_height(node, LinkPseudoPos::After, &base, cw, size, lh, align)?;
        Ok(before + after)
    }

    pub(super) fn measure_heading_lines(
        &mut self,
        level: i64,
        attr: &Attr,
        inlines: &'d [Inline],
        w: f64,
    ) -> Result<(usize, f64, usize)> {
        let idx = usize::try_from(level.clamp(1, 6)).unwrap_or(1) - 1;
        let heading = self.heading_style_for(idx, attr);
        let heading_lh = heading.size * heading.line_height;
        let mut style = self.style(heading.size);
        style.bold = true;
        self.apply_heading_style(&heading, &mut style);
        let inline_block = self.css_tree.node_for_attr(attr);
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        let mut pieces = Vec::new();
        self.emit_node_pseudo(
            inline_block,
            LinkPseudoPos::Before,
            &style,
            &mut pieces,
            true,
        )?;
        let measured = self.measure_inlines_into(inlines, &style, 0, &mut pieces);
        if measured.is_ok() {
            self.emit_node_pseudo(
                inline_block,
                LinkPseudoPos::After,
                &style,
                &mut pieces,
                true,
            )?;
        }
        self.inline_block = prev_inline_block;
        measured?;
        let line_count =
            wrap_with_soft_hyphens(&pieces, w, self.s.hyphens != Hyphens::None, &mut self.ts)?
                .len()
                .max(1);
        Ok((idx, heading_lh, line_count))
    }

    pub(super) fn measure_list_height(
        &mut self,
        items: &'d [Vec<Block>],
        w: f64,
        gutter: f64,
        depth: usize,
        list_node: Option<u32>,
    ) -> Result<f64> {
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let gutter = if list_rule.list_style == Some(ListStyleType::None) {
            list_rule.pad[3].unwrap_or(0.0)
        } else {
            gutter
        };
        let cw = (w - gutter).max(MIN_LIST_BODY_WIDTH.min(w));
        let list_text = DivTextStyle::of(&list_rule);
        let list_pushed = if list_text.has_any() {
            self.mods.push(Mod::Style(list_text));
            1
        } else {
            0
        };
        let mut h = 0.0f64;
        let mut visible = 0usize;
        for item in items {
            let li_node = self.css_tree.node_for_item(item);
            let li_rule = li_node
                .map(|node| self.resolve_node_rule(node))
                .unwrap_or_default();
            if li_rule.display == Some(Display::None) {
                continue;
            }
            if visible > 0 {
                h += self.s.font_size * 0.25;
            }
            visible += 1;
            let li_text = DivTextStyle::of(&li_rule);
            let li_pushed = if li_text.has_any() {
                self.mods.push(Mod::Style(li_text));
                1
            } else {
                0
            };
            let item_size = self.inherited_font_size(self.s.font_size);
            let mut item_style = self.style(item_size);
            self.apply_box_text(&li_rule, &mut item_style);
            let (before, after) = self.li_pseudo_pieces(li_node, &item_style)?;
            self.set_item_pseudo(item, before, after);
            let measured = self.measure_blocks_height(item, cw, depth + 1);
            self.clear_item_pseudo(item);
            h += measured?;
            if li_pushed > 0 {
                self.mods
                    .truncate(self.mods.len().saturating_sub(li_pushed));
            }
        }
        if list_pushed > 0 {
            self.mods
                .truncate(self.mods.len().saturating_sub(list_pushed));
        }
        Ok(h)
    }

    /// Measures a table's total height (`first_row_extra_pad == None`) or
    /// first unbreakable row height (`first_row_extra_pad == Some(extra_pad)`).
    pub(super) fn measure_table_height(
        &mut self,
        table: &'d Table,
        w: f64,
        first_row_extra_pad: Option<f64>,
        depth: usize,
    ) -> Result<f64> {
        let word = self.word_table(table);
        let (base_size, base_pad) = word.map_or((self.s.font_size * 0.9, 4.0), |word| {
            (word.size, word.pad.x() / 2.0)
        });
        let sections = collect_table_sections(table);
        if sections.is_empty() {
            return Ok(0.0);
        }
        let mut built =
            self.build_table_flows(table, &sections, base_size, base_pad, depth, true)?;
        if built.columns == 0 || built.flows.is_empty() {
            return Ok(0.0);
        }
        let (eff_size, eff_pad) = match word {
            Some(_) => (base_size, base_pad),
            None => select_table_density(built.columns, &built.minimum, w, base_size, base_pad),
        };
        if (eff_size - base_size).abs() > 0.05 {
            built = self.build_table_flows(table, &sections, eff_size, eff_pad, depth, true)?;
        }
        let table_lh = word.map_or(eff_size * 1.35, |word| word.lh);
        let pads = word.map_or(2.0 * eff_pad, |word| word.pad.y());
        let widths = self.table_widths(table, &built.natural, &built.minimum, w, 2.0 * eff_pad);
        let row_height = |layout: &mut Self, cells: &[CellFlow]| -> Result<f64> {
            let mut tallest = table_lh;
            for cell in cells {
                let cw: f64 = widths
                    .get(cell.col..cell.col + cell.col_span)
                    .unwrap_or(&[])
                    .iter()
                    .sum();
                let w = (cw - 2.0 * eff_pad).max(1.0);
                tallest = tallest.max(layout.cell_height(cell, w, eff_size, table_lh)?);
            }
            Ok(tallest)
        };
        if let Some(extra_pad) = first_row_extra_pad {
            let height = match built.flows.first() {
                Some((cells, _)) => row_height(self, cells)?,
                None => table_lh,
            };
            let page_lines = ((self.top()
                - self.bottom()
                - 2.0 * (self.reserved_bottom_pad() + extra_pad)
                - pads)
                / table_lh)
                .floor();
            return Ok(if height <= page_lines * table_lh {
                height + pads
            } else {
                table_lh + pads
            });
        }
        let mut total = 0.0f64;
        for (cells, _) in &built.flows {
            total += row_height(self, cells)? + pads;
        }
        Ok(total)
    }

    pub(super) fn measure_table_total_height(
        &mut self,
        table: &'d Table,
        w: f64,
        depth: usize,
    ) -> Result<f64> {
        self.measure_table_height(table, w, None, depth)
    }

    pub(super) fn measure_block_image_height(
        &mut self,
        attr: &Attr,
        url: &str,
        w: f64,
        extra_pad: f64,
    ) -> Result<Option<f64>> {
        if self.is_hidden_attr("img", attr) {
            return Ok(None);
        }
        let Some(graphic) = self.graphics.image(self.ctx, url, "")? else {
            return Ok(None);
        };
        let (req_w, req_h) = self.image_size(attr, graphic.natural);
        let frame_pad = (self.total_frame_pad() + extra_pad).min(self.max_frame_pad());
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);
        let (_, ih) = fit((req_w, req_h), w, page_room);
        Ok(Some(ih))
    }

    pub(super) fn measure_inlines_lines(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        w: f64,
        depth: usize,
    ) -> Result<usize> {
        let align = self.s.text_align;
        if depth == 0 {
            let mut count = 0;
            self.measure_lines(inlines, style, w, style.size, align, &mut |_, lines| {
                count = lines.len();
            })?;
            return Ok(count);
        }
        let mut pieces = Vec::new();
        self.measure_inlines_into(inlines, style, depth, &mut pieces)?;
        Ok(self.wrap_prose(&pieces, w, style.size, align)?.len())
    }

    #[inline(never)]
    fn measure_lines(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        w: f64,
        base: f64,
        align: Align,
        measure: &mut dyn FnMut(&Self, &[Line]),
    ) -> Result<()> {
        if let Some(prose) = self.as_prose(inlines)? {
            return self.measure_prose(prose, style, w, base, align, measure);
        }
        let mut pieces = Vec::new();
        self.measure_inlines_into(inlines, style, 0, &mut pieces)?;
        let lines = self.wrap_prose(&pieces, w, base, align)?;
        measure(self, &lines);
        Ok(())
    }

    pub(super) fn measure_inlines_into(
        &mut self,
        inlines: &'d [Inline],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
    ) -> Result<()> {
        self.inline_pieces(inlines, style, depth, out, true)
    }
}
