use super::*;

pub(super) fn hl_color_to_rgb(c: HlColor) -> Rgb {
    [
        f64::from(c.r) / 255.0,
        f64::from(c.g) / 255.0,
        f64::from(c.b) / 255.0,
    ]
}

pub(super) fn is_dark_rgb(rgb: Rgb) -> bool {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2] < 0.25
}

pub(super) fn code_border_for_bg(bg: Rgb) -> Rgb {
    if is_dark_rgb(bg) {
        [
            (bg[0] + 0.12).min(1.0),
            (bg[1] + 0.12).min(1.0),
            (bg[2] + 0.12).min(1.0),
        ]
    } else {
        CODE_BORDER
    }
}

pub(super) fn line_number_fallback_color(bg: Rgb, fg: Rgb) -> Rgb {
    if is_dark_rgb(bg) {
        [
            0.55 * fg[0] + 0.45 * bg[0],
            0.55 * fg[1] + 0.45 * bg[1],
            0.55 * fg[2] + 0.45 * bg[2],
        ]
    } else {
        MUTED
    }
}

pub(super) fn token_run_style(
    base: &RunStyle,
    hl: &HighlightStyle,
    token: TokenType,
    fallback_bg: Option<Rgb>,
) -> RunStyle {
    let mut style = base.clone();
    if let Some(ts) = hl.token_styles.get(&token) {
        if let Some(c) = ts.color {
            style.color = hl_color_to_rgb(c);
        }
        if let Some(bg) = ts.background {
            style.bg = Some(hl_color_to_rgb(bg));
        } else if fallback_bg.is_some() {
            style.bg = fallback_bg;
        }
        style.bold = ts.bold;
        style.italic = ts.italic;
        style.underline = ts.underline;
    }
    style
}

pub(super) fn has_number_lines(attr: &Attr) -> bool {
    attr.classes
        .iter()
        .any(|c| c == "numberLines" || c == "number-lines")
}

pub(super) fn code_start_from(attr: &Attr) -> i64 {
    attr.attributes
        .iter()
        .find(|(k, _)| k == "startFrom")
        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        .unwrap_or(1)
}

pub(super) fn code_line_number_digits(start_from: i64, line_count: usize) -> usize {
    let end_num = start_from.saturating_add(line_count.saturating_sub(1) as i64);
    start_from
        .to_string()
        .len()
        .max(end_num.to_string().len())
        .max(2)
}

