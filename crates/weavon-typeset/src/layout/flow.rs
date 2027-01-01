use super::*;

impl<'d> Layout<'d, '_> {
    /// Flattens the blocks of a table cell or a term into one text flow,
    /// preserving monospace code blocks, list markers and line breaks, block
    /// quotes, definition lists, and multi-paragraph cells.
    pub(super) fn flow(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        depth: usize,
    ) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        self.flow_into(blocks, style, depth, &mut out, false)?;
        Ok(out)
    }

    pub(super) fn flow_into(
        &mut self,
        blocks: &'d [Block],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<bool> {
        if depth > self.max_depth {
            let start = out.len();
            self.words(out, &stringify_blocks(blocks), style)?;
            return Ok(out.len() > start);
        }
        let mut emitted = false;
        for block in blocks {
            if self.is_hidden_block(block) {
                continue;
            }
            let before = out.len();
            if emitted {
                out.push(Piece::Break);
            }
            let content_start = out.len();
            if !measure {
                let id = match block {
                    Block::CodeBlock(b) => b.0.id.as_str(),
                    Block::Header(b) => b.1.id.as_str(),
                    Block::Div(b) => b.0.id.as_str(),
                    Block::Figure(b) => b.0.id.as_str(),
                    Block::Table(table) => table.attr.id.as_str(),
                    _ => "",
                };
                if !id.is_empty() {
                    out.push(Piece::Anchor(id.to_owned()));
                }
            }
            let block_emitted = match block {
                Block::Plain(_) | Block::Para(_) => {
                    self.flow_paragraph(block, style, depth, out, measure)?
                }
                Block::LineBlock(lines) => {
                    for (number, line) in lines.iter().enumerate() {
                        if number > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(line, style, depth + 1, out, measure)?;
                    }
                    true
                }
                Block::CodeBlock(b) => {
                    let (attr, text) = &**b;
                    self.flow_code_block(attr, text, style, out)?;
                    true
                }
                Block::BulletList(items) => {
                    let node = self.css_tree.node_for_block(block);
                    self.flow_bullet_list(items, node, style, depth, out, measure)?;
                    !items.is_empty()
                }
                Block::OrderedList(_) => {
                    self.flow_ordered_list(block, style, depth, out, measure)?
                }
                Block::BlockQuote(children) => {
                    let mut qstyle = *style;
                    qstyle.italic = true;
                    qstyle.color = MUTED;
                    self.words(out, "\u{2502}", &qstyle)?;
                    out.push(Piece::Space(self.ts.intern(&qstyle)?));
                    self.flow_into(children, &qstyle, depth + 1, out, measure)?;
                    true
                }
                Block::DefinitionList(items) => {
                    let mut term_style = *style;
                    term_style.bold = true;
                    for (item_idx, (term, definitions)) in items.iter().enumerate() {
                        if item_idx > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(term, &term_style, depth + 1, out, measure)?;
                        for def in definitions {
                            out.push(Piece::Break);
                            self.flow_into(def, style, depth + 1, out, measure)?;
                        }
                    }
                    !items.is_empty()
                }
                Block::Header(_) => self.flow_header(block, style, depth, out, measure)?,
                Block::Div(b) => {
                    if let Some((attr, inner, inlines)) = unwrap_wrapper_para(block) {
                        let rule = self.paragraph_box_rule_for(inner, Some(attr));
                        let mut para_style = *style;
                        self.apply_classes(attr, &mut para_style);
                        self.apply_inline_box_style(&rule, &mut para_style);
                        let inline_block = self.css_tree.node_for_block(inner);
                        let prev_inline_block =
                            std::mem::replace(&mut self.inline_block, inline_block);
                        let result =
                            self.inline_pieces(inlines, &para_style, depth + 1, out, measure);
                        self.inline_block = prev_inline_block;
                        result?;
                        true
                    } else {
                        let (attr, children) = &**b;
                        self.flow_div(attr, children, style, depth, out, measure)?
                    }
                }
                Block::Figure(b) => {
                    let (_, caption, children) = &**b;
                    self.flow_into(children, style, depth + 1, out, measure)?;
                    if !caption.long.is_empty() {
                        out.push(Piece::Break);
                        self.flow_into(&caption.long, style, depth + 1, out, measure)?;
                    }
                    true
                }
                Block::HorizontalRule => {
                    self.words(out, "---", style)?;
                    true
                }
                Block::RawBlock(b) => {
                    let (format, text) = &**b;
                    if !measure && inline_html::is_html(&format.0) {
                        let trimmed = text.trim_start();
                        if !trimmed.starts_with("<!--")
                            && !trimmed.to_ascii_lowercase().starts_with("<style")
                        {
                            self.html_ignored.extend(inline_html::tag_names(text));
                        }
                    }
                    false
                }
                other => {
                    let text = stringify_blocks(slice::from_ref(other));
                    if !text.trim().is_empty() {
                        self.words(out, &text, style)?;
                        true
                    } else {
                        false
                    }
                }
            };
            if block_emitted {
                emitted = true;
            } else if content_start > before {
                out.remove(before);
            }
        }
        Ok(emitted)
    }

    fn flow_paragraph(
        &mut self,
        block: &'d Block,
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<bool> {
        let (Block::Plain(inlines) | Block::Para(inlines)) = block else {
            return Ok(false);
        };
        let rule = self.paragraph_box_rule(block);
        let mut para_style = *style;
        self.apply_inline_box_style(&rule, &mut para_style);
        let inline_block = self.css_tree.node_for_block(block);
        let item_pseudo = self
            .item_pseudo_for(block)
            .map(|(before, after)| (before.to_vec(), after.to_vec()));
        if let Some((before, _)) = &item_pseudo {
            out.extend(before.iter().cloned());
        }
        self.emit_node_pseudo(
            inline_block,
            LinkPseudoPos::Before,
            &para_style,
            out,
            measure,
        )?;
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        let result = self.inline_pieces(inlines, &para_style, depth + 1, out, measure);
        self.inline_block = prev_inline_block;
        result?;
        self.emit_node_pseudo(
            inline_block,
            LinkPseudoPos::After,
            &para_style,
            out,
            measure,
        )?;
        if let Some((_, after)) = &item_pseudo {
            out.extend(after.iter().cloned());
        }
        Ok(true)
    }

    fn flow_ordered_list(
        &mut self,
        block: &'d Block,
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<bool> {
        let Block::OrderedList(b) = block else {
            return Ok(false);
        };
        let (attributes, items) = &**b;
        let node = self.css_tree.node_for_block(block);
        let list_rule = node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let mut list_style = *style;
        self.apply_inline_box_style(&list_rule, &mut list_style);
        let markers = ordered_markers_with(attributes, items.len(), list_rule.list_style);
        let mut emitted = 0usize;
        for (item, marker) in items.iter().zip(markers) {
            let li_node = self.css_tree.node_for_item(item);
            let li_rule = li_node
                .map(|node| self.resolve_node_rule(node))
                .unwrap_or_default();
            if li_rule.display == Some(Display::None) {
                continue;
            }
            let mut item_style = list_style;
            self.apply_inline_box_style(&li_rule, &mut item_style);
            if emitted > 0 {
                out.push(Piece::Break);
            }
            if !marker.is_empty() {
                self.words(out, &marker, &item_style)?;
                out.push(Piece::Space(self.ts.intern(&item_style)?));
            }
            let (before, after) = self.li_pseudo_pieces(li_node, &item_style)?;
            self.set_item_pseudo(item, before, after);
            let result = self.flow_into(item, &item_style, depth + 1, out, measure);
            self.clear_item_pseudo(item);
            result?;
            emitted += 1;
        }
        Ok(emitted > 0)
    }

    fn flow_header(
        &mut self,
        block: &'d Block,
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<bool> {
        let Block::Header(b) = block else {
            return Ok(false);
        };
        let (level, attr, inlines) = &**b;
        let (_, tag) = heading_tag(*level);
        let rule = self.resolve_element_box_rule(tag, attr);
        let mut hstyle = *style;
        hstyle.bold = true;
        self.apply_inline_box_style(&rule, &mut hstyle);
        let inline_block = self.css_tree.node_for_attr(attr);
        self.emit_node_pseudo(inline_block, LinkPseudoPos::Before, &hstyle, out, measure)?;
        let prev_inline_block = std::mem::replace(&mut self.inline_block, inline_block);
        let result = self.inline_pieces(inlines, &hstyle, depth + 1, out, measure);
        self.inline_block = prev_inline_block;
        result?;
        self.emit_node_pseudo(inline_block, LinkPseudoPos::After, &hstyle, out, measure)?;
        Ok(true)
    }

    fn flow_code_block(
        &mut self,
        attr: &Attr,
        text: &str,
        style: &RunStyle,
        out: &mut Vec<Piece>,
    ) -> Result<()> {
        let rule = self.resolve_element_box_rule("pre", attr);
        let highlighted = self.highlight_code_lines(attr, text)?;
        let mut code_style = *style;
        code_style.mono = true;
        if let Some(font_size) = rule.font_size {
            let parent = code_style.size * code_style.scale;
            let resolved = font_size.resolve(parent).clamp(1.0, 144.0);
            if code_style.size > 0.0 {
                code_style.scale = (resolved / code_style.size).max(0.01);
            }
        } else {
            code_style.scale *= 0.92;
        }
        let (hl_style_opt, mut cell_bg) = match (&highlighted, &self.s.highlight_style) {
            (Some(_), Some(hl)) if self.mods.is_empty() => {
                let bg = hl.background_color.map(hl_color_to_rgb);
                let dark_bg = bg.filter(|&c| is_dark_rgb(c));
                code_style.color = hl.default_color.map(hl_color_to_rgb).unwrap_or(CODE_TEXT);
                if dark_bg.is_some() {
                    code_style.bg = dark_bg;
                }
                (Some(hl), dark_bg)
            }
            _ => {
                code_style.color = CODE_TEXT;
                (None, None)
            }
        };
        if let Some(color) = rule.color {
            code_style.color = color;
        }
        if let Some(fill) = rule.fill {
            code_style.bg = fill;
            cell_bg = fill;
        }
        self.apply_code_rule_text(&rule, &mut code_style);
        let base_id = self.ts.intern(&code_style)?;
        let expand_chunk = |raw: &str| -> String {
            raw.trim_end_matches('\r')
                .replace('\t', "    ")
                .chars()
                .filter(|c| !c.is_control())
                .collect()
        };
        if let (Some(lines), Some(hl_style)) = (highlighted, hl_style_opt) {
            let mut token_styles = [None; TokenType::ALL.len()];
            for (line_idx, source_line) in lines.iter().enumerate() {
                if line_idx > 0 {
                    out.push(Piece::Break);
                }
                let mut at_line_start = true;
                for (tt, raw_tok) in source_line {
                    let expanded = expand_chunk(raw_tok);
                    if expanded.is_empty() {
                        continue;
                    }
                    let tok_style = token_run_style(&code_style, hl_style, *tt, cell_bg);
                    let slot = &mut token_styles[*tt as usize];
                    let tok_id = match *slot {
                        Some(id) => id,
                        None => {
                            let id = self.ts.intern(&tok_style)?;
                            *slot = Some(id);
                            id
                        }
                    };
                    let mut rest = expanded.as_str();
                    if at_line_start {
                        let leading_spaces = rest.bytes().take_while(|&b| b == b' ').count();
                        if leading_spaces > 0 {
                            out.push(Piece::Text("\u{00A0}".repeat(leading_spaces), tok_id));
                            rest = str_from(rest, leading_spaces);
                        }
                        if !rest.is_empty() {
                            at_line_start = false;
                        }
                    }
                    if !rest.is_empty() {
                        self.words(out, rest, &tok_style)?;
                    }
                }
            }
        } else {
            for (line_idx, raw_line) in text.split('\n').enumerate() {
                if line_idx > 0 {
                    out.push(Piece::Break);
                }
                let expanded = expand_chunk(raw_line);
                if expanded.is_empty() {
                    continue;
                }
                // Preserve leading indentation with non-breaking spaces so wrapping keeps it.
                let leading_spaces = expanded.bytes().take_while(|&b| b == b' ').count();
                if leading_spaces > 0 {
                    out.push(Piece::Text("\u{00A0}".repeat(leading_spaces), base_id));
                }
                let rest = str_from(&expanded, leading_spaces);
                if !rest.is_empty() {
                    self.words(out, rest, &code_style)?;
                }
            }
        }
        Ok(())
    }

    fn flow_bullet_list(
        &mut self,
        items: &'d [Vec<Block>],
        list_node: Option<u32>,
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let list_rule = list_node
            .map(|node| self.resolve_node_rule(node))
            .unwrap_or_default();
        let bullet = bullet_marker(list_rule.list_style, depth);
        let mut list_style = *style;
        self.apply_inline_box_style(&list_rule, &mut list_style);
        let mut emitted = 0usize;
        for item in items {
            let li_node = self.css_tree.node_for_item(item);
            let li_rule = li_node
                .map(|node| self.resolve_node_rule(node))
                .unwrap_or_default();
            if li_rule.display == Some(Display::None) {
                continue;
            }
            let mut item_style = list_style;
            self.apply_inline_box_style(&li_rule, &mut item_style);
            if emitted > 0 {
                out.push(Piece::Break);
            }
            let (before, after) = self.li_pseudo_pieces(li_node, &item_style)?;
            self.set_item_pseudo(item, before, after);
            if let Some((checkbox, rest_str, rest_inlines, _)) = split_task_item(item) {
                self.words(out, checkbox.as_str(), &item_style)?;
                out.push(Piece::Space(self.ts.intern(&item_style)?));
                if !rest_str.is_empty() {
                    self.words(out, rest_str, &item_style)?;
                }
                let result = self.inline_pieces(rest_inlines, &item_style, depth + 1, out, measure);
                result?;
                if let Some(tail) = item.get(1..)
                    && !tail.is_empty()
                {
                    out.push(Piece::Break);
                    self.flow_into(tail, &item_style, depth + 1, out, measure)?;
                }
            } else {
                if !bullet.is_empty() {
                    self.words(out, bullet, &item_style)?;
                    out.push(Piece::Space(self.ts.intern(&item_style)?));
                }
                let result = self.flow_into(item, &item_style, depth + 1, out, measure);
                result?;
            }
            self.clear_item_pseudo(item);
            emitted += 1;
        }
        Ok(())
    }

    fn flow_div(
        &mut self,
        attr: &Attr,
        children: &'d [Block],
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<bool> {
        let mut child_style = *style;
        self.apply_classes(attr, &mut child_style);
        let div_style = self.resolve_div_style(attr);
        self.apply_text_style(&div_style.text, &mut child_style);
        self.flow_into(children, &child_style, depth + 1, out, measure)
    }

    /// Applies the CSS text declarations `text` to `style`.
    #[inline(never)]
    pub(super) fn apply_text_style(&mut self, text: &DivTextStyle, style: &mut RunStyle) {
        if let Some(color) = text.color {
            style.color = color;
        }
        if let Some(bold) = text.bold {
            style.bold = bold;
        }
        if let Some(italic) = text.italic {
            style.italic = italic;
        }
        if let Some(family) = &text.family {
            style.set_family(self.ts.fonts_mut(), family);
        }
        if let Some(size) = text.font_size {
            style.size = size.resolve(style.size);
        }
        style.underline |= text.underline;
        style.strike |= text.strike;
    }

    /// Applies the `font-size` declarations of enclosing Divs to `base`.
    pub(super) fn inherited_font_size(&self, base: f64) -> f64 {
        let mut size = base;
        for change in &self.mods {
            if let Mod::Style(text) = change
                && let Some(font_size) = text.font_size
            {
                size = font_size.resolve(size);
            }
        }
        size
    }

    /// The innermost `line-height` factor of enclosing Divs, or `fallback`.
    pub(super) fn inherited_line_height(&self, fallback: f64) -> f64 {
        self.mods
            .iter()
            .rev()
            .find_map(|change| match change {
                Mod::Style(text) => text.line_height,
                _ => None,
            })
            .unwrap_or(fallback)
    }

    /// The innermost `text-align` of enclosing Divs, or `fallback`.
    pub(super) fn inherited_text_align(&self, fallback: Align) -> Align {
        self.mods
            .iter()
            .rev()
            .find_map(|change| match change {
                Mod::Style(text) => text.text_align,
                _ => None,
            })
            .unwrap_or(fallback)
    }

    /// Resolves the font size, line height, and alignment of a paragraph
    /// under the enclosing Div text styles, an element rule and optional Word
    /// format.
    pub(super) fn paragraph_metrics_with(
        &self,
        rule: Option<&BoxRule>,
        source: Option<&BlockFormat>,
    ) -> (f64, f64, Align) {
        let base_size = source.map_or(self.s.font_size, |format| format.size);
        let base_lh = source.map_or(
            self.s.line_height * self.s.font_size,
            BlockFormat::line_height,
        );
        let base_factor = if base_size > 0.0 {
            base_lh / base_size
        } else {
            self.s.line_height
        };
        let base_align = source.map_or(self.s.text_align, |format| format.align);
        let inherited_size = self.inherited_font_size(base_size);
        let size = rule
            .and_then(|rule| rule.font_size)
            .map_or(inherited_size, |font_size| {
                font_size.resolve(inherited_size)
            });
        let line_height = rule
            .and_then(|rule| rule.line_height)
            .unwrap_or_else(|| self.inherited_line_height(base_factor));
        let lh = size * line_height;
        let align = rule
            .and_then(|rule| rule.text_align)
            .unwrap_or_else(|| self.inherited_text_align(base_align));
        (size, lh, align)
    }

    /// Resolves the font size, line height, and alignment of a paragraph
    /// under the enclosing Div text styles and optional Word format.
    pub(super) fn paragraph_metrics(&self, source: Option<&BlockFormat>) -> (f64, f64, Align) {
        self.paragraph_metrics_with(None, source)
    }
}
