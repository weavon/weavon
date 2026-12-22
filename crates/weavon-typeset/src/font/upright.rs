//! The glyphs of a line on a page with vertical lines. A CJK character stands
//! upright, and a Latin word lies on its side.

use super::*;
use crate::cjk::tategaki::{CELL_CENTER, Orientation, is_small_kana, orientation_after};
use crate::display::{Point, Turn};

/// The top of a glyph cell above the baseline, in em. It is the vertical
/// origin that a PDF reader takes for a font without `/DW2`.
pub(super) const CELL_TOP: f64 = 0.88;

/// The distance that a small kana moves to the right and up when the font has
/// no vertical form of it, in em.
const SMALL_KANA_SHIFT: f64 = 0.1;

/// The part of an upright glyph that can be outside its cell, in em.
const CELL_MARGIN: f64 = 0.1;

/// The length of a sideways text that needs [`Fonts::cell_space`], in em.
const SHORT_TEXT: f64 = 8.0;

/// One glyph of a run on the inline axis, in points.
pub(super) struct Step {
    pub(super) glyph: GlyphId,
    /// The distance that the run adds before the glyph.
    pub(super) gap: f64,
    pub(super) advance: f64,
}

/// A glyph that stands upright.
struct Upright {
    font: FontId,
    glyph: u16,
    text: RunText,
    /// The distances to the right and up on the paper, in em.
    shift: [f64; 2],
}

/// The runs of a turned line.
#[derive(Default)]
struct Line {
    runs: Vec<TextRun>,
    /// The position of the next glyph of the last run, when it can take one.
    cursor: Option<f64>,
}

impl Line {
    /// Adds a run of one glyph that starts at `at`.
    fn push(&mut self, run: TextRun, at: Point, advance: f64, scale: f64) {
        let spacing = run.letter_spacing.unwrap_or(0.0) * scale;
        if let (Some(cursor), Some(last)) = (self.cursor, self.runs.last_mut())
            && last.font == run.font
            && last.text == RunText::Glyphs
            && run.text == RunText::Glyphs
            && (last.origin).is_some_and(|last| last.at.block_from_end == at.block_from_end)
        {
            let unit = run.size * scale / 1000.0;
            let adjust = ((cursor - at.inline) / unit).round() as i32;
            if adjust != 0 {
                last.gaps.push(Gap {
                    glyphs_before: last.glyphs.len(),
                    adjust,
                });
            }
            last.glyphs.extend(run.glyphs);
            self.cursor = Some(cursor - f64::from(adjust) * unit + advance + spacing);
            return;
        }
        self.cursor = Some(at.inline + advance + spacing);
        self.runs.push(run);
    }
}

fn upright_at(at: Point, width: f64) -> Option<Origin> {
    Some(Origin {
        at,
        turn: Turn::Upright { width },
        skew: 0.0,
        block_scale: 1.0,
    })
}

impl Fonts {
    /// Returns the glyphs of a run, and the distance after the last one.
    pub(super) fn steps(&self, run: &TextRun, scale: f64) -> (Vec<Step>, f64) {
        let Some((variant, face)) = self.face_of(run.font) else {
            return (Vec::new(), 0.0);
        };
        let data = face.data.face();
        let unit = run.size / f64::from(data.units_per_em().max(1)) * scale;
        let mut gaps = run.gaps.iter().peekable();
        let mut gap_at = |index| {
            let gap = gaps.next_if(|gap| gap.glyphs_before == index);
            gap.map_or(0.0, |gap| {
                -f64::from(gap.adjust) / 1000.0 * run.size * scale
            })
        };
        let steps = (run.glyphs.iter().enumerate())
            .map(|(index, &code)| {
                let glyph = face.glyph_of(variant.codes, code);
                Step {
                    glyph,
                    gap: gap_at(index),
                    advance: match variant.codes {
                        Codes::Upright => run.size,
                        Codes::Glyphs | Codes::Pictures(_) => f64::from(data.advance(glyph)) * unit,
                    },
                }
            })
            .collect();
        (steps, gap_at(run.glyphs.len()))
    }