impl<'d> Layout<'d, '_> {
    pub(super) fn highlight_code_lines(
        &self,
        attr: &Attr,
        text: &str,
    ) -> Result<Option<Vec<SourceLine>>> {
        if self.s.highlight_style.is_none() || attr.classes.is_empty() {
            return Ok(None);
        }
        let registry = self
            .s
            .highlight_registry
            .as_ref()
            .unwrap_or_else(|| HighlightRegistry::embedded());
        match registry.highlight_classes_with_deadline(
            &attr.classes,
            text,
            self.max_depth,
            self.ctx.deadline(),
        ) {
            None => Ok(None),
            Some(Ok(code)) => Ok(Some(code.lines)),
            Some(Err(HighlightError::DeadlinePassed)) => {
                self.ctx.check_deadline()?;
                Ok(None)
            }
            Some(Err(HighlightError::Failed(_))) => Ok(None),
        }
    }

    pub(super) fn code_block_metrics(&self, attr: &Attr) -> (BoxRule, f64, f64) {
        let rule = self.resolve_element_box_rule("pre", attr);
        let size = match rule.font_size {
            Some(sz) => sz
                .resolve(self.inherited_font_size(self.s.font_size))
                .clamp(1.0, 144.0),
            None => self.s.font_size * 0.86,
        };
        let lh = size * rule.line_height.map_or(1.38, |h| h.clamp(0.5, 4.0));
        (rule, size, lh)
    }

    pub(super) fn apply_code_rule_text(&mut self, rule: &BoxRule, style: &mut RunStyle) {
        if let Some(bold) = rule.bold {
            style.bold = bold;
        }
        if let Some(italic) = rule.italic {
            style.italic = italic;
        }
        style.underline |= rule.underline;
        style.strike |= rule.strike;
        if let Some(family) = &rule.family {
            style.set_family(self.ts.fonts_mut(), family);
        }
    }

    pub(super) fn code_block(&mut self, attr: &Attr, text: &str, x: f64, w: f64) -> Result<()> {
        let (rule, size, lh) = self.code_block_metrics(attr);
        if rule.display == Some(Display::None) {
            return Ok(());
        }
        let highlighted = self.highlight_code_lines(attr, text)?;
        let (default_fill, default_border, default_fg, line_num_fg, active_hl) =
            code_frame_colors(highlighted.is_some(), self.s.highlight_style.as_ref());
        let frame_fill = match rule.fill {
            Some(fill) => fill,
            None => Some(default_fill),
        };
        let frame_borders = if rule.has_border() {
            rule.resolved_borders(default_border)
        } else {
            [Some((default_border, 0.5)); 4]
        };
        let frame_kind = FrameKind::Code {
            fill: frame_fill,
            borders: frame_borders,
        };
        let pad = frame_kind.padding();
        self.begin_frame(frame_kind, x, w, 2.0 * pad + lh)?;
        let anchor_y = self.frames.last().map_or(self.y, |frame| frame.top);
        let sx = self.shift_x(x);
        self.anchor_at(&attr.id, sx, anchor_y);

        let mut base_style = self.style(size);
        base_style.mono = true;
        if let Some(color) = rule.color {
            base_style.color = color;
        } else if self.mods.is_empty() {
            base_style.color = default_fg;
        }
        self.apply_code_rule_text(&rule, &mut base_style);
        let char_font = if rule.family.is_some() {
            base_style.font()
        } else {
            Font::MONO
        };
        let char_width = self.ts.fonts.measure(" ", char_font) * size;
        let base_id = self.ts.intern(&base_style)?;

        let logical_lines =
            self.code_logical_lines(highlighted, text, active_hl, &base_style, base_id)?;

        let number_lines = has_number_lines(attr);
        let start_from = code_start_from(attr);
        let digits = if number_lines {
            code_line_number_digits(start_from, logical_lines.len().max(1))
        } else {
            0
        };
        let raw_gutter = if number_lines {
            (digits as f64 + 1.5) * char_width
        } else {
            0.0
        };

        let geom = CodeLineGeom {
            x,
            w,
            pad,
            lh,
            size,
            char_width,
            raw_gutter,
            number_lines,
            start_from,
            digits,
            base_id,
            line_num_fg,
        };
        let mut ascii_widths = [None; 128];
        for (line_idx, tokens) in logical_lines.into_iter().enumerate() {
            self.code_line(&geom, line_idx, tokens, &mut ascii_widths)?;
        }
        self.end_frame();
        Ok(())
    }

    fn code_logical_lines(
        &mut self,
        highlighted: Option<Vec<SourceLine>>,
        text: &str,
        active_hl: Option<&HighlightStyle>,
        base_style: &RunStyle,
        base_id: StyleId,
    ) -> Result<Vec<Vec<(StyleId, String)>>> {
        let mut token_ids = [None; TokenType::ALL.len()];
        Ok(match highlighted {
            Some(lines) if !lines.is_empty() => {
                let mut out_lines = Vec::with_capacity(lines.len());
                for source_line in lines {
                    let mut spans = Vec::with_capacity(source_line.len());
                    for (tt, tok_text) in source_line {
                        let id = if let (Some(hl), true) = (active_hl, self.mods.is_empty()) {
                            let slot = &mut token_ids[tt as usize];
                            match *slot {
                                Some(id) => id,
                                None => {
                                    let styled = token_run_style(base_style, hl, tt, None);
                                    let id = self.ts.intern(&styled)?;
                                    *slot = Some(id);
                                    id
                                }
                            }
                        } else {
                            base_id
                        };
                        spans.push((id, tok_text));
                    }
                    out_lines.push(spans);
                }
                out_lines
            }
            Some(_) => vec![Vec::new()],
            None => text
                .split('\n')
                .map(|raw| vec![(base_id, raw.to_owned())])
                .collect(),
        })
    }

    fn code_line(
        &mut self,
        g: &CodeLineGeom,
        line_idx: usize,
        tokens: Vec<(StyleId, String)>,
        ascii_widths: &mut [Option<f64>; 128],
    ) -> Result<()> {
        let CodeLineGeom {
            x,
            w,
            pad,
            lh,
            size,
            char_width,
            raw_gutter,
            number_lines,
            start_from,
            digits,
            base_id,
            line_num_fg,
        } = *g;
        self.ensure(lh)?;
        let cur_w = self.effective_width(x, w);
        let inset = (pad + 2.0).min((cur_w - 1.0).max(0.0) / 2.0);
        let inner_x = x + inset;
        let inner_w = (cur_w - 2.0 * inset).max(1.0);
        let mut gutter_w = if number_lines && raw_gutter < inner_w * 0.4 {
            raw_gutter
        } else {
            0.0
        };
        let mut code_x = inner_x + gutter_w;
        let mut code_w = (inner_w - gutter_w).max(1.0);
        let mut checkbox_w = char_width.min(code_w).max(0.01);

        let line_label = number_lines.then(|| {
            let num = start_from.saturating_add(line_idx as i64).to_string();
            let mut label = String::with_capacity(digits.max(num.len()));
            for _ in num.len()..digits {
                label.push(' ');
            }
            label.push_str(&num);
            label
        });
        let mut first_visual = true;
        let mut emitted_visual = false;

        let mut line = Line::default();
        let mut run = String::new();
        let mut run_id = base_id;
        let mut line_w = 0.0;
        let mut line_has_content = false;

        for (tok_id, raw_tok) in tokens {
            let expanded = raw_tok.trim_end_matches('\r').replace('\t', "    ");
            for c in expanded.chars().filter(|c| !c.is_control()) {
                let cw = if Checkbox::from_char(c).is_some() {
                    checkbox_w
                } else if (c as u32) < 128 {
                    let slot = &mut ascii_widths[c as usize];
                    if let Some(cached) = *slot {
                        cached
                    } else {
                        let mut buf = [0u8; 4];
                        let measured = self.ts.measure(c.encode_utf8(&mut buf), base_id);
                        *slot = Some(measured);
                        measured
                    }
                } else {
                    let mut buf = [0u8; 4];
                    self.ts.measure(c.encode_utf8(&mut buf), tok_id)
                };
                if line_has_content && line_w + cw > code_w + 0.01 {
                    if !run.is_empty() {
                        line.push(Seg::text(
                            std::mem::take(&mut run).into(),
                            run_id,
                            &mut self.ts,
                        ));
                    }
                    self.ensure(lh)?;
                    let top = self.y;
                    self.emit_line(&line, code_x, code_w, lh, size, Align::Left)?;
                    if first_visual
                        && gutter_w > 0.0
                        && let Some(label) = line_label.as_deref()
                    {
                        self.code_line_number(label, top, inner_x, lh, size, line_num_fg);
                    }
                    first_visual = false;
                    emitted_visual = true;
                    self.ensure(lh)?;
                    let updated_w = self.effective_width(x, w);
                    let updated_inset = (pad + 2.0).min((updated_w - 1.0).max(0.0) / 2.0);
                    let updated_inner_w = (updated_w - 2.0 * updated_inset).max(1.0);
                    gutter_w = if number_lines && raw_gutter < updated_inner_w * 0.4 {
                        raw_gutter
                    } else {
                        0.0
                    };
                    code_x = x + updated_inset + gutter_w;
                    code_w = (updated_inner_w - gutter_w).max(1.0);
                    checkbox_w = char_width.min(code_w).max(0.01);
                    line = Line::default();
                    line_w = 0.0;
                }
                if let Some(kind) = Checkbox::from_char(c) {
                    if !run.is_empty() {
                        line.push(Seg::text(
                            std::mem::take(&mut run).into(),
                            run_id,
                            &mut self.ts,
                        ));
                    }
                    line.push(Seg::boxed(SegBox::Checkbox(kind), tok_id, checkbox_w));
                } else {
                    if !run.is_empty() && run_id != tok_id {
                        line.push(Seg::text(
                            std::mem::take(&mut run).into(),
                            run_id,
                            &mut self.ts,
                        ));
                    }
                    run_id = tok_id;
                    run.push(c);
                }
                line_w += cw;
                line_has_content = true;
            }
        }
        if !run.is_empty() {
            line.push(Seg::text(run.into(), run_id, &mut self.ts));
        }
        if line_has_content || !emitted_visual {
            self.ensure(lh)?;
            let top = self.y;
            self.emit_line(&line, code_x, code_w, lh, size, Align::Left)?;
            if first_visual
                && gutter_w > 0.0
                && let Some(label) = line_label.as_deref()
            {
                self.code_line_number(label, top, inner_x, lh, size, line_num_fg);
            }
        }
        Ok(())
    }

    fn code_line_number(
        &mut self,
        label: &str,
        top: f64,
        inner_x: f64,
        lh: f64,
        size: f64,
        fg: Rgb,
    ) {
        let baseline = top - (lh - size) / 2.0 - 0.78 * size;
        let gx = self.shift_x(inner_x);
        self.show_text(
            Mark::Artifact,
            label,
            Font::MONO,
            size,
            fg,
            (gx, baseline),
            Direction::Ltr,
        );
    }
}

