use super::*;

/// Writes the text of an SVG image with the embedded fonts.
pub(super) struct SvgText<'a> {
    pub(super) fonts: &'a mut Fonts,
    pub(super) pattern: bool,
}

pub(super) fn pattern_text_warning(source: &str) -> Diagnostic {
    Diagnostic::warning(
        "W_SVG_FEATURE_UNSUPPORTED",
        cat3(
            "The SVG image ",
            source,
            " fills text with a pattern. The PDF shows the text in one color.",
        ),
    )
    .with_help("Convert the text to paths, or convert the image to PNG.")
}

impl SvgText<'_> {
    pub(super) fn pick_font(font_family: &str, bold: bool, italic: bool) -> Font {
        let family = font_family.to_ascii_lowercase();
        let mono = [
            "mono",
            "courier",
            "consol",
            "menlo",
            "monaco",
            "cousine",
            "fira code",
            "firacode",
            "source code",
            "cascadia",
        ]
        .iter()
        .any(|word| family.contains(word));
        Font::pick(bold, italic, mono)
    }

    fn resolve_rgb(&mut self, fill: Option<&VecFill>, stroke: Option<&VecStroke>) -> Option<Rgb> {
        let paint = fill
            .filter(|f| f.opacity > 0.0)
            .map(|f| &f.paint)
            .or_else(|| {
                stroke
                    .filter(|s| s.width > 0.0 && s.opacity > 0.0)
                    .map(|s| &s.paint)
            })?;
        self.pattern |= matches!(paint, Paint::Pattern(_));
        let color = paint.representative_color();
        if color.a == 0 {
            return None;
        }
        Some([color.r, color.g, color.b].map(|c| f64::from(c) / 255.0))
    }
}

impl PdfTextEmitter for SvgText<'_> {
    fn emit_text(&mut self, item: &TextItem, out: &mut String) -> bool {
        let size = item.font_size;
        if !(size.is_finite() && size > 0.0) {
            return false;
        }
        let Some(rgb) = self.resolve_rgb(item.fill.as_ref(), item.stroke.as_ref()) else {
            return true;
        };
        let font = Self::pick_font(&item.font_family, item.bold, item.italic);
        let base_dir = paragraph_direction(&item.text);
        let width = measure_text_with_checkboxes_dir(self.fonts, &item.text, font, size, base_dir);
        let x = match item.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -width / 2.0,
            TextAnchor::End => -width,
        };
        draw_text_with_checkboxes(
            self.fonts,
            out,
            &item.text,
            font,
            size,
            rgb,
            (x, 0.0),
            false,
            base_dir,
        );
        true
    }

    fn emit_text_chunk(&mut self, chunk: &TextChunk, out: &mut String) -> bool {
        let mut prepared = Vec::with_capacity(chunk.spans.len());
        let mut total_width = 0.0;
        for span in &chunk.spans {
            let size = span.font_size;
            if !(size.is_finite() && size > 0.0) {
                return false;
            }
            let font = Self::pick_font(&span.font_family, span.bold, span.italic);
            let base_dir = paragraph_direction(&span.text);
            let width =
                measure_text_with_checkboxes_dir(self.fonts, &span.text, font, size, base_dir);
            let rgb = self.resolve_rgb(span.fill.as_ref(), span.stroke.as_ref());
            total_width += span.dx + width;
            prepared.push((span, font, size, base_dir, width, rgb));
        }
        let mut pen_x = match chunk.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -total_width / 2.0,
            TextAnchor::End => -total_width,
        };
        for (span, font, size, base_dir, width, rgb) in prepared {
            pen_x += span.dx;
            if let Some(rgb) = rgb {
                // Local PDF text space has Y growing upward, so SVG Y-down `y_offset` negates.
                draw_text_with_checkboxes(
                    self.fonts,
                    out,
                    &span.text,
                    font,
                    size,
                    rgb,
                    (pen_x, -span.y_offset),
                    false,
                    base_dir,
                );
            }
            pen_x += width;
        }
        true
    }
}