    pub(super) fn face_of(&self, font: FontId) -> Option<(&Variant, &Face)> {
        let variant = self.variants.iter().find(|variant| variant.id == font)?;
        Some((variant, self.faces.get(variant.face)?))
    }

    /// Turns the glyphs of a text for a page with vertical lines. The text
    /// keeps its place and its length on the line. `scale` is the scale of
    /// the text along the inline axis, and `mixed` tells that the line has
    /// upright characters.
    pub(crate) fn turned(&mut self, mut text: TextObject, scale: f64, mixed: bool) -> TextObject {
        let runs = std::mem::take(&mut text.runs);
        let Some(mut origin) = text.origin.take().or_else(|| runs.first()?.origin) else {
            return TextObject { runs, ..text };
        };
        let mut pen = origin.at.inline;
        let mut line = Line::default();
        let mut before = None;
        let mut runs = runs.into_iter().peekable();
        while let Some(run) = runs.next() {
            if let Some(at) = run.origin {
                (origin, pen) = (at, at.at.inline);
            }
            let sideways = |pen: f64| {
                let at = (pen, origin.at.block_from_end).into();
                Some(Origin { at, ..origin })
            };
            let start = pen;
            let (steps, tail) = self.steps(&run, scale);
            let shares_text = run.text == RunText::Joined
                || run.text != RunText::Glyphs && steps.len() > 1
                || runs.peek().is_some_and(|run| run.text == RunText::Joined);
            let glyphs: Vec<Option<Upright>> = (steps.iter().zip(&run.glyphs))
                .map(|(step, &code)| {
                    (!shares_text).then(|| self.upright(&run, code, step, &mut before))?
                })
                .collect();
            let whole = glyphs.iter().all(Option::is_none);
            line.cursor = None;
            for ((step, glyph), &code) in steps.iter().zip(glyphs).zip(&run.glyphs) {
                pen += step.gap;
                if let Some(glyph) = glyph {
                    self.push_upright(&mut line, &run, glyph, step.advance, pen, &origin);
                } else if !whole {
                    let one = TextRun {
                        origin: sideways(pen),
                        glyphs: vec![code],
                        gaps: Vec::new(),
                        ..run.clone()
                    };
                    let at = (pen, origin.at.block_from_end).into();
                    line.push(one, at, step.advance, scale);
                }
                pen += step.advance + run.letter_spacing.unwrap_or(0.0) * scale;
            }
            pen += tail;
            if whole {
                line.runs.push(TextRun {
                    origin: sideways(start),
                    ..run
                });
            }
        }
        TextObject {
            runs: if mixed {
                self.in_order(line.runs, scale)
            } else {
                line.runs
            },
            ..text
        }
    }

    /// Adds the space of [`Fonts::cell_space`] after each short sideways text.
    fn in_order(&mut self, runs: Vec<TextRun>, scale: f64) -> Vec<TextRun> {
        let mut ordered = Vec::with_capacity(runs.len());
        let mut runs = runs.into_iter().peekable();
        while let Some(mut run) = runs.next() {
            let shares_text = run.text == RunText::Joined
                || runs.peek().is_some_and(|run| run.text == RunText::Joined);
            let sideways = run.origin.filter(|origin| origin.turn == Turn::Inline);
            let (steps, _) = self.steps(&run, scale);
            let length: f64 = steps.iter().map(|step| step.gap + step.advance).sum();
            let text = (!shares_text && length < SHORT_TEXT * run.size)
                .then(|| self.text_of(&run))
                .flatten();
            let space = match (sideways, text) {
                (Some(origin), Some(text)) if !text.trim().is_empty() => {
                    run.text = RunText::Actual(text);
                    self.cell_space(origin.at.inline, origin.at.block_from_end, run.size)
                }
                _ => None,
            };
            ordered.push(run);
            ordered.extend(space);
        }
        ordered
    }

