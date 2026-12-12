use super::*;

/// Measures text at `size`, using BiDi-aware shaping when RTL is present and
/// replacing Unicode ballot boxes (`☐`, `☑`, `☒`) with their vector checkbox
/// advance widths.
pub(super) fn measure_text_with_checkboxes_dir(
    fonts: &mut Fonts,
    text: &str,
    font: Font,
    size: f64,
    base_dir: Direction,
) -> f64 {
    let has_rtl = base_dir == Direction::Rtl || text.chars().any(is_rtl);
    if !has_rtl {
        return measure_text_with_checkboxes(fonts, text, font, size);
    }
    let mut total = 0.0;
    for run in reorder_bidi(text, Some(base_dir)) {
        let Some(slice) = text.get(run.range) else {
            continue;
        };
        if !slice.chars().any(|c| Checkbox::from_char(c).is_some()) {
            total += fonts.measure_with_dir(slice, font, run.direction) * size;
            continue;
        }
        let mut start = 0;
        for (offset, c) in slice.char_indices() {
            if Checkbox::from_char(c).is_some() {
                if let Some(before) = slice.get(start..offset).filter(|s| !s.is_empty()) {
                    total += fonts.measure_with_dir(before, font, run.direction) * size;
                }
                total += Checkbox::advance(size);
                start = offset + c.len_utf8();
            }
        }
        if let Some(tail) = slice.get(start..).filter(|s| !s.is_empty()) {
            total += fonts.measure_with_dir(tail, font, run.direction) * size;
        }
    }
    total
}

/// Measures text at `size`, replacing Unicode ballot boxes (`☐`, `☑`, `☒`)
/// with their vector checkbox advance widths.
pub(super) fn measure_text_with_checkboxes(
    fonts: &mut Fonts,
    text: &str,
    font: Font,
    size: f64,
) -> f64 {
    measure_text_with_checkboxes_in(fonts, text, font, size, None)
}

/// [`measure_text_with_checkboxes`] with the family chain `family` when it is
/// set.
pub(super) fn measure_text_with_checkboxes_in(
    fonts: &mut Fonts,
    text: &str,
    font: Font,
    size: f64,
    family: Option<u16>,
) -> f64 {
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        return fonts.measure_face(text, family, font) * size;
    }
    let mut total = 0.0;
    let mut start = 0;
    for (offset, c) in text.char_indices() {
        if Checkbox::from_char(c).is_some() {
            if let Some(before) = text.get(start..offset).filter(|s| !s.is_empty()) {
                total += fonts.measure(before, font) * size;
            }
            total += Checkbox::advance(size);
            start = offset + c.len_utf8();
        }
    }
    if let Some(tail) = text.get(start..).filter(|s| !s.is_empty()) {
        total += fonts.measure(tail, font) * size;
    }
    total
}

/// Draws text at `(x, y)` using embedded fonts while rendering Unicode ballot
/// boxes (`☐`, `☑`, `☒`) as crisp vector graphics so they never fall back to
/// `?` or emit `W_PDF_GLYPH_MISSING`.
#[expect(
    clippy::too_many_arguments,
    reason = "one text-with-checkboxes draw needs each value"
)]
pub(super) fn draw_text_with_checkboxes(
    fonts: &mut Fonts,
    out: &mut String,
    text: &str,
    font: Font,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
    base_dir: Direction,
) {
    draw_text_with_checkboxes_in(
        fonts,
        out,
        text,
        font,
        size,
        color,
        (x, y),
        artifact,
        base_dir,
        None,
    )
}

