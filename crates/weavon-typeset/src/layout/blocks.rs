use super::*;

/// Returns `true` for a character of a right-to-left script.
/// Tells whether `pieces` contains at least one visible text or checkbox item,
/// matching `Layout::raw_text`.
pub(super) fn has_visible_piece(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| {
        matches!(
            piece,
            Piece::Text(..) | Piece::Checkbox(..) | Piece::Ruby(_) | Piece::TocPage(..)
        )
    })
}

struct ParaContext<'a> {
    rule: Option<&'a BoxRule>,
    outer_id: &'a str,
    margin_bottom: Option<f64>,
    framed: bool,
    handle_page_and_dir: bool,
    inline_bg: Option<Rgb>,
}

impl<'d> Layout<'d, '_> {
    pub(super) fn block_page_property(&self, block: &Block) -> Option<Option<String>> {
        if let Some((attr, inner, _)) = unwrap_wrapper_para(block) {
            let rule = self.paragraph_box_rule_for(inner, Some(attr));
            return rule.page.or_else(|| self.s.sheet.para.page.clone());
        }
        match block {
            Block::Div(b) => self.resolve_div_style(&b.0).page,
            Block::Para(_) | Block::Plain(_) => {
                let rule = self.paragraph_box_rule(block);
                rule.page.or_else(|| self.s.sheet.para.page.clone())
            }
            Block::Header(b) => {
                let index = usize::try_from(b.0.clamp(1, 6)).unwrap_or(1) - 1;
                let tag = match index {
                    0 => "h1",
                    1 => "h2",
                    2 => "h3",
                    3 => "h4",
                    4 => "h5",
                    _ => "h6",
                };
                let rule = self.resolve_element_box_rule(tag, &b.1);
                rule.page
                    .or_else(|| self.s.sheet.headings[index].page.clone())
            }
            _ => None,
        }
    }

    pub(super) fn paragraph_margin_top(&self, rule: Option<&BoxRule>, size: f64) -> Option<f64> {
        rule.and_then(|rule| rule.margin_top)
            .map(|margin| margin.resolve(size, self.s.font_size))
            .or_else(|| {
                self.s
                    .sheet
                    .para
                    .margin_top
                    .map(|margin| margin.resolve(size))
            })
    }

    pub(super) fn paragraph_margin_bottom(&self, rule: Option<&BoxRule>, size: f64) -> Option<f64> {
        rule.and_then(|rule| rule.margin_bottom)
            .map(|margin| margin.resolve(size, self.s.font_size))
            .or_else(|| {
                self.s
                    .sheet
                    .para
                    .margin_bottom
                    .map(|margin| margin.resolve(size))
            })
    }

    pub(super) fn refresh_content_box(&mut self) -> (f64, f64) {
        let (x, w) = self.content_box();
        self.x_ref_left = x;
        self.w_ref = w;
        (x, w)
    }

    pub(super) fn blocks(
        &mut self,
        blocks: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        for (idx, block) in blocks.iter().enumerate() {
            if self.is_hidden_block(block) {
                continue;
            }
            self.following = blocks.get(idx + 1..).unwrap_or_default();
            self.restore_page_name(block)?;
            let (br_before, br_inside, br_after) = self.block_breaks(block);
            if br_before.is_some() {
                self.apply_break_before(br_before)?;
            }
            if let Some(section) = self.s.source.section_start(block) {
                self.start_section(section);
            }
            let mut page_before = None;
            let (mut bx, mut bw) = if depth == 0 {
                page_before = self.start_page_group(self.block_page_property(block).as_ref())?;
                self.refresh_content_box()
            } else {
                (x, w)
            };
            let source = &self.s.source;
            for blank in source.lead(block) {
                match blank {
                    BlankLine::Space(height) => {
                        self.flush_gap();
                        self.y = (self.y - height).max(self.content_bottom());
                    }
                    BlankLine::Boxed(format) => self.empty_paragraph(**format, bx, bw)?,
                }
            }
            if !source.block(block).is_some_and(|format| format.joined) {
                self.box_end = None;
            }
            let meas_w = self.effective_width(bx, bw);
            let joined = self.joined_height(blocks, idx, meas_w, depth, (br_inside, br_after))?;
            if let Some(height) = joined {
                self.ensure_keep_together(height)?;
                self.keep_in_column(height);
                if depth == 0 {
                    (bx, bw) = self.refresh_content_box();
                }
            }
            self.block(block, bx, bw, depth)?;
            self.end_page_group(page_before);
            if br_after == Some(BreakAfter::Page)
                && idx + 1 < blocks.len()
                && !self.at_physical_page_top()
            {
                self.new_physical_page()?;
                self.pending_gap = 0.0;
            }
        }
        Ok(())
    }

    pub(super) fn para_style(&mut self, size: f64, source: Option<BlockFormat>) -> RunStyle {
        let mut style = self.style_in(size, source.and_then(|format| format.font));
        if let Some(format) = source {
            style.color = format.color.unwrap_or(style.color);
            style.bold |= format.bold;
            style.italic |= format.italic;
        }
        style
    }

    pub(super) fn block(&mut self, block: &'d Block, x: f64, w: f64, depth: usize) -> Result<()> {
        self.ctx.check_deadline()?;
        if self.is_hidden_block(block) {
            return Ok(());
        }
        let size = self.s.font_size;
        let lh = self.body_lh();
        if depth > self.max_depth {
            let style = self.style(size);
            let mut pieces = Vec::new();
            self.words(
                &mut pieces,
                &stringify_blocks(slice::from_ref(block)),
                &style,
            )?;
            let gap = self.para_gap();
            return self.tagged("P", |layout| {
                layout.paragraph(&pieces, x, w, size, lh, Align::Left, gap)
            });
        }
        if self.marker.is_some()
            && !matches!(block, Block::Para(_) | Block::Plain(_))
            && unwrap_wrapper_para(block).is_none()
        {
            self.place_marker()?;
        }
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => {
                self.paragraph_block(block, inlines, x, w, depth)?;
            }
            Block::LineBlock(_) => {
                let style = self.style(size);
                self.tagged("P", |layout| {
                    let pieces = layout.flow(slice::from_ref(block), &style, depth)?;
                    let gap = layout.para_gap();
                    layout.paragraph(&pieces, x, w, size, lh, Align::Start, gap)
                })?;
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                self.tagged("Code", |layout| layout.code_block(attr, text, x, w))?;
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                self.raw_block(&format.0, text, x, w)?
            }
            Block::BlockQuote(children) => {
                let word = children.first().and_then(|c| self.s.source.block(c));
                self.tagged("BlockQuote", |layout| {
                    if word.is_some() {
                        return layout.blocks(children, x, w, depth + 1);
                    }
                    layout.begin_frame(FrameKind::Quote, x, w, 2.0 * lh)?;
                    let (cx, cw) = indent(x, w, 14.0);
                    layout.blocks(children, cx, cw, depth + 1)?;
                    layout.end_frame();
                    Ok(())
                })?;
            }
            Block::OrderedList(b) => {
                let (attributes, items) = &**b;
                let entries: Vec<(ListBody<'d>, MarkerKind)> = items
                    .iter()
                    .zip(ordered_markers(attributes, items.len()))
                    .map(|(item, marker)| (ListBody::Blocks(item), MarkerKind::Text(marker)))
                    .collect();
                let list_node = self.css_tree.node_for_block(block);
                self.list(items, entries, x, w, depth, list_node)?;
            }
            Block::BulletList(items) => {
                let bullet = if self.list_depth.is_multiple_of(2) {
                    "\u{2022}"
                } else {
                    "\u{2013}"
                };
                let entries: Vec<(ListBody<'d>, MarkerKind)> = items
                    .iter()
                    .map(|item| match split_task_item(item) {
                        Some((checkbox, rest_str, rest_inlines, is_plain)) => (
                            ListBody::Task {
                                rest_str,
                                rest_inlines,
                                is_plain,
                                tail: item.get(1..).unwrap_or(&[]),
                            },
                            MarkerKind::Checkbox(checkbox),
                        ),
                        None => (ListBody::Blocks(item), MarkerKind::Text(bullet.to_owned())),
                    })
                    .collect();
                let list_node = self.css_tree.node_for_block(block);
                self.list(items, entries, x, w, depth, list_node)?;
            }
            Block::DefinitionList(items) => {
                self.tags.begin("L");
                for (term, definitions) in items {
                    self.tags.begin("LI");
                    let mut style = self.style(size);
                    style.bold = true;
                    self.tagged("Lbl", |layout| {
                        let mut pieces = Vec::new();
                        layout.inlines(term, &style, 0, &mut pieces)?;
                        layout.paragraph(&pieces, x, w, size, lh, Align::Start, size * 0.2)
                    })?;
                    let (cx, cw) = indent(x, w, 18.0);
                    self.tagged("LBody", |layout| {
                        for definition in definitions {
                            layout.blocks(definition, cx, cw, depth + 1)?;
                        }
                        Ok(())
                    })?;
                    self.tags.end();
                    let gap = self.para_gap();
                    self.gap(gap);
                }
                self.tags.end();
            }
            Block::Header(b) => {
                let (level, attr, inlines) = &**b;
                let page = self.block_page_property(block);
                let page_before = self.start_page_group(page.as_ref())?;
                let mut source = self.s.source.block(block).copied();
                let (x, w) = self.source_frame(source.as_mut(), x, w);
                self.heading(*level, attr, inlines, source, x, w)?;
                self.end_page_group(page_before);
            }
            Block::HorizontalRule => match self.s.source.block(block).copied() {
                Some(format) => self.empty_paragraph(format, x, w)?,
                None => self.horizontal_rule(x, w, size)?,
            },
            Block::Table(table) => {
                self.tagged("Table", |layout| layout.table(table, x, w, depth))?
            }
            Block::Figure(b) => {
                let (attr, caption, children) = &**b;
                let fig_idx = self.figure_counter;
                self.figure_counter += 1;
                self.flush_gap();
                let sx = self.shift_x(x);
                self.anchor_here(&attr.id, sx);
                if attr.id.is_empty() {
                    self.anchor_here(&cat_u("__weavon_lof_", fig_idx as u64, ""), sx);
                }
                let caption_above = self.s.figure_caption_position == CaptionPosition::CaptionAbove;
                self.tagged("Div", |layout| {
                    if caption_above && !caption.long.is_empty() {
                        layout.caption(&caption.long, x, w, depth)?;
                    }
                    let outer =
                        std::mem::replace(&mut layout.figure_caption, caption_alt(&caption.long));
                    layout.blocks(children, x, w, depth + 1)?;
                    layout.figure_caption = outer;
                    if !caption_above && !caption.long.is_empty() {
                        layout.caption(&caption.long, x, w, depth)?;
                    }
                    Ok(())
                })?;
            }
            Block::Div(b) => {
                if let Some((attr, inner, inlines)) = unwrap_wrapper_para(block) {
                    self.wrapper_paragraph(attr, inner, inlines, (x, w), depth, false)?;
                } else {
                    let (attr, children) = &**b;
                    self.div(attr, children, x, w, depth)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn wrapper_paragraph(
        &mut self,
        attr: &Attr,
        inner: &'d Block,
        inlines: &'d [Inline],
        (x, w): (f64, f64),
        depth: usize,
        defer_box_frame: bool,
    ) -> Result<Option<Frame>> {
        let style = self.resolve_wrapper_para_style(attr, inner);
        if style.display.or(self.s.sheet.para.display) == Some(Display::None) {
            return Ok(None);
        }
        let page = style
            .page
            .clone()
            .or_else(|| self.s.sheet.para.page.clone());
        let page_before = self.start_page_group(page.as_ref())?;
        let para_dir = style.direction.or_else(|| {
            if self.effective_dir().is_none()
                && let [Inline::Span(b)] = inlines
            {
                attr_direction(&b.0)
            } else {
                None
            }
        });
        if let Some(d) = para_dir {
            self.dir_stack.push(d);
        }
        let result =
            if let Some(callout) = Callout::from_block(&Block::div(attr.clone(), Vec::new())) {
                if self.marker.is_some() {
                    self.place_marker()?;
                }
                self.callout(&callout, slice::from_ref(inner), x, w, depth)
                    .map(|()| None)
            } else {
                self.styled_wrapper_paragraph(
                    attr,
                    inner,
                    inlines,
                    &style,
                    (x, w),
                    depth,
                    defer_box_frame,
                )
            };
        self.end_page_group(page_before);
        if para_dir.is_some() {
            self.dir_stack.pop();
        }
        result
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "styled wrapper paragraph needs attributes, inner block, style, geometry, depth and deferred frame flag"
    )]
    fn styled_wrapper_paragraph(
        &mut self,
        attr: &Attr,
        inner: &'d Block,
        inlines: &'d [Inline],
        style: &DivStyle,
        (x, w): (f64, f64),
        depth: usize,
        defer_box_frame: bool,
    ) -> Result<Option<Frame>> {
        if style.has_box() && self.marker.is_some() {
            self.place_marker()?;
        }
        let pushed = self.push_div_mods(attr, style, true);
        let own_size = self.inherited_font_size(self.s.font_size);
        let margin_top = style
            .margin_top
            .or_else(|| self.s.sheet.para.margin_top.map(|m| m.resolve(own_size)));
        let margin_bottom = style
            .margin_bottom
            .or_else(|| self.s.sheet.para.margin_bottom.map(|m| m.resolve(own_size)));
        if let Some(mt) = margin_top {
            self.gap(mt);
        }
        let multicol = self.can_flow_columns(style, w);
        if style.has_box() || multicol {
            self.flush_gap();
        }
        if multicol
            && let Err(err) = self.ensure_section_start_with(style, w, |layout, width| {
                let (h, _) = layout.inner_para_fit_height(inner, inlines, width, 0.0)?;
                Ok(h)
            })
        {
            self.mods.truncate(self.mods.len().saturating_sub(pushed));
            return Err(err);
        }
        let start_page = self.page;
        let start_col = self.col;
        let (cx, cw, framed) = if style.has_box() {
            self.open_div_box(attr, style, x, w, None, pushed)?
        } else {
            (x, w, false)
        };
        if let Some(sets) = &style.string_set {
            let page = self.page_index();
            let at_top = self.at_physical_page_top();
            let text = stringify(inlines);
            self.record_string_sets(sets, page, "p", attr, &text, at_top);
        }
        let outer_id = if framed { "" } else { attr.id.as_str() };
        let para_ctx = ParaContext {
            rule: None,
            outer_id,
            margin_bottom,
            framed,
            handle_page_and_dir: false,
            inline_bg: style.inline_bg,
        };
        let result = if multicol {
            let para_gap = self.para_gap();
            self.flow_columns_with(
                style,
                cx,
                cw,
                |layout, width| {
                    let (h, _) = layout.measure_para_body(inner, inlines, width, None, para_gap)?;
                    Ok(h)
                },
                |layout, col_x, col_w| {
                    layout.render_paragraph(inner, inlines, para_ctx, (col_x, col_w), depth)
                },
            )
        } else {
            self.render_paragraph(inner, inlines, para_ctx, (cx, cw), depth)
        };
        let mut deferred = None;
        if framed {
            self.pending_gap = 0.0;
            if let Some(frame) = self.frames.pop() {
                self.y -= frame.kind.pad_bottom();
                if defer_box_frame && self.page == start_page && self.col == start_col {
                    deferred = Some(frame);
                } else {
                    self.draw_frame(frame, frame.top, self.y);
                }
            }
            if !defer_box_frame {
                let gap = margin_bottom.unwrap_or_else(|| self.para_gap());
                self.gap(gap);
            }
        }
        self.mods.truncate(self.mods.len().saturating_sub(pushed));
        result?;
        Ok(deferred)
    }

    fn paragraph_block(
        &mut self,
        block: &'d Block,
        inlines: &'d [Inline],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        let rule = self.paragraph_box_rule(block);
        let source = self.s.source.block(block).copied();
        let (size, _, _) = self.paragraph_metrics_with(Some(&rule), source.as_ref());
        if let Some(margin_top) = self.paragraph_margin_top(Some(&rule), size) {
            self.gap(margin_top);
        }
        let margin_bottom = self.paragraph_margin_bottom(Some(&rule), size);
        self.render_paragraph(
            block,
            inlines,
            ParaContext {
                rule: Some(&rule),
                outer_id: "",
                margin_bottom,
                framed: false,
                handle_page_and_dir: true,
                inline_bg: None,
            },
            (x, w),
            depth,
        )
    }

    fn render_paragraph(
        &mut self,
        block: &'d Block,
        inlines: &'d [Inline],
        ctx: ParaContext<'_>,
        (x, w): (f64, f64),
        depth: usize,
    ) -> Result<()> {
        let mut source = self.s.source.block(block).copied();
        let (x, w) = self.source_frame(source.as_mut(), x, w);
        let (size, lh, align) = self.paragraph_metrics_with(ctx.rule, source.as_ref());
        self.pending_gap += source.map_or(0.0, |f| f.before);
        let default_gap = match source {
            Some(format) => format.after,
            None if matches!(block, Block::Plain(_)) => size * 0.25,
            None => self.para_gap(),
        };
        let gap = if ctx.framed {
            0.0
        } else {
            ctx.margin_bottom.unwrap_or(default_gap)
        };
        let page_before = if ctx.handle_page_and_dir {
            let page = ctx
                .rule
                .and_then(|rule| rule.page.clone())
                .or_else(|| self.s.sheet.para.page.clone());
            self.start_page_group(page.as_ref())?
        } else {
            None
        };
        self.drawn_para_format = source;
        if let Some((img_attr, alt, target)) = single_image(inlines)
            && self.figure_image(img_attr, alt, target, ctx.outer_id, (x, w), depth)?
        {
            self.drawn_para_format = None;
            if !ctx.framed {
                self.gap(gap);
            }
            self.end_page_group(page_before);
            return Ok(());
        }
        if !ctx.outer_id.is_empty() {
            self.flush_gap();
            let sx = self.shift_x(x);
            self.anchor_here(ctx.outer_id, sx);
        }
        let mut style = self.para_style(size, source);
        if let Some(rule) = ctx.rule {
            self.apply_box_text(rule, &mut style);
        } else if let Some(bg) = ctx.inline_bg {
            style.bg = Some(bg);
        }
        let inline_block = self.css_tree.node_for_block(block);
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        self.label_indent(source.as_mut(), block, &style)?;
        self.drawn_para_format = source;
        let para_dir = if ctx.handle_page_and_dir {
            ctx.rule.and_then(|rule| rule.direction).or_else(|| {
                if self.effective_dir().is_none()
                    && let [Inline::Span(b)] = inlines
                {
                    attr_direction(&b.0)
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some(d) = para_dir {
            self.dir_stack.push(d);
        }
        let boxed = source.filter(BlockFormat::boxed);
        let result = self.tagged("P", |layout| {
            if boxed.is_none()
                && let Some(prose) = layout.as_prose(inlines)?
            {
                return layout.prose(prose, &style, x, w, size, lh, align, gap);
            }
            let mut pieces = Vec::new();
            layout.inlines(inlines, &style, 0, &mut pieces)?;
            if let Some(format) = &boxed {
                layout.open_box(format, x, w, 2.0 * lh)?;
            }
            layout.paragraph(&pieces, x, w, size, lh, align, gap)?;
            if let Some(format) = &boxed {
                layout.close_box(format);
            }
            Ok(())
        });
        self.inline_block = prev_inline_block;
        self.drawn_para_format = None;
        self.end_page_group(page_before);
        if para_dir.is_some() {
            self.dir_stack.pop();
        }
        result
    }

    pub(super) fn source_frame(
        &self,
        source: Option<&mut BlockFormat>,
        x: f64,
        w: f64,
    ) -> (f64, f64) {
        let Some(format) = source else {
            return (x, w);
        };
        let (_, _, start, width) = format.frame(x, w);
        let left = start.max(0.0);
        let right = (start + width).min(self.page_geom(self.page).width);
        format.first_line = format.first_line.max(-left);
        (left, right - left)
    }

    fn empty_paragraph(&mut self, mut format: BlockFormat, x: f64, w: f64) -> Result<()> {
        let (x, w) = self.source_frame(Some(&mut format), x, w);
        let lh = format.line_height();
        self.pending_gap += format.before;
        self.open_box(&format, x, w, lh)?;
        self.y -= lh;
        self.close_box(&format);
        self.gap(format.after);
        self.check_size()
    }

    fn horizontal_rule(&mut self, x: f64, w: f64, size: f64) -> Result<()> {
        self.flush_gap();
        self.ensure(size)?;
        self.y -= size * 0.5;
        let y = self.y;
        let rx = self.shift_x(x);
        let ew = self.effective_width(x, w);
        line_to(self.fg(Mark::Artifact), RULE, 0.6, rx, y, rx + ew);
        self.y -= size * 0.5;
        let gap = self.para_gap();
        self.gap(gap);
        Ok(())
    }

    pub(super) fn raw_block(&mut self, format: &str, text: &str, x: f64, w: f64) -> Result<()> {
        if inline_html::is_html(format) {
            let trimmed = text.trim_start();
            if !trimmed.starts_with("<!--") && !trimmed.to_ascii_lowercase().starts_with("<style") {
                let names = inline_html::tag_names(text);
                if names.is_empty() {
                    self.html_ignored.push("html".into());
                }
                self.html_ignored.extend(names);
            }
            return Ok(());
        }
        if !latex_boundary::is_latex(format) {
            return Ok(());
        }
        let items = latex_boundary::parse(text, self.s.font_size);
        let unsupported = items.iter().any(|item| match item {
            Tex::Env { .. } | Tex::Unknown(_) => true,
            Tex::Package { name, .. } => !latex_boundary::is_supported_package(name),
            _ => false,
        });
        if unsupported && self.s.compile_fragments {
            match self.fragment(text, x, w)? {
                None => return Ok(()),
                Some(reason) => self.defer(
                    Diagnostic::warning(
                        "W_PDF_FRAGMENT_FAILED",
                        message(cold_tables::FRAGMENT_FAILED, &[&reason]),
                    )
                    .with_help(cold_tables::text(cold_tables::FRAGMENT_HELP)),
                ),
            }
        }
        let mut unknown = Vec::new();
        let mut pieces = Vec::new();
        let base = self.style(self.s.font_size);
        for item in items {
            match item {
                Tex::Run(run) => {
                    let mut style = base.clone();
                    style.bold = run.bold;
                    style.italic = run.italic;
                    style.mono = run.mono;
                    style.family = None;
                    self.words(&mut pieces, &run.text, &style)?;
                }
                Tex::Break => pieces.push(Piece::Break),
                Tex::PageBreak | Tex::VSpace(_) => {
                    self.raw_text(&mut pieces, x, w)?;
                    match item {
                        Tex::PageBreak => {
                            if !self.at_top() {
                                self.new_page()?;
                            }
                            self.pending_gap = 0.0;
                        }
                        Tex::VSpace(points) => {
                            self.flush_gap();
                            if !self.at_top() {
                                self.y -= points.min(self.y - self.content_bottom()).max(0.0);
                            }
                        }
                        _ => {}
                    }
                }
                Tex::Package { name, .. } => {
                    if !latex_boundary::is_supported_package(&name) {
                        let fallback = if self.s.compile_fragments {
                            "document"
                        } else {
                            "fragment"
                        };
                        self.defer(
                            Diagnostic::warning(
                                "W_PDF_LATEX_PACKAGE_UNSUPPORTED",
                                message(cold_tables::PACKAGE_UNSUPPORTED, &[&name]),
                            )
                            .with_help(message(cold_tables::PACKAGE_HELP, &[fallback])),
                        );
                    }
                }
                Tex::Define { .. } => {}
                Tex::Env { name, .. } => unknown.push(cat3("begin{", &name, "}")),
                Tex::Unknown(name) => unknown.push(name),
            }
        }
        self.raw_text(&mut pieces, x, w)?;
        self.unsupported_latex(unknown);
        Ok(())
    }

    /// Draws the text of raw LaTeX as a paragraph.
    pub(super) fn raw_text(&mut self, pieces: &mut Vec<Piece>, x: f64, w: f64) -> Result<()> {
        if !has_visible_piece(pieces) {
            pieces.clear();
            return Ok(());
        }
        let pieces = std::mem::take(pieces);
        let (size, lh, gap) = (self.s.font_size, self.body_lh(), self.para_gap());
        self.tagged("P", |layout| {
            layout.paragraph(&pieces, x, w, size, lh, Align::Left, gap)
        })
    }

    /// Compiles raw LaTeX as a standalone fragment and places its first
    /// page as a vector figure. Returns the reason when it fails.
    pub(super) fn fragment(&mut self, source: &str, x: f64, w: f64) -> Result<Option<String>> {
        self.ctx.check_deadline()?;
        let graphic = match self.graphics.fragment(self.ctx, source) {
            Ok(graphic) => graphic,
            Err(reason) => return Ok(Some(reason)),
        };
        let style = self.style(self.s.font_size);
        let piece = ImagePiece {
            image: ImageView::full(graphic.index),
            width: graphic.natural.0,
            height: graphic.natural.1,
            alt: ImageAlt::Text(source_alt(source)),
            style: self.ts.intern(&style)?,
            size: style.font_size(),
            align: None,
            baseline: None,
        };
        self.tagged("Div", |layout| layout.block_image(&piece, x, w))?;
        let gap = self.para_gap();
        self.gap(gap);
        Ok(None)
    }
}