    fn push_upright(
        &mut self,
        line: &mut Line,
        run: &TextRun,
        glyph: Upright,
        advance: f64,
        pen: f64,
        origin: &Origin,
    ) {
        let size = run.size;
        let center = origin.at.block_from_end + CELL_CENTER * size + run.rise;
        let [right, up] = glyph.shift.map(|distance| distance * size);
        let picture = matches!(glyph.font, FontId::Pictures(_));
        let at = Point::from(if picture {
            (
                pen + advance / 2.0 + CELL_CENTER * size,
                center - advance / 2.0,
            )
        } else {
            (pen - (size - advance) / 2.0 - up, center + right)
        });
        let mut upright = TextRun {
            font: glyph.font,
            origin: upright_at(at, 1.0),
            rise: 0.0,
            text: glyph.text,
            glyphs: vec![glyph.glyph],
            gaps: Vec::new(),
            ..run.clone()
        };
        if !picture {
            line.push(upright, at, size, 1.0);
            return;
        }
        let text = std::mem::replace(&mut upright.text, RunText::Joined);
        let space = self.cell_space(pen, origin.at.block_from_end, size);
        line.cursor = None;
        line.runs
            .extend(space.clone().map(|run| TextRun { text, ..run }));
        line.runs.push(upright);
        line.runs.extend(space);
    }

    /// Returns a space in the direction of the upright glyphs, for a cell
    /// that starts at `pen`. Poppler takes the place and the direction of an
    /// `/ActualText` span from its first and its last glyph. It puts an
    /// upright glyph one cell before its place, so that a short text with a
    /// different direction needs this space to stay in order.
    fn cell_space(&mut self, pen: f64, baseline: f64, size: f64) -> Option<TextRun> {
        let space = self.runs(" ", Font::REGULAR, Direction::Ltr).pop()?;
        let face = self.variants.get(space.variant)?.face;
        let upright = self.upright_variant(face, false);
        Some(TextRun {
            font: self.variants.get(upright)?.id,
            size,
            bold: false,
            origin: upright_at((pen, baseline + CELL_CENTER * size).into(), 1.0),
            letter_spacing: None,
            rise: 0.0,
            text: RunText::Joined,
            glyphs: space.glyphs.iter().map(|&(glyph, _)| glyph).collect(),
            gaps: Vec::new(),
        })
    }

    /// Returns the text of a run, or `None` for a font that paths draw,
    /// because each of its words has a text.
    fn text_of(&self, run: &TextRun) -> Option<String> {
        let (variant, face) = self.face_of(run.font)?;
        if face.outlined {
            return None;
        }
        if let RunText::Actual(text) = &run.text {
            return Some(text.clone());
        }
        let codes = variant.codes;
        let glyphs = run.glyphs.iter().map(|&code| face.glyph_of(codes, code));
        let texts = glyphs.filter_map(|glyph| face.text_of(glyph, codes));
        Some(texts.flatten().collect())
    }

