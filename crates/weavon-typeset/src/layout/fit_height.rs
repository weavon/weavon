use super::*;
use weavon_ast::{Format, Text};

impl<'d> Layout<'d, '_> {
    /// Computes the initial fit height of the first visible child or
    /// synchronized `.column` row inside a `.columns` wrapper before recording
    /// its anchor, skipping leading zero-height blocks such as HTML comments.
    pub(super) fn columns_first_unit_fit_height(
        &mut self,
        children: &'d [Block],
        gap: f64,
        cw: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        let mut index = 0;
        while let Some(cur) = children.get(index) {
            let cols = side_by_side(children, index);
            if let Some((widths, _)) = track_widths(&cols, gap, cw) {
                let mut max_h = self.body_lh();
                let mut fb = false;
                for (&(a, c), &col_w) in cols.iter().zip(&widths) {
                    let (h, b) = self.column_initial_fit_height(a, c, col_w, extra_pad, depth)?;
                    max_h = max_h.max(h);
                    fb |= b;
                }
                return Ok((max_h, fb));
            }
            let (h, fb) = self.block_initial_fit_height(cur, cw, extra_pad, depth)?;
            if h > 0.0 || fb {
                return Ok((h, fb));
            }
            index += 1;
        }
        Ok((0.0, false))
    }

    /// Computes the side-effect-free initial fit height of a task list item's
    /// first paragraph or single-image body at width `cw`.
    pub(super) fn task_first_fit_height(
        &mut self,
        rest_str: &str,
        rest_inlines: &'d [Inline],
        style: &RunStyle,
        id: StyleId,
        cw: f64,
        extra_pad: f64,
    ) -> Result<f64> {
        let lh = self.body_lh();
        if rest_str.is_empty()
            && let Some((attr, _, target)) = single_image(rest_inlines)
            && let Some(ih) = self.measure_block_image_height(attr, &target.url, cw, extra_pad)?
        {
            return Ok(ih);
        }
        let lines = if rest_str.is_empty() {
            self.measure_inlines_lines(rest_inlines, style, cw, 0)?
        } else {
            let mut pieces = Vec::new();
            push_words(&mut pieces, rest_str, id, style.caps);
            self.measure_inlines_into(rest_inlines, style, 0, &mut pieces)?;
            self.wrap_prose(&pieces, cw, self.s.font_size, self.s.text_align)?
                .len()
        };
        Ok(if lines >= 2 { 2.0 * lh } else { lh })
    }

    /// Pure equivalent of `flow` for measuring table cells without mutating
    /// links, notes, formulas, anchors, or structure tags.
    pub(super) fn measure_flow(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        depth: usize,
    ) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        self.flow_into(blocks, style, depth, &mut out, true)?;
        Ok(out)
    }

    /// Side-effect-free height of a table's first unbreakable row unit at width
    /// `w`, matching `table_row`'s whole-row page-break rule.
    pub(super) fn measure_table_first_row_height(
        &mut self,
        table: &'d Table,
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<f64> {
        self.measure_table_height(table, w, Some(extra_pad), depth)
    }

    /// Computes the minimum initial vertical height required by a `.column`
    /// item's first unbreakable unit (without mutating links, notes, formulas,
    /// or structure tags), plus whether it requires a fresh page.
    pub(super) fn column_initial_fit_height(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        let lh = self.body_lh();
        if callout_for_attr(attr).is_some() {
            let pad = FrameKind::Callout {
                accent: TEXT,
                fill: TEXT,
            }
            .padding();
            return Ok((2.0 * pad + 2.0 * lh, false));
        }
        let style = self.resolve_div_style(attr);
        let pushed = self.push_div_mods(attr, &style, false);
        let result = (|| -> Result<(f64, bool)> {
            let (padding, cw) = style.content_padding(w);
            let box_min = if style.has_box() {
                padding.vertical() + lh
            } else {
                0.0
            };
            let mut child_h = 0.0;
            let mut force_break = false;
            for child in children {
                let (h, fb) =
                    self.block_initial_fit_height(child, cw, extra_pad + padding.top, depth + 1)?;
                if h > 0.0 || fb {
                    child_h = h;
                    force_break = fb;
                    break;
                }
            }
            Ok(((padding.vertical() + child_h).max(box_min), force_break))
        })();
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result
    }

    /// The fit height of the first of `blocks`, or `empty` without a block.
    fn first_fit_height(
        &mut self,
        blocks: &'d [Block],
        w: f64,
        extra_pad: f64,
        depth: usize,
        empty: f64,
    ) -> Result<(f64, bool)> {
        match blocks.first() {
            Some(first) => self.block_initial_fit_height(first, w, extra_pad, depth + 1),
            None => Ok((empty, false)),
        }
    }

    /// Side-effect-free estimate of the initial unbreakable fit height of
    /// `block` at width `w` when `extra_pad` of vertical frame padding will be
    /// opened around it.
    pub(super) fn block_initial_fit_height(
        &mut self,
        block: &'d Block,
        w: f64,
        extra_pad: f64,
        depth: usize,
    ) -> Result<(f64, bool)> {
        if self.is_hidden_block(block) {
            return Ok((0.0, false));
        }
        let lh = self.body_lh();
        if depth > self.max_depth {
            return Ok((lh, false));
        }
        match block {
            Block::Header(b) => {
                let (level, attr, inlines) = &**b;
                let (idx, heading_lh, line_count) =
                    self.measure_heading_lines(*level, attr, inlines, w)?;
                let force_break = idx < self.s.heading_break;
                let heading = self.heading_style_for(idx, attr);
                let keep = line_count as f64 * heading_lh + self.heading_follow_height(&heading);
                let before = if self.at_top() && extra_pad == 0.0 {
                    0.0
                } else {
                    heading.before
                };
                Ok((before + keep, force_break))
            }
            Block::Para(inlines) | Block::Plain(inlines) => {
                let source = self.s.source.block(block).copied();
                let rule = self.paragraph_box_rule(block);
                let w = source.map_or(w, |format| format.frame(0.0, w).3);
                let inline_block = self.css_tree.node_for_block(block);
                let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
                let measured =
                    self.para_fit_height(inlines, block, w, extra_pad, source, Some(&rule));
                self.inline_block = prev_inline_block;
                let (height, force) = measured?;
                let top = source.map_or(0.0, |format| format.before);
                let (size, _, _) = self.paragraph_metrics_with(Some(&rule), source.as_ref());
                let top = self
                    .paragraph_margin_top(Some(&rule), size)
                    .map_or(top, |margin| top + margin);
                Ok((top + height, force))
            }
            Block::Figure(b) => {
                let (_, _, children) = &**b;
                self.first_fit_height(children, w, extra_pad, depth, 0.0)
            }
            Block::CodeBlock(b) => {
                let (_, _, code_lh) = self.code_block_metrics(&b.0);
                Ok((2.0 * FrameKind::CODE_PADDING + code_lh, false))
            }
            Block::BlockQuote(children) => {
                let pad = FrameKind::Quote.padding();
                let (_, cw) = indent(0.0, w, 14.0);
                let (child_h, fb) =
                    self.first_fit_height(children, cw, extra_pad + pad, depth, 0.0)?;
                Ok(((2.0 * pad + child_h).max(2.0 * lh), fb))
            }
            Block::BulletList(items) => {
                let node = self.css_tree.node_for_block(block);
                self.bullet_list_fit_height(items, node, w, extra_pad, depth, lh)
            }
            Block::OrderedList(b) => {
                let node = self.css_tree.node_for_block(block);
                self.ordered_list_fit_height(b, node, w, extra_pad, depth, lh)
            }
            Block::DefinitionList(items) => {
                let Some((term, _)) = items.first() else {
                    return Ok((0.0, false));
                };
                let mut style = self.style(self.s.font_size);
                style.bold = true;
                let lines = self.measure_inlines_lines(term, &style, w, 0)?;
                Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
            }
            Block::HorizontalRule => {
                let format = self.s.source.block(block);
                let height = format.map(|format| format.before + format.line_height());
                Ok((height.unwrap_or(self.s.font_size), false))
            }
            Block::Table(table) => {
                if !table.caption.long.is_empty() {
                    return self.first_fit_height(&table.caption.long, w, extra_pad, depth, lh);
                }
                Ok((
                    self.measure_table_first_row_height(table, w, extra_pad, depth)?,
                    false,
                ))
            }
            Block::Div(b) => {
                if let Some((attr, inner, inlines)) = unwrap_wrapper_para(block) {
                    self.wrapper_para_fit_height(attr, inner, inlines, w, extra_pad, lh)
                } else {
                    self.div_fit_height(b, w, extra_pad, depth, lh)
                }
            }
            Block::LineBlock(lines) => Ok((if lines.len() >= 2 { 2.0 * lh } else { lh }, false)),
            Block::RawBlock(b) => self.raw_block_fit_height(b, w, lh),
        }
    }

    pub(super) fn inner_para_fit_height(
        &mut self,
        inner: &'d Block,
        inlines: &'d [Inline],
        w: f64,
        extra_pad: f64,
    ) -> Result<(f64, bool)> {
        let source = self.s.source.block(inner).copied();
        let cw = source.map_or(w, |format| format.frame(0.0, w).3);
        let inline_block = self.css_tree.node_for_block(inner);
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        let measured = self.para_fit_height(inlines, inner, cw, extra_pad, source, None);
        self.inline_block = prev_inline_block;
        let (height, force) = measured?;
        let before = source.map_or(0.0, |format| format.before);
        Ok((before + height, force))
    }

    fn wrapper_para_fit_height(
        &mut self,
        attr: &Attr,
        inner: &'d Block,
        inlines: &'d [Inline],
        w: f64,
        extra_pad: f64,
        lh: f64,
    ) -> Result<(f64, bool)> {
        if callout_for_attr(attr).is_some() {
            let pad = FrameKind::Callout {
                accent: TEXT,
                fill: TEXT,
            }
            .padding();
            return Ok((2.0 * pad + 2.0 * lh, false));
        }
        let style = self.resolve_wrapper_para_style(attr, inner);
        let pushed = self.push_div_mods(attr, &style, false);
        let own_size = self.inherited_font_size(self.s.font_size);
        let (padding, cw) = style.content_padding(w);
        let box_min = if style.has_box() {
            padding.vertical() + lh
        } else {
            0.0
        };
        let measured = self.inner_para_fit_height(inner, inlines, cw, extra_pad + padding.top);
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        let (height, force) = measured?;
        let top = style
            .margin_top
            .or_else(|| self.s.sheet.para.margin_top.map(|m| m.resolve(own_size)))
            .unwrap_or(0.0);
        Ok((top + (padding.vertical() + height).max(box_min), force))
    }

    fn para_fit_height(
        &mut self,
        inlines: &'d [Inline],
        block: &Block,
        w: f64,
        extra_pad: f64,
        source: Option<BlockFormat>,
        rule: Option<&BoxRule>,
    ) -> Result<(f64, bool)> {
        if let Some((attr, _, target)) = single_image(inlines)
            && let Some(ih) = self.measure_block_image_height(attr, &target.url, w, extra_pad)?
        {
            return Ok((ih, false));
        }
        // Check for a leading block-sized inline image before any text.
        if let Some(Inline::Image(b)) = inlines
            .iter()
            .find(|i| !matches!(i, Inline::Space | Inline::SoftBreak))
        {
            let (attr, _, target) = &**b;
            if let Some(ih) = self.measure_block_image_height(attr, &target.url, w, extra_pad)?
                && ih > self.s.font_size * 1.15
            {
                return Ok((ih, false));
            }
        }
        let (size, lh, _) = self.paragraph_metrics_with(rule, source.as_ref());
        let mut style = self.para_style(size, source);
        if let Some(rule) = rule {
            self.apply_box_text(rule, &mut style);
        }
        let node = self.css_tree.node_for_block(block);
        let item_pseudo = self
            .item_pseudo_for(block)
            .map(|(before, after)| (before.to_vec(), after.to_vec()));
        let has_pseudo = item_pseudo.is_some()
            || self.has_node_pseudo(node, LinkPseudoPos::Before)
            || self.has_node_pseudo(node, LinkPseudoPos::After);
        let lines = if has_pseudo {
            let mut pieces = Vec::new();
            if let Some((before, _)) = &item_pseudo {
                pieces.extend(before.iter().cloned());
            }
            self.emit_node_pseudo(node, LinkPseudoPos::Before, &style, &mut pieces, true)?;
            self.measure_inlines_into(inlines, &style, 0, &mut pieces)?;
            self.emit_node_pseudo(node, LinkPseudoPos::After, &style, &mut pieces, true)?;
            if let Some((_, after)) = &item_pseudo {
                pieces.extend(after.iter().cloned());
            }
            let align = self.s.text_align;
            self.wrap_prose(&pieces, w, style.size, align)?.len()
        } else {
            self.measure_inlines_lines(inlines, &style, w, 0)?
        };
        Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
    }

    fn list_first_item_style(
        &mut self,
        items: &'d [Vec<Block>],
        list_node: Option<u32>,
    ) -> Result<Option<(&'d [Block], RunStyle, StyleId)>> {
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let Some(first_item) = items.iter().find(|item| {
            self.css_tree
                .node_for_item(item)
                .map(|node| self.resolve_node_rule(node))
                .unwrap_or_default()
                .display
                != Some(Display::None)
        }) else {
            return Ok(None);
        };
        let li_rule = self
            .css_tree
            .node_for_item(first_item)
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let mut style = self.style(self.s.font_size);
        self.apply_inline_box_style(&list_rule, &mut style);
        self.apply_inline_box_style(&li_rule, &mut style);
        let id = self.ts.intern(&style)?;
        Ok(Some((first_item, style, id)))
    }

    fn bullet_list_fit_height(
        &mut self,
        items: &'d [Vec<Block>],
        list_node: Option<u32>,
        w: f64,
        extra_pad: f64,
        depth: usize,
        lh: f64,
    ) -> Result<(f64, bool)> {
        let Some((first_item, style, id)) = self.list_first_item_style(items, list_node)? else {
            return Ok((0.0, false));
        };
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let marker_size = self.ts.style(id).font_size();
        let bullet = bullet_marker(list_rule.list_style, self.list_depth);
        let bullet_w = self.ts.measure(bullet, id);
        let cb_w = Checkbox::advance(marker_size);
        let widest = items
            .iter()
            .map(|item| {
                if split_task_item(item).is_some() {
                    cb_w
                } else {
                    bullet_w
                }
            })
            .fold(0.0, f64::max);
        let gutter = if list_rule.list_style == Some(ListStyleType::None) {
            list_rule.pad[3].unwrap_or(0.0)
        } else {
            (widest + 8.0).max(18.0)
        };
        let stacked = w - gutter < MIN_LIST_BODY_WIDTH;
        let cw = if stacked { w } else { w - gutter };
        let li_node = self.css_tree.node_for_item(first_item);
        let (pseudo_before, pseudo_after) = self.li_pseudo_pieces(li_node, &style)?;
        self.set_item_pseudo(first_item, pseudo_before, pseudo_after);
        let measured = if let Some((_, rest_str, rest_inlines, _)) = split_task_item(first_item) {
            if !rest_str.is_empty() || !rest_inlines.is_empty() {
                self.task_first_fit_height(rest_str, rest_inlines, &style, id, cw, extra_pad)
                    .map(|h| (h, false))
            } else {
                let rest = first_item.get(1..).unwrap_or_default();
                self.first_fit_height(rest, cw, extra_pad, depth, 0.0)
            }
        } else {
            let empty = if stacked { 0.0 } else { lh };
            self.first_fit_height(first_item, cw, extra_pad, depth, empty)
        };
        self.clear_item_pseudo(first_item);
        let (body_h, fb) = measured?;
        Ok((if stacked { lh + body_h } else { body_h }, fb))
    }

    fn ordered_list_fit_height(
        &mut self,
        b: &'d (ListAttributes, Vec<Vec<Block>>),
        list_node: Option<u32>,
        w: f64,
        extra_pad: f64,
        depth: usize,
        lh: f64,
    ) -> Result<(f64, bool)> {
        let (attributes, items) = b;
        let Some((first_item, style, id)) = self.list_first_item_style(items, list_node)? else {
            return Ok((0.0, false));
        };
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let widest = ordered_markers_with(attributes, items.len(), list_rule.list_style)
            .iter()
            .map(|text| self.ts.measure(text, id))
            .fold(0.0, f64::max);
        let gutter = if list_rule.list_style == Some(ListStyleType::None) {
            list_rule.pad[3].unwrap_or(0.0)
        } else {
            (widest + 8.0).max(18.0)
        };
        let stacked = w - gutter < MIN_LIST_BODY_WIDTH;
        let cw = if stacked { w } else { w - gutter };
        let empty = if stacked { 0.0 } else { lh };
        let li_node = self.css_tree.node_for_item(first_item);
        let (pseudo_before, pseudo_after) = self.li_pseudo_pieces(li_node, &style)?;
        self.set_item_pseudo(first_item, pseudo_before, pseudo_after);
        let measured = self.first_fit_height(first_item, cw, extra_pad, depth, empty);
        self.clear_item_pseudo(first_item);
        let (body_h, fb) = measured?;
        Ok((if stacked { lh + body_h } else { body_h }, fb))
    }

    fn div_fit_height(
        &mut self,
        b: &'d (Attr, Vec<Block>),
        w: f64,
        extra_pad: f64,
        depth: usize,
        lh: f64,
    ) -> Result<(f64, bool)> {
        let (attr, children) = b;
        if attr.classes.iter().any(|c| c == "columns") {
            let style = self.resolve_div_style(attr);
            let (padding, cw) = style.content_padding(w);
            let box_min = if style.has_box() {
                padding.vertical() + lh
            } else {
                0.0
            };
            let (child_h, fb) = self.columns_first_unit_fit_height(
                children,
                column_gap(attr),
                cw,
                extra_pad + padding.top,
                depth + 1,
            )?;
            return Ok(((padding.vertical() + child_h).max(box_min), fb));
        }
        self.column_initial_fit_height(attr, children, w, extra_pad, depth)
    }

    fn raw_block_fit_height(&mut self, b: &(Format, Text), w: f64, lh: f64) -> Result<(f64, bool)> {
        let (format, text) = b;
        if !latex_boundary::is_latex(&format.0) {
            return Ok((0.0, false));
        }
        let items = latex_boundary::parse(text, self.s.font_size);
        let unsupported = items.iter().any(|item| match item {
            Tex::Env { .. } | Tex::Unknown(_) => true,
            Tex::Package { name, .. } => !latex_boundary::is_supported_package(name),
            _ => false,
        });
        if unsupported && self.s.compile_fragments {
            return Ok((lh, false));
        }
        let mut pieces = Vec::new();
        let base = self.style(self.s.font_size);
        for item in items {
            match item {
                Tex::Run(run) => {
                    let mut style = base;
                    style.bold = run.bold;
                    style.italic = run.italic;
                    style.mono = run.mono;
                    style.family = None;
                    self.words(&mut pieces, &run.text, &style)?;
                }
                Tex::Break => pieces.push(Piece::Break),
                Tex::PageBreak => {
                    if has_visible_piece(&pieces) {
                        break;
                    }
                    return Ok((0.0, true));
                }
                Tex::VSpace(pts) => {
                    if has_visible_piece(&pieces) {
                        break;
                    }
                    if pts > 0.0 {
                        return Ok((pts, false));
                    }
                }
                Tex::Package { .. } | Tex::Define { .. } | Tex::Env { .. } | Tex::Unknown(_) => {}
            }
        }
        if !has_visible_piece(&pieces) {
            Ok((0.0, false))
        } else {
            let lines = self
                .wrap_prose(&pieces, w, self.s.font_size, Align::Left)?
                .len();
            Ok((if lines >= 2 { 2.0 * lh } else { lh }, false))
        }
    }
}