/// [`draw_text_with_checkboxes`] with the family chain `family` when it is
/// set.
#[expect(
    clippy::too_many_arguments,
    reason = "one text object needs each value"
)]
pub(super) fn draw_text_with_checkboxes_in(
    fonts: &mut Fonts,
    out: &mut String,
    text: &str,
    font: Font,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
    base_dir: Direction,
    family: Option<u16>,
) {
    let has_rtl = base_dir == Direction::Rtl || text.chars().any(is_rtl);
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        if !has_rtl {
            fonts.show_in_family(
                out,
                text,
                font,
                size,
                color,
                (x, y),
                Direction::Ltr,
                1.0,
                family,
            );
            return;
        }
        let mut cursor = x;
        for run in reorder_bidi(text, Some(base_dir)) {
            let Some(slice) = text.get(run.range) else {
                continue;
            };
            fonts.show(
                out,
                slice,
                font,
                size,
                color,
                (cursor, y),
                run.direction,
                1.0,
            );
            cursor += fonts.measure_with_dir(slice, font, run.direction) * size;
        }
        return;
    }
    enum SvgPart<'a> {
        Text(&'a str),
        Box(Checkbox),
    }
    let runs: Vec<(Range<usize>, Direction)> = if has_rtl {
        reorder_bidi(text, Some(base_dir))
            .into_iter()
            .map(|run| (run.range, run.direction))
            .collect()
    } else {
        vec![(0..text.len(), Direction::Ltr)]
    };
    let mut cursor = x;
    for (range, dir) in runs {
        let Some(slice) = text.get(range) else {
            continue;
        };
        let mut parts = Vec::new();
        let mut start = 0;
        for (offset, c) in slice.char_indices() {
            if let Some(kind) = Checkbox::from_char(c) {
                if let Some(before) = slice.get(start..offset).filter(|s| !s.is_empty()) {
                    parts.push(SvgPart::Text(before));
                }
                parts.push(SvgPart::Box(kind));
                start = offset + c.len_utf8();
            }
        }
        if let Some(tail) = slice.get(start..).filter(|s| !s.is_empty()) {
            parts.push(SvgPart::Text(tail));
        }
        if dir == Direction::Rtl {
            parts.reverse();
        }
        for part in parts {
            match part {
                SvgPart::Text(chunk) => {
                    fonts.show(out, chunk, font, size, color, (cursor, y), dir, 1.0);
                    cursor += fonts.measure(chunk, font) * size;
                }
                SvgPart::Box(kind) => {
                    let advance = Checkbox::advance(size);
                    write_checkbox_ops(
                        out,
                        fonts,
                        kind,
                        size,
                        advance,
                        color,
                        (cursor, y),
                        artifact,
                    );
                    cursor += advance;
                }
            }
        }
    }
}

/// Computes the crisp vector stroke width for a checkbox square of side `side`
/// at font size `size`, capped as a fraction of `side` so tiny superscripts
/// remain hollow and distinct.
pub(super) fn checkbox_stroke_width(size: f64, side: f64) -> f64 {
    (size * 0.08).max(0.45).min(side * 0.14)
}

