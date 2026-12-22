//! Text in a font that a document must not embed. Each word becomes paths
//! with a hidden glyph, and `/ActualText` keeps the text of the word.

use weavon_font::PathSink;

use super::upright::CELL_TOP;
use super::*;
use crate::cjk::tategaki::CELL_CENTER;
use crate::display::{PaintOp, Path, Pen, Point, Segment, Shape, Symbol, Turn};

/// A gap that is wider than this part of an em starts a new word.
const WORD_GAP: f64 = 0.15;

/// The paths of one word.
struct Word {
    text: String,
    start: f64,
    end: f64,
    segments: Vec<Segment>,
}

impl Fonts {
    /// Adds a text object to a page.
    pub(crate) fn draw(&mut self, out: &mut DisplayList, text: TextObject) {
        if !self.outlined || !text.runs.iter().any(|run| self.is_outlined(run.font)) {
            out.push(DrawOp::Text(text));
            return;
        }
        let TextObject {
            color,
            bold_width,
            mut origin,
            actual,
            runs,
        } = text;
        let marked = actual.is_some();
        if let Some(actual) = actual {
            out.push(DrawOp::BeginActual(actual));
        }
        let scale = out.text_scale();
        let mut runs = runs.into_iter().peekable();
        while let Some(mut run) = runs.next() {
            let mut joined = Vec::new();
            while let Some(next) = runs.next_if(|run| run.text == RunText::Joined) {
                joined.push(next);
            }
            let Some(at) = run.origin.or(origin) else {
                continue;
            };
            let (words, end) = self.words(std::iter::once(&run).chain(&joined), at, scale);
            if self.is_outlined(run.font) {
                let actual = match std::mem::replace(&mut run.text, RunText::Glyphs) {
                    RunText::Actual(actual) if !marked => Some(actual),
                    _ => None,
                };
                let for_words = actual.is_none() && !marked;
                let for_run = actual.is_some();
                let baseline = match run.font {
                    FontId::Upright(_) => at.at.block_from_end - CELL_CENTER * run.size,
                    _ => at.at.block_from_end,
                };
                if let Some(actual) = actual {
                    out.push(DrawOp::BeginActual(actual));
                }
                for word in words {
                    if for_words {
                        out.push(DrawOp::BeginActual(word.text));
                    }
                    let start = (word.start, baseline);
                    let width = (word.end - word.start) / scale;
                    let shape = Shape::Segments(word.segments);
                    let outline = bold_width.filter(|_| run.bold).map(|width| Path {
                        pen: Pen::stroke(color, width),
                        shape: shape.clone(),
                        paint: PaintOp::Stroke,
                    });
                    let fill = Path {
                        pen: Pen::fill(color),
                        shape,
                        paint: PaintOp::Fill,
                    };
                    out.push(DrawOp::Symbol(Symbol {
                        actual: None,
                        paths: [fill].into_iter().chain(outline).collect(),
                        glyph: self.hidden_glyph(run.size, width, start),
                    }));
                    if for_words {
                        out.push(DrawOp::End);
                    }
                }
                if for_run {
                    out.push(DrawOp::End);
                }
            } else {
                run.origin = None;
                out.push(DrawOp::Text(TextObject {
                    color,
                    bold_width: bold_width.filter(|_| run.bold),
                    origin: Some(at),
                    actual: None,
                    runs: [run].into_iter().chain(joined).collect(),
                }));
            }
            origin = Some(Origin {
                at: (end, at.at.block_from_end).into(),
                ..at
            });
        }
        if marked {
            out.push(DrawOp::End);
        }
    }

    fn is_outlined(&self, font: FontId) -> bool {
        !matches!(font, FontId::Pictures(_))
            && (self.face_of(font)).is_some_and(|(_, face)| face.outlined)
    }

    /// Returns the words of the runs as paths, and the end of the last run.
    fn words<'a>(
        &self,
        runs: impl Iterator<Item = &'a TextRun>,
        mut origin: Origin,
        scale: f64,
    ) -> (Vec<Word>, f64) {
        let mut pen = origin.at.inline;
        let mut words: Vec<Word> = Vec::new();
        let mut start = true;
        for run in runs {
            if let Some(at) = run.origin {
                (origin, pen) = (at, at.at.inline);
            }
            let Some((variant, face)) = self.face_of(run.font) else {
                continue;
            };
            let codes = variant.codes;
            let data = face.data.face();
            let unit = run.size / f64::from(data.units_per_em().max(1));
            let (steps, tail) = self.steps(run, scale);
            for step in steps {
                pen += step.gap;
                // The gap before a mark puts the mark over its base.
                start |= step.advance > 0.0 && step.gap > WORD_GAP * run.size * scale;
                if start || words.is_empty() {
                    words.push(Word {
                        text: String::new(),
                        start: pen,
                        end: pen,
                        segments: Vec::new(),
                    });
                    start = false;
                }
                if let Some(word) = words.last_mut() {
                    word.text
                        .extend(face.text_of(step.glyph, codes).unwrap_or_default());
                    // A space ends its word.
                    start = word.text.ends_with(char::is_whitespace);
                    word.end = pen + step.advance;
                    if face.outlined {
                        let Point {
                            inline,
                            block_from_end: block,
                        } = origin.at;
                        let (at, x, y) = match origin.turn {
                            Turn::Inline => (
                                [
                                    pen + origin.skew * run.rise,
                                    block + origin.block_scale * run.rise,
                                ],
                                [unit * scale, 0.0],
                                [origin.skew * unit, origin.block_scale * unit],
                            ),
                            Turn::Upright { width } => {
                                let half = f64::from(data.advance(step.glyph)) * unit / 2.0;
                                let at = if codes == Codes::Upright {
                                    [pen + CELL_TOP * run.size, block - half]
                                } else {
                                    [inline, block + (pen - inline) * width]
                                };
                                (at, [0.0, unit * width], [-unit, 0.0])
                            }
                        };
                        let mut trace = Trace {
                            segments: &mut word.segments,
                            at,
                            x,
                            y,
                            last: (0.0, 0.0),
                        };
                        // A damaged outline draws nothing, and its text stays.
                        let _ = data.outline(step.glyph, &mut trace);
                    }
                }
                pen += step.advance + run.letter_spacing.unwrap_or(0.0) * scale;
            }
            pen += tail;
        }
        (words, pen)
    }
}

/// Writes the outline of a glyph as segments on the page. The arrays have a
/// distance along the line and a distance across it.
struct Trace<'a> {
    segments: &'a mut Vec<Segment>,
    at: [f64; 2],
    /// The distances of one font unit along x and along y.
    x: [f64; 2],
    y: [f64; 2],
    last: (f32, f32),
}

impl Trace<'_> {
    fn point(&self, x: f32, y: f32) -> Point {
        let (x, y) = (f64::from(x), f64::from(y));
        let on = |axis: usize| self.at[axis] + self.x[axis] * x + self.y[axis] * y;
        (on(0), on(1)).into()
    }
}

impl PathSink for Trace<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.segments.push(Segment::Move(self.point(x, y)));
        self.last = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.segments.push(Segment::Line(self.point(x, y)));
        self.last = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.last;
        let near = |from: f32, control: f32| from + (control - from) * 2.0 / 3.0;
        self.cubic_to(near(x0, x1), near(y0, y1), near(x, x1), near(y, y1), x, y);
    }

    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let curve = Segment::Curve(self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        self.segments.push(curve);
        self.last = (x, y);
    }

    fn close(&mut self) {
        self.segments.push(Segment::Close);
    }
}
