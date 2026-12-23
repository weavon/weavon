use super::super::display::{Gap, Origin, RunText, TextObject, TextRun, Turn};
use super::super::font::FontId;
use super::*;

impl<'d> Layout<'d, '_> {
    pub(super) fn show_object(&mut self, mark: Mark, object: Option<TextObject>) {
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        if let Some(mut object) = object {
            if self.s.vertical {
                let scale = page.fg.text_scale();
                object = self
                    .ts
                    .fonts
                    .turned(object, scale, self.line_has_upright_text);
            }
            self.ts.fonts.draw(&mut page.fg, object);
        }
    }

    pub(super) fn show_cell(
        &mut self,
        mark: Mark,
        text: &str,
        style: &RunStyle,
        size: f64,
        at: (f64, f64),
    ) {
        let object = (self.ts.fonts).number_in_cell(text, style.font(), size, style.color, at);
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        if let Some(object) = object {
            self.ts.fonts.draw(&mut page.fg, object);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_text(
        &mut self,
        mark: Mark,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        let object = (self.ts.fonts).text_object(text, font, size, color, at, dir, 1.0, false);
        self.show_object(mark, object);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_text_prefer_cjk(
        &mut self,
        mark: Mark,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        let object = (self.ts.fonts).text_object(text, font, size, color, at, dir, 1.0, true);
        self.show_object(mark, object);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(super) fn show_text_with_actual(
        &mut self,
        mark: Mark,
        text: &str,
        actual: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
    ) {
        if self.tags.is_artifact() || mark == Mark::Artifact {
            self.show_text(mark, text, font, size, color, at, dir);
            return;
        }
        if self.s.vertical {
            let object = (self.ts.fonts).text_object(text, font, size, color, at, dir, 1.0, false);
            let object = object.map(|mut object| {
                for run in &mut object.runs {
                    run.text = RunText::Joined;
                }
                if let Some(first) = object.runs.first_mut() {
                    first.text = RunText::Actual(actual.to_owned());
                }
                object
            });
            self.show_object(mark, object);
            return;
        }
        let index = self.page;
        let Some(page) = self.pages.get_mut(index) else {
            return;
        };
        self.tags.mark(&mut page.fg, index, mark);
        (self.ts.fonts).show_with_actual(
            &mut page.fg,
            text,
            actual,
            font,
            size,
            color,
            at,
            dir,
            1.0,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one justified text run needs each value"
    )]
    pub(super) fn show_justified_text(
        &mut self,
        mark: Mark,
        pieces: &[LinePiece<'_>],
        font: Font,
        size: f64,
        color: Rgb,
        y: f64,
        tz: f64,
        cjk_precise: bool,
        prefer_cjk: bool,
    ) {
        if cjk_precise
            && let Some((font, glyphs)) =
                cjk_single_glyphs(&mut self.ts.fonts, pieces, font, prefer_cjk)
        {
            let object = cjk_glyph_run(&glyphs, font, color, size, y, tz);
            self.show_object(mark, Some(object));
            return;
        }
        if !(prefer_cjk && self.ts.fonts.has_cjk_fallback())
            && let Some(object) = plain_line(
                &mut self.ts.fonts,
                pieces,
                font,
                size,
                color,
                y,
                tz,
                cjk_precise,
            )
        {
            self.show_object(mark, Some(object));
            return;
        }
        let objects: Vec<Option<TextObject>> = pieces
            .iter()
            .map(|&LinePiece { text, start, .. }| {
                let at = (start, y);
                let dir = Direction::Ltr;
                (self.ts.fonts).text_object(text, font, size, color, at, dir, 1.0, prefer_cjk)
            })
            .collect();
        match merged_line(&objects, pieces, size, tz, cjk_precise) {
            Some(line) => self.show_object(mark, Some(line)),
            None => {
                for object in objects {
                    self.show_object(mark, object);
                }
            }
        }
    }

    /// Interns a style and adds the NFC-normalized words of a text.
    pub(super) fn words(
        &mut self,
        out: &mut Vec<Piece>,
        text: &str,
        style: &RunStyle,
    ) -> Result<()> {
        let id = self.ts.intern(style)?;
        let norm = normalize_nfc(text);
        let (caps, strictness, word_break) = (style.caps, self.s.line_break, self.s.word_break);
        let mut rest = &*norm;
        while let Some((words, cell, after)) = self.split_cell(rest, id, out) {
            push_words_with(out, words, id, caps, strictness, word_break);
            out.push(Piece::Ruby(Box::new(cell)));
            rest = after;
        }
        push_words_with(out, rest, id, caps, strictness, word_break);
        Ok(())
    }
}

/// One styled piece of a justified line.
pub(super) struct LinePiece<'a> {
    pub(super) text: &'a str,
    pub(super) start: f64,
    pub(super) width: f64,
    pub(super) space_after: f64,
}

struct CjkGlyph {
    id: u16,
    x: f64,
    width: f64,
}

fn cjk_single_glyphs(
    fonts: &mut Fonts,
    pieces: &[LinePiece<'_>],
    font: Font,
    prefer_cjk: bool,
) -> Option<(FontId, Vec<CjkGlyph>)> {
    let mut shared: Option<FontId> = None;
    let mut glyphs = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let mut it = piece.text.chars();
        let (Some(ch), None) = (it.next(), it.next()) else {
            return None;
        };
        let (id, glyph) = fonts.resolve_single_glyph_cjk(ch, font, prefer_cjk)?;
        if *shared.get_or_insert(id) != id {
            return None;
        }
        glyphs.push(CjkGlyph {
            id: glyph,
            x: piece.start,
            width: piece.width,
        });
    }
    Some((shared?, glyphs))
}

fn cjk_glyph_run(
    glyphs: &[CjkGlyph],
    font: FontId,
    color: Rgb,
    size: f64,
    y: f64,
    tz: f64,
) -> TextObject {
    let tz_scale = tz / 100.0;
    let denom = (size * tz_scale).max(1e-6);
    // Find the dominant inter-glyph gap via O(N) majority vote, so that
    // the letter spacing carries uniform CJK justification.
    let mut cand_q = 0i32;
    let mut votes = 0i32;
    let space = |pair: &[CjkGlyph]| {
        let gap = match pair {
            [a, b] => b.x - (a.x + a.width),
            _ => 0.0,
        };
        (gap, (gap * 1000.0).round() as i32)
    };
    for pair in glyphs.windows(2) {
        let (_, q) = space(pair);
        if votes == 0 {
            cand_q = q;
            votes = 1;
        } else if (q - cand_q).abs() <= 2 {
            votes += 1;
        } else {
            votes -= 1;
        }
    }
    let mut cand_sum = 0.0f64;
    let mut cand_matches = 0usize;
    for pair in glyphs.windows(2) {
        let (gap, q) = space(pair);
        if (q - cand_q).abs() <= 2 {
            cand_sum += gap;
            cand_matches += 1;
        }
    }
    let letter_spacing = if cand_matches >= 3 && cand_q.abs() >= 5 {
        let mean_gap = cand_sum / (cand_matches as f64);
        let raw_tc = mean_gap / tz_scale.max(1e-6);
        (raw_tc * 10_000.0).round() / 10_000.0
    } else {
        0.0
    };
    let spacing_scaled = letter_spacing * tz_scale;

    let start = glyphs.first().map_or(0.0, |glyph| glyph.x);
    let mut cursor = start;
    let mut gaps = Vec::new();
    for (index, (glyph, next)) in glyphs.iter().zip(glyphs.iter().skip(1)).enumerate() {
        cursor += glyph.width + spacing_scaled;
        let adjust = (-(next.x - cursor) / denom * 1000.0).round() as i32;
        if adjust != 0 {
            gaps.push(Gap {
                glyphs_before: index + 1,
                adjust,
            });
            cursor -= f64::from(adjust) / 1000.0 * denom;
        }
    }
    TextObject {
        color,
        bold_width: None,
        origin: Some(Origin {
            at: (start, y).into(),
            turn: Turn::Inline,
            skew: 0.0,
            block_scale: 1.0,
        }),
        actual: None,
        runs: vec![TextRun {
            font,
            size,
            bold: false,
            origin: None,
            letter_spacing: (letter_spacing != 0.0).then_some(letter_spacing),
            rise: 0.0,
            text: RunText::Glyphs,
            glyphs: glyphs.iter().map(|glyph| glyph.id).collect(),
            gaps,
            written: None,
        }],
    }
}

/// Returns the same text object as [`merged_line`] for a line of plain text.
#[expect(
    clippy::too_many_arguments,
    reason = "one justified text run needs each value"
)]
pub(super) fn plain_line(
    fonts: &mut Fonts,
    pieces: &[LinePiece<'_>],
    font: Font,
    size: f64,
    color: Rgb,
    y: f64,
    tz: f64,
    cjk_precise: bool,
) -> Option<TextObject> {
    let denom = (size * (tz / 100.0)).max(1e-6);
    let glyphs = pieces.iter().map(|piece| piece.text.len()).sum();
    let gaps = 2 * pieces.len();
    let mut pieces = pieces.iter().filter(|piece| !piece.text.is_empty());
    let first = pieces.next()?;
    let mut line = fonts.plain_object(first.text, font, size, color, (first.start, y), 1.0)?;
    let run = line.runs.first_mut()?;
    run.glyphs.reserve_exact(glyphs);
    run.gaps.reserve_exact(gaps);
    if run.bold {
        return None;
    }
    let (mut cursor, mut space) = (first.start + first.width, first.space_after);
    for piece in pieces {
        let distance = if cjk_precise {
            piece.start - cursor
        } else {
            space
        };
        let adjust = (-distance / denom * 1000.0).round() as i32;
        run.gaps.push(Gap {
            glyphs_before: run.glyphs.len(),
            adjust,
        });
        let id = fonts.push_plain(piece.text, font, &mut run.glyphs, &mut run.gaps)?;
        if fonts.variants.get(id)?.id != run.font {
            return None;
        }
        cursor -= f64::from(adjust) / 1000.0 * denom;
        cursor += piece.width;
        space = piece.space_after;
    }
    // The PDF of a merged line is always an array of strings, and one gap makes
    // the array.
    if run.gaps.is_empty() {
        run.gaps.push(Gap {
            glyphs_before: run.glyphs.len(),
            adjust: 0,
        });
    }
    Some(line)
}

fn merged_line(
    objects: &[Option<TextObject>],
    pieces: &[LinePiece<'_>],
    size: f64,
    tz: f64,
    cjk_precise: bool,
) -> Option<TextObject> {
    let denom = (size * (tz / 100.0)).max(1e-6);
    let mut line: Option<TextObject> = None;
    let (mut cursor, mut space) = (0.0, 0.0);
    for (object, piece) in objects.iter().zip(pieces) {
        let Some(object) = object else {
            continue;
        };
        let [shown] = object.runs.as_slice() else {
            return None;
        };
        if shown.bold || shown.rise != 0.0 || shown.text != RunText::Glyphs {
            return None;
        }
        let Some(run) = line.as_mut().and_then(|line| line.runs.first_mut()) else {
            line = Some(object.clone());
            (cursor, space) = (piece.start + piece.width, piece.space_after);
            continue;
        };
        if shown.font != run.font {
            return None;
        }
        let distance = if cjk_precise {
            piece.start - cursor
        } else {
            space
        };
        let adjust = (-distance / denom * 1000.0).round() as i32;
        let before = run.glyphs.len();
        // The gap before a mark is a part of the width of its piece.
        let last = run.gaps.pop_if(|gap| gap.glyphs_before == before);
        let (lead, gaps) = match shown.gaps.as_slice() {
            [lead, gaps @ ..] if lead.glyphs_before == 0 => (lead.adjust, gaps),
            gaps => (0, gaps),
        };
        run.gaps.push(Gap {
            glyphs_before: before,
            adjust: last.map_or(0, |gap| gap.adjust) + adjust + lead,
        });
        run.gaps.extend(gaps.iter().map(|gap| Gap {
            glyphs_before: before + gap.glyphs_before,
            adjust: gap.adjust,
        }));
        run.glyphs.extend_from_slice(&shown.glyphs);
        cursor -= f64::from(adjust) / 1000.0 * denom;
        cursor += piece.width;
        space = piece.space_after;
    }
    let run = line.as_mut()?.runs.first_mut()?;
    // The PDF of a merged line is always an array of strings, and one gap makes
    // the array.
    if run.gaps.is_empty() {
        run.gaps.push(Gap {
            glyphs_before: run.glyphs.len(),
            adjust: 0,
        });
    }
    line
}