    /// Returns the upright form of a glyph, or `None` when it lies on its
    /// side. `before` is the character before the glyph, and becomes the
    /// character of the glyph.
    fn upright(
        &mut self,
        run: &TextRun,
        code: u16,
        step: &Step,
        before: &mut Option<char>,
    ) -> Option<Upright> {
        let variant = self
            .variants
            .iter()
            .find(|variant| variant.id == run.font)?;
        let (index, bold, codes) = (variant.face, variant.bold, variant.codes);
        let face = self.faces.get_mut(index)?;
        let chars: Vec<char> = match &run.text {
            RunText::Actual(text) => text.chars().collect(),
            _ => face.text_of(step.glyph, codes)?.to_vec(),
        };
        let &c = chars.first()?;
        let before = before.replace(c);
        if let Codes::Pictures(_) = codes {
            return (!c.is_whitespace()).then(|| Upright {
                font: run.font,
                glyph: code,
                text: RunText::Actual(chars.iter().collect()),
                shift: [0.0; 2],
            });
        }
        let data = face.data.face();
        let em = f64::from(data.units_per_em().max(1));
        let form = data.gsub_single(*b"vert", step.glyph);
        let (glyph, shift) = match orientation_after(before, c) {
            Orientation::Sideways => return None,
            Orientation::FormOrSideways => (form?, [0.0; 2]),
            Orientation::FormOrUpright => match form {
                Some(form) => (form, [0.0; 2]),
                None => (step.glyph, shift_of(c, data.ink_box(step.glyph), em)),
            },
            Orientation::Upright if step.advance < 0.9 * run.size => {
                let ink = data.ink_box(step.glyph)?;
                let [low, high] = [ink.y_min, ink.y_max].map(|y| f64::from(y) / em);
                // A narrow glyph of a Latin font, for example `§`, can be higher
                // than its cell.
                if high - low > step.advance / run.size + CELL_MARGIN {
                    return None;
                }
                (step.glyph, [0.0, CELL_CENTER - (low + high) / 2.0])
            }
            Orientation::Upright => (step.glyph, [0.0; 2]),
        };
        let text = if glyph == step.glyph {
            run.text.clone()
        } else if face.maps_to(glyph, &chars) {
            RunText::Glyphs
        } else {
            RunText::Actual(chars.iter().collect())
        };
        let variant = self.upright_variant(index, bold);
        Some(Upright {
            font: self.variants.get(variant)?.id,
            glyph: glyph.0,
            text,
            shift,
        })
    }

    /// Makes a text object of a short number that stands upright in one cell
    /// of a vertical line (tate-chu-yoko). `at` is the start of the cell on
    /// the baseline of the line.
    pub(crate) fn number_in_cell(
        &mut self,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
    ) -> Option<TextObject> {
        let mut object =
            self.text_object(text, font, size, color, at, Direction::Ltr, 1.0, false)?;
        let center = at.1 + CELL_CENTER * size;
        if let ([_], [run]) = (text.as_bytes(), object.runs.as_mut_slice()) {
            let (variant, _) = self.face_of(run.font)?;
            let upright = self.upright_variant(variant.face, variant.bold);
            run.font = self.variants.get(upright)?.id;
            run.origin = upright_at((at.0, center).into(), 1.0);
        } else {
            let width = self.measure(text, font) * size;
            let scale = (size / width).min(1.0);
            let start = (at.0 + CELL_TOP * size, center - width * scale / 2.0).into();
            if let Some(first) = object.runs.first_mut() {
                first.origin = upright_at(start, scale);
            }
            for run in &mut object.runs {
                run.text = RunText::Glyphs;
            }
            let space = self.cell_space(at.0, at.1, size);
            object.runs.splice(..0, space.clone());
            object.runs.extend(space);
            object.actual = Some(text.to_owned());
        }
        object.origin = None;
        Some(object)
    }
}

/// Returns the distances to the right and up that move a glyph without a
/// vertical form to its place in the cell, in em.
fn shift_of(c: char, ink: Option<weavon_font::Rect>, em: f64) -> [f64; 2] {
    if is_small_kana(c) {
        return [SMALL_KANA_SHIFT; 2];
    }
    let Some(ink) = ink.filter(|_| matches!(c, '、' | '。' | '，' | '．')) else {
        return [0.0; 2];
    };
    // The mark goes from the bottom left corner of its cell to the opposite
    // corner.
    let twice = |low: i16, high: i16| (f64::from(low) + f64::from(high)) / em;
    [
        1.0 - twice(ink.x_min, ink.x_max),
        2.0 * CELL_CENTER - twice(ink.y_min, ink.y_max),
    ]
}