/// Returns the alt text of an image, or its title when the alt text is
/// empty.
pub(super) fn image_alt(alt: &[Inline], title: &str) -> String {
    let text = stringify(alt);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        return text;
    }
    let title = title.strip_prefix("fig:").unwrap_or(title);
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the image of a paragraph that holds one image and nothing else
/// but spaces.
pub(super) fn single_image(inlines: &[Inline]) -> Option<(&Attr, &[Inline], &Target)> {
    let mut found = None;
    for inline in inlines {
        match inline {
            Inline::Space | Inline::SoftBreak => {}
            Inline::Image(b) if found.is_none() => {
                let (attr, alt, target) = &**b;
                found = Some((attr, alt.as_slice(), target));
            }
            _ => return None,
        }
    }
    found
}

impl<'d> Layout<'d, '_> {
    /// Draws formula `piece` with its origin at `(x, baseline)` as a
    /// `/Formula` element with the TeX source as alt text, as a child of
    /// `parent`. Inside artifact content, the formula makes no element.
    pub(super) fn draw_formula(
        &mut self,
        piece: &MathPiece,
        (x, baseline): (f64, f64),
        color: Rgb,
        parent: usize,
    ) {
        let Some(formula) = self.formulas.get(piece.index) else {
            return;
        };
        let size = if formula.list.width > 0.0 {
            piece.width / formula.list.width
        } else {
            0.0
        };
        let mark = if self.tags.is_artifact() {
            Mark::Artifact
        } else {
            let elem = self.tags.create("Formula", parent);
            self.tags.set_alt(elem, &formula.tex);
            let dx = self.col_dx;
            self.tags.set_attributes(elem, {
                let mut s = cat3(
                    "/O /Layout /Placement /",
                    if formula.display { "Block" } else { "Inline" },
                    " /BBox ",
                );
                push_rect(
                    &mut s,
                    [
                        x + dx,
                        baseline - piece.descent,
                        x + dx + piece.width,
                        baseline + piece.ascent,
                    ],
                );
                s
            });
            Mark::Elem(elem)
        };
        let artifact = self.tags.is_artifact();
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        let fallback = math::draw(
            &formula.list,
            &mut self.ts.fonts,
            &mut page.fg,
            (x, baseline),
            size,
            color,
            artifact,
        );
        self.math_alphabet_fallback = self.math_alphabet_fallback.or(fallback);
    }

    /// Draws image `index` in the rectangle `[x1, y1, x2, y2]` as a
    /// `/Figure` element with alt text, as a child of `parent`. A
    /// decorative image, or an image inside artifact content such as a
    /// repeated table header, is artifact content and makes no element.
    pub(super) fn draw_image(
        &mut self,
        index: usize,
        rect: [f64; 4],
        alt: &ImageAlt,
        parent: usize,
    ) {
        let [x1, y1, x2, y2] = rect;
        let mark = if let (false, ImageAlt::Text(alt)) = (self.tags.is_artifact(), alt) {
            let figure = self.tags.create("Figure", parent);
            if !alt.trim().is_empty() {
                self.tags.set_alt(figure, alt);
            }
            let dx = self.col_dx;
            self.tags.set_attributes(figure, {
                let mut s = String::from("/O /Layout /Placement /Block /BBox ");
                push_rect(&mut s, [x1 + dx, y1, x2 + dx, y2]);
                s
            });
            Mark::Elem(figure)
        } else {
            Mark::Artifact
        };
        let fg = self.fg(mark);
        {
            fg.push_str("q ");
            push_num(fg, x2 - x1);
            fg.push_str(" 0 0 ");
            push_num(fg, y2 - y1);
            fg.push(' ');
            push_num(fg, x1);
            fg.push(' ');
            push_num(fg, y1);
            fg.push_str(" cm /Im");
            push_u64(fg, (index + 1) as u64);
            fg.push_str(" Do Q\n");
        }
    }

    /// Places an image on its own line, centered, at most `w` wide. The
    /// image goes to a new page when it does not fit on the current page.
    /// An image taller than an empty page scales down to fit.
    pub(super) fn block_image(&mut self, piece: &ImagePiece, x: f64, w: f64) -> Result<()> {
        self.block_image_with_anchor(piece, x, w, "")
    }

    pub(super) fn block_image_with_anchor(
        &mut self,
        piece: &ImagePiece,
        x: f64,
        w: f64,
        anchor_id: &str,
    ) -> Result<()> {
        self.flush_gap();
        if self.marker.is_some() {
            self.place_marker()?;
        }
        let frame_pad = self.reserved_bottom_pad();
        let page_room = (self.top() - self.bottom() - 2.0 * frame_pad).max(1.0);
        let cur_w = self.effective_width(x, w);
        let (mut iw, mut ih) = fit((piece.width, piece.height), cur_w, page_room);
        self.ensure(ih)?;
        let ew = self.effective_width(x, w);
        let new_page_room =
            (self.top() - self.bottom() - 2.0 * self.reserved_bottom_pad()).max(1.0);
        if (ew - cur_w).abs() >= 0.5 || (new_page_room - page_room).abs() >= 0.5 {
            (iw, ih) = fit((piece.width, piece.height), ew, new_page_room);
        }
        let sx = self.shift_x(x);
        self.anchor_at(anchor_id, sx, self.y);
        let room = self.y - self.content_bottom();
        if ih > room {
            (iw, ih) = fit((iw, ih), ew, room.max(1.0));
        }
        let left = sx + ((ew - iw) / 2.0).max(0.0);
        let bottom = self.y - ih;
        let link = self.ts.style(piece.style).link;
        let link_elem = link.and_then(|link| self.link_elem(link));
        let parent = link_elem.unwrap_or_else(|| self.tags.top());
        self.draw_image(
            piece.index,
            [left, bottom, left + iw, self.y],
            &piece.alt,
            parent,
        );
        if let (Some(link), Some(elem)) = (link, link_elem) {
            let page = self.page_index();
            let dx = self.col_dx;
            self.link_areas.push((
                page,
                [left + dx, bottom, left + iw + dx, self.y],
                link,
                Some(elem),
            ));
        }
        self.y = bottom;
        self.gap(self.s.font_size * 0.3);
        self.check_size()
    }

    /// Draws caption blocks as a `/Caption` element.
    pub(super) fn caption(
        &mut self,
        blocks: &'d [Block],
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<()> {
        self.mods.push(Mod::Caption);
        let result = self.tagged("Caption", |layout| layout.blocks(blocks, x, w, depth + 1));
        self.mods.pop();
        result
    }

    /// Draws a paragraph that holds only an image as a figure. A title that
    /// starts with `fig:` makes the alt text a caption. Returns `false` when
    /// the image does not load, so the paragraph shows the alt text.
    pub(super) fn figure_image(
        &mut self,
        attr: &Attr,
        alt: &'d [Inline],
        target: &Target,
        x: f64,
        w: f64,
        depth: usize,
    ) -> Result<bool> {
        if self.is_hidden_attr("img", attr) {
            return Ok(false);
        }
        let is_fig = target.title.starts_with("fig:");
        let fig_idx = if is_fig {
            let idx = self.figure_counter;
            self.figure_counter += 1;
            Some(idx)
        } else {
            None
        };
        let alt_text = image_alt(alt, &target.title);
        let style = self.style(self.s.font_size);
        let Some(piece) = self.image_piece(attr, &alt_text, &target.url, &style)? else {
            return Ok(false);
        };
        self.flush_gap();
        if let Some(idx) = fig_idx
            && attr.id.is_empty()
        {
            let sx = self.shift_x(x);
            self.anchor_here(&cat_u("__weavon_lof_", idx as u64, ""), sx);
        }
        let caption_above = self.s.figure_caption_position == CaptionPosition::CaptionAbove;
        let emit_caption = |layout: &mut Self| -> Result<()> {
            layout.flush_gap();
            layout.mods.push(Mod::Caption);
            let result = layout.tagged("Caption", |layout| {
                let style = layout.style(layout.s.font_size);
                let mut pieces = Vec::new();
                layout.inlines(alt, &style, depth + 1, &mut pieces)?;
                let (size, lh) = (layout.s.font_size, layout.body_lh());
                let gap = layout.para_gap();
                layout.paragraph(&pieces, x, w, size, lh, Align::Center, gap)
            });
            layout.mods.pop();
            result
        };
        if caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        self.block_image_with_anchor(&piece, x, w, &attr.id)?;
        if !caption_above && is_fig && !alt.is_empty() {
            emit_caption(self)?;
        }
        Ok(true)
    }
}
