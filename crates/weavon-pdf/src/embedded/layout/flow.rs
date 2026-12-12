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
    ) -> Result<()> {
        if depth > self.max_depth {
            return self.words(out, &stringify_blocks(blocks), style);
        }
        let mut emitted = false;
        for block in blocks {
            if self.is_hidden_block(block) {
                continue;
            }
            if emitted {
                out.push(Piece::Break);
            }
            match block {
                Block::Plain(inlines) | Block::Para(inlines) => {
                    self.inline_pieces(inlines, style, depth + 1, out, measure)?;
                    emitted = true;
                }
                Block::LineBlock(lines) => {
                    for (number, line) in lines.iter().enumerate() {
                        if number > 0 {
                            out.push(Piece::Break);
                        }
                        self.inline_pieces(line, style, depth + 1, out, measure)?;
                    }
                    emitted = true;
                }
                Block::CodeBlock(b) => {
                    let (attr, text) = &**b;
                    self.flow_code_block(attr, text, style, out)?;
                    emitted = true;
                }
                Block::BulletList(items) => {
                    self.flow_bullet_list(items, style, depth, out, measure)?;
                    emitted = !items.is_empty();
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
                    emitted = !items.is_empty();
                }
                Block::BlockQuote(children) => {
                    let mut qstyle = style.clone();
                    qstyle.italic = true;
                    qstyle.color = MUTED;
                    self.words(out, "\u{2502}", &qstyle)?;
                    out.push(Piece::Space(self.ts.intern(&qstyle)?));
                    self.flow_into(children, &qstyle, depth + 1, out, measure)?;
                    emitted = true;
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
                    emitted = !items.is_empty();
                }
                Block::Header(b) => {
                    let (_, _, inlines) = &**b;
                    let mut hstyle = style.clone();
                    hstyle.bold = true;
                    self.inline_pieces(inlines, &hstyle, depth + 1, out, measure)?;
                    emitted = true;
                }
                Block::Div(b) => {
                    let (attr, children) = &**b;
                    self.flow_div(attr, children, style, depth, out, measure)?;
                    emitted = !children.is_empty();
                }
                Block::Figure(b) => {
                    let (_, caption, children) = &**b;
                    self.flow_into(children, style, depth + 1, out, measure)?;
                    if !caption.long.is_empty() {
                        out.push(Piece::Break);
                        self.flow_into(&caption.long, style, depth + 1, out, measure)?;
                    }
                    emitted = true;
                }
                Block::HorizontalRule => {
                    self.words(out, "---", style)?;
                    emitted = true;
                }
                Block::RawBlock(b) => {
                    let (format, text) = &**b;
                    if inline_html::is_html(&format.0) {
                        let (parts, ignored) = inline_html::block_parts(text);
                        if !measure {
                            self.html_ignored.extend(ignored);
                        }
                        for part in parts {
                            if !out.is_empty() && !matches!(out.last(), Some(Piece::Break)) {
                                out.push(Piece::Break);
                            }
                            self.html_inline_pieces(part.html(), style, out, measure)?;
                            emitted = true;
                        }
                    }
                }
                other => {
                    let text = stringify_blocks(slice::from_ref(other));
                    if !text.trim().is_empty() {
                        self.words(out, &text, style)?;
                        emitted = true;
                    }
                }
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
        let highlighted = self.highlight_code_lines(attr, text)?;
        let mut code_style = style.clone();
        code_style.mono = true;
        code_style.scale *= 0.92;
        let (hl_style_opt, dark_cell_bg) = match (&highlighted, &self.s.highlight_style) {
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
                    let tok_style = token_run_style(&code_style, hl_style, *tt, dark_cell_bg);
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
        if let Some(color) = div_style.text.color {
            child_style.color = color;
        }
        if let Some(bold) = div_style.text.bold {
            child_style.bold = bold;
        }
        if let Some(italic) = div_style.text.italic {
            child_style.italic = italic;
        }
        if let Some(family) = &div_style.text.family {
            child_style.mono = family.mono;
            child_style.family = self.ts.fonts_mut().resolve_family(&family.names);
        }
        child_style.underline |= div_style.text.underline;
        child_style.strike |= div_style.text.strike;
        self.flow_into(children, &child_style, depth + 1, out, measure)?;
        Ok(())
    }
}
