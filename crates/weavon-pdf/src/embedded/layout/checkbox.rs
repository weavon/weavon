use super::super::display::{Cap, HiddenGlyph, Join, PaintOp, Path, Pen, Segment, Shape, Symbol};
use super::*;

/// Measures text at `size`, using BiDi-aware shaping when RTL is present and
/// replacing Unicode ballot boxes (`☐`, `☑`, `☒`) with their vector checkbox
/// advance widths.
pub(in super::super) fn measure_text_with_checkboxes_dir(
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
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        return fonts.measure(text, font) * size;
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
pub(in super::super) fn draw_text_with_checkboxes(
    fonts: &mut Fonts,
    out: &mut DisplayList,
    text: &str,
    font: Font,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    artifact: bool,
    base_dir: Direction,
) {
    let has_rtl = base_dir == Direction::Rtl || text.chars().any(is_rtl);
    if !text.chars().any(|c| Checkbox::from_char(c).is_some()) {
        if !has_rtl {
            fonts.show(out, text, font, size, color, (x, y), Direction::Ltr, 1.0);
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
                    draw_checkbox_symbol(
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

/// Poppler `pdftotext` drops the character of an `/ActualText` span that has
/// no glyph, so the symbol has a hidden space glyph.
#[expect(
    clippy::too_many_arguments,
    reason = "checkbox drawing requires geometry, font table, color, and artifact state"
)]
pub(super) fn draw_checkbox_symbol(
    out: &mut DisplayList,
    fonts: &mut Fonts,
    kind: Checkbox,
    size: f64,
    advance: f64,
    color: Rgb,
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
            run.glyphs.first().and_then(|&(glyph, _)| {
                let font = fonts.variants.get(run.variant)?.id;
                let glyph_em = if !runs.is_empty() {
                    fonts.measure(" ", Font::REGULAR)
                } else {
                    fonts.measure(".", Font::REGULAR)
                };
                let inline_scale = if glyph_em > 0.0 && size > 0.0 {
                    (advance / (glyph_em * size)).clamp(0.1, 10.0)
                } else {
                    1.0
                };
                Some(HiddenGlyph {
                    font,
                    size,
                    inline_scale,
                    at: (x, y).into(),
                    glyph,
                })
            })
        })
    } else {
        None
    };
    let mut paths = vec![Path {
        pen: Pen::stroke(color, stroke).with_ends(Cap::Butt, Join::Miter),
        shape: Shape::Rect([bx, by, side, side].into()),
        paint: PaintOp::Stroke,
    }];
    let at = |dx: f64, dy: f64| (bx + dx, by + dy).into();
    let mut mark = |join: Option<Join>, segments: Vec<Segment>| {
        paths.push(Path {
            pen: Pen {
                cap: Some(Cap::Round),
                join,
                ..Pen::default()
            },
            shape: Shape::Segments(segments),
            paint: PaintOp::Stroke,
        });
    };
    match kind {
        Checkbox::Unchecked => {}
        Checkbox::Checked => mark(
            Some(Join::Round),
            vec![
                Segment::Move(at(side * 0.20, side * 0.50)),
                Segment::Line(at(side * 0.42, side * 0.24)),
                Segment::Line(at(side * 0.80, side * 0.74)),
            ],
        ),
        Checkbox::Crossed => {
            let lo = side * 0.22;
            let hi = side * 0.78;
            mark(
                None,
                vec![
                    Segment::Move(at(lo, lo)),
                    Segment::Line(at(hi, hi)),
                    Segment::Move(at(lo, hi)),
                    Segment::Line(at(hi, lo)),
                ],
            );
        }
    }
    out.push(DrawOp::Symbol(Symbol {
        actual: (!artifact).then(|| kind.as_str()),
        paths,
        glyph: invisible,
    }));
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
        draw_checkbox_symbol(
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