/// Emits crisp vector PDF operators for one ballot-box checkbox (`☐`, `☑`, `☒`).
///
/// The entire drawing stays on one content-stream line inside `q ... Q` and,
/// when not inside artifact content, wraps the vector strokes AND an invisible
/// (`3 Tr`) space glyph in `/Span << /ActualText <FEFF261X> >> BDC ... EMC`
/// for PDF/UA accessibility, Poppler `pdftotext` extraction, and copy-paste.
#[expect(
    clippy::too_many_arguments,
    reason = "checkbox drawing requires geometry, font table, color, and artifact state"
)]
pub(super) fn write_checkbox_ops(
    out: &mut String,
    fonts: &mut Fonts,
    kind: Checkbox,
    size: f64,
    advance: f64,
    [r, g, b]: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
) {
    let advance = advance.max(0.01);
    let side = Checkbox::box_size(size).min(advance * 0.84).max(0.01);
    let pad = (advance - side) / 2.0;
    let bx = x + pad;
    let by = y + size * 0.04 + (Checkbox::box_size(size) - side) * 0.5;
    let stroke = checkbox_stroke_width(size, side);
    let invisible = if !artifact {
        let runs = fonts.runs(" ", Font::REGULAR, Direction::Ltr);
        let fallback;
        let active = if runs.is_empty() {
            fallback = fonts.runs(".", Font::REGULAR, Direction::Ltr);
            &fallback
        } else {
            &runs
        };
        active.first().and_then(|run| {
            run.glyphs.first().map(|&(gid, _)| {
                let name = fonts
                    .variants
                    .get(run.variant)
                    .map_or_else(String::new, |v| v.name.clone());
                let glyph_em = if !runs.is_empty() {
                    fonts.measure(" ", Font::REGULAR)
                } else {
                    fonts.measure(".", Font::REGULAR)
                };
                let sx = if glyph_em > 0.0 && size > 0.0 {
                    (advance / (glyph_em * size)).clamp(0.1, 10.0)
                } else {
                    1.0
                };
                (name, gid, sx)
            })
        })
    } else {
        None
    };
    out.push_str("q ");
    if !artifact {
        let hex = text_string(kind.as_str());
        super::super::pdf::push_parts(out, &["/Span << /ActualText ", &hex, " >> BDC "]);
    }
    super::super::pdf::push_pdf_op_sp(out, &[r, g, b], "RG");
    super::super::pdf::push_pdf_op_sp(out, &[stroke], "w 0 J 0 j");
    super::super::pdf::push_pdf_op_with(out, &[bx, by, side, side], "re S", ' ');
    out.pop();
    match kind {
        Checkbox::Unchecked => {}
        Checkbox::Checked => {
            let x1 = bx + side * 0.20;
            let y1 = by + side * 0.50;
            let x2 = bx + side * 0.42;
            let y2 = by + side * 0.24;
            let x3 = bx + side * 0.80;
            let y3 = by + side * 0.74;
            out.push_str(" 1 J 1 j ");
            super::super::pdf::push_pdf_op_sp(out, &[x1, y1], "m");
            super::super::pdf::push_pdf_op_sp(out, &[x2, y2], "l");
            super::super::pdf::push_pdf_op_sp(out, &[x3, y3], "l S");
            out.pop();
        }
        Checkbox::Crossed => {
            let lo = side * 0.22;
            let hi = side * 0.78;
            out.push_str(" 1 J ");
            super::super::pdf::push_pdf_op_sp(out, &[bx + lo, by + lo], "m");
            super::super::pdf::push_pdf_op_sp(out, &[bx + hi, by + hi], "l");
            super::super::pdf::push_pdf_op_sp(out, &[bx + lo, by + hi], "m");
            super::super::pdf::push_pdf_op_sp(out, &[bx + hi, by + lo], "l S");
            out.pop();
        }
    }
    if let Some((font_name, gid, sx)) = invisible {
        super::super::pdf::push_parts(out, &[" BT 3 Tr /", &font_name, " "]);
        super::super::pdf::push_num(out, size);
        out.push_str(" Tf ");
        super::super::pdf::push_num(out, sx);
        out.push_str(" 0 0 1 ");
        super::super::pdf::push_pdf_op_sp(out, &[x, y], "Tm <");
        out.pop();
        super::super::pdf::push_hex_u16(out, gid);
        out.push_str("> Tj ET");
    }
    if !artifact {
        out.push_str(" EMC");
    }
    out.push_str(" Q\n");
}

impl<'d> Layout<'d, '_> {
    /// Draws a vector checkbox into the foreground of the current page,
    /// wrapped in `/ActualText` with an invisible glyph outside artifact
    /// content so copy-paste, Poppler extraction, and accessibility preserve
    /// the Unicode ballot-box character.
    pub(super) fn draw_checkbox(
        &mut self,
        mark: Mark,
        kind: Checkbox,
        size: f64,
        advance: f64,
        color: Rgb,
        at: (f64, f64),
    ) {
        let artifact = self.tags.is_artifact() || mark == Mark::Artifact;
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        write_checkbox_ops(
            &mut page.fg,
            &mut self.ts.fonts,
            kind,
            size,
            advance,
            color,
            at,
            artifact,
        );
    }
}
