use super::*;

pub(super) fn has_visible_pieces(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| !matches!(p, Piece::Anchor(_)))
}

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
    ) -> Result<()> {
        if depth > self.max_depth {
            return self.words(out, &stringify_blocks(blocks), style);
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
            match block {
                Block::Plain(inlines) | Block::Para(inlines) => {
                    self.inline_pieces(inlines, style, depth + 1, out, measure)?;
                }
                Block::LineBlock(lines) => {
                    for (number, line) in lines.iter().enumerate() {
                        if number > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(line, style, depth + 1, out, measure)?;
                    }
                }
                Block::CodeBlock(b) => {
                    let (attr, text) = &**b;
                    self.flow_code_block(attr, text, style, out)?;
                }
                Block::BulletList(items) => {
                    self.flow_bullet_list(items, style, depth, out, measure)?;
                }
                Block::OrderedList(b) => {
                    let (attributes, items) = &**b;
                    let markers = ordered_markers(attributes, items.len());
                    for (item_idx, (item, marker)) in items.iter().zip(markers).enumerate() {
                        if item_idx > 0 {
                            out.push(Piece::Break);
                        }
                        self.words(out, &marker, style)?;
                        out.push(Piece::Space(self.ts.intern(style)?));
                        self.flow_into(item, style, depth + 1, out, measure)?;
                    }
                }
                Block::BlockQuote(children) => {
                    let mut qstyle = style.clone();
                    qstyle.italic = true;
                    qstyle.color = MUTED;
                    self.words(out, "\u{2502}", &qstyle)?;
                    out.push(Piece::Space(self.ts.intern(&qstyle)?));
                    self.flow_into(children, &qstyle, depth + 1, out, measure)?;
                }
                Block::DefinitionList(items) => {
                    let mut term_style = style.clone();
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
                }
                Block::Header(b) => {
                    let (_, _, inlines) = &**b;
                    let mut hstyle = style.clone();
                    hstyle.bold = true;
                    self.inline_pieces(inlines, &hstyle, depth + 1, out, measure)?;
                }
                Block::Div(b) => {
                    let (attr, children) = &**b;
                    self.flow_div(attr, children, style, depth, out, measure)?;
                }
                Block::Figure(b) => {
                    let (_, caption, children) = &**b;
                    let fig_start = out.len();
                    self.flow_into(children, style, depth + 1, out, measure)?;
                    if !caption.long.is_empty() {
                        let had_children =
                            has_visible_pieces(out.get(fig_start..).unwrap_or_default());
                        let cap_before = out.len();
                        if had_children {
                            out.push(Piece::Break);
                        }
                        let cap_start = out.len();
                        self.flow_into(&caption.long, style, depth + 1, out, measure)?;
                        if had_children
                            && !has_visible_pieces(out.get(cap_start..).unwrap_or_default())
                        {
                            out.remove(cap_before);
                        }
                    }
                }
                Block::HorizontalRule => {
                    self.words(out, "---", style)?;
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
                }
                other => {
                    let text = stringify_blocks(slice::from_ref(other));
                    if !text.trim().is_empty() {
                        self.words(out, &text, style)?;
                    }
                }
            }
            if has_visible_pieces(out.get(content_start..).unwrap_or_default()) {
                emitted = true;
            } else if content_start > before {
                out.remove(before);
            }
        }
        Ok(())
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
        let mut code_style = style.clone();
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
        if let (Some(lines), Some(hl_style)) = (highlighted, hl_style_opt) {
            let mut token_styles = [None; TokenType::ALL.len()];
            for (line_idx, source_line) in lines.iter().enumerate() {
                if line_idx > 0 {
                    out.push(Piece::Break);
                }
                let mut at_line_start = true;
                for (tt, raw_tok) in source_line {
                    let expanded: String = raw_tok
                        .trim_end_matches('\r')
                        .replace('\t', "    ")
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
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
                let expanded = raw_line
                    .trim_end_matches('\r')
                    .replace('\t', "    ")
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>();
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
        style: &RunStyle,
        depth: usize,
        out: &mut Vec<Piece>,
        measure: bool,
    ) -> Result<()> {
        let bullet = if depth.is_multiple_of(2) {
            "\u{2022}"
        } else {
            "\u{2013}"
        };
        for (item_idx, item) in items.iter().enumerate() {
            if item_idx > 0 {
                out.push(Piece::Break);
            }
            if let Some((checkbox, rest_str, rest_inlines, _)) = split_task_item(item) {
                self.words(out, checkbox.as_str(), style)?;
                out.push(Piece::Space(self.ts.intern(style)?));
                if !rest_str.is_empty() {
                    self.words(out, rest_str, style)?;
                }
                self.inline_pieces(rest_inlines, style, depth + 1, out, measure)?;
                if let Some(tail) = item.get(1..)
                    && !tail.is_empty()
                {
                    out.push(Piece::Break);
                    self.flow_into(tail, style, depth + 1, out, measure)?;
                }
            } else {
                self.words(out, bullet, style)?;
                out.push(Piece::Space(self.ts.intern(style)?));
                self.flow_into(item, style, depth + 1, out, measure)?;
            }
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
    ) -> Result<()> {
        let mut child_style = style.clone();
        self.apply_classes(attr, &mut child_style);
        let div_style = self.resolve_div_style(attr);
        self.apply_text_style(&div_style.text, &mut child_style);
        self.flow_into(children, &child_style, depth + 1, out, measure)?;
        Ok(())
    }

    /// Applies the CSS text declarations `text` to `style`.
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
    /// under the enclosing Div text styles and optional Word format.
    pub(super) fn paragraph_metrics(&self, source: Option<&BlockFormat>) -> (f64, f64, Align) {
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
        let size = self.inherited_font_size(base_size);
        let lh = size * self.inherited_line_height(base_factor);
        let align = self.inherited_text_align(base_align);
        (size, lh, align)
    }
}