fn code_frame_colors(
    highlighted: bool,
    highlight_style: Option<&HighlightStyle>,
) -> (Rgb, Rgb, Rgb, Rgb, Option<&HighlightStyle>) {
    match (highlighted, highlight_style) {
        (true, Some(hl)) => {
            let bg = hl
                .background_color
                .map(hl_color_to_rgb)
                .unwrap_or(CODE_FILL);
            let border = hl
                .background_color
                .map(|c| code_border_for_bg(hl_color_to_rgb(c)))
                .unwrap_or(CODE_BORDER);
            let fg = hl.default_color.map(hl_color_to_rgb).unwrap_or(CODE_TEXT);
            let num_fg = hl
                .line_number_color
                .map(hl_color_to_rgb)
                .unwrap_or_else(|| line_number_fallback_color(bg, fg));
            (bg, border, fg, num_fg, Some(hl))
        }
        _ => (CODE_FILL, CODE_BORDER, CODE_TEXT, MUTED, None),
    }
}

#[derive(Clone, Copy)]
struct CodeLineGeom {
    x: f64,
    w: f64,
    pad: f64,
    lh: f64,
    size: f64,
    char_width: f64,
    raw_gutter: f64,
    number_lines: bool,
    start_from: i64,
    digits: usize,
    base_id: StyleId,
    line_num_fg: Rgb,
}
