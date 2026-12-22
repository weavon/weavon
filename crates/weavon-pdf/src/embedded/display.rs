//! Typed drawing operations on logical axes. The layout makes them, and an
//! output writes them. This module knows no output.

use super::font::{FontId, Rgb};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum WritingMode {
    HorizontalTb,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the layout has no vertical text yet")
    )]
    VerticalRl {
        inline_size: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Point {
    pub(super) inline: f64,
    pub(super) block_from_end: f64,
}

impl From<(f64, f64)> for Point {
    fn from((inline, block_from_end): (f64, f64)) -> Self {
        Self {
            inline,
            block_from_end,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub(super) origin: Point,
    pub(super) inline_size: f64,
    pub(super) block_size: f64,
}

impl From<[f64; 4]> for Rect {
    fn from([inline, block_from_end, inline_size, block_size]: [f64; 4]) -> Self {
        Self {
            origin: (inline, block_from_end).into(),
            inline_size,
            block_size,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Join {
    Miter,
    Round,
}

/// `None` keeps the state of the path before it.
#[derive(Clone, Debug, Default)]
pub(super) struct Pen {
    pub(super) stroke: Option<Rgb>,
    pub(super) fill: Option<Rgb>,
    pub(super) width: Option<f64>,
    pub(super) cap: Option<Cap>,
    pub(super) join: Option<Join>,
}

impl Pen {
    pub(super) fn fill(color: Rgb) -> Self {
        Self {
            fill: Some(color),
            ..Self::default()
        }
    }

    pub(super) fn stroke(color: Rgb, width: f64) -> Self {
        Self {
            stroke: Some(color),
            width: Some(width),
            ..Self::default()
        }
    }

    pub(super) fn with_ends(mut self, cap: Cap, join: Join) -> Self {
        (self.cap, self.join) = (Some(cap), Some(join));
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Segment {
    Move(Point),
    Line(Point),
    Curve(Point, Point, Point),
    Close,
}

impl Segment {
    pub(super) fn circle(
        at: &dyn Fn(f64, f64) -> Point,
        (cx, cy): (f64, f64),
        radius: f64,
    ) -> Vec<Self> {
        let k = radius * 0.552_284_75;
        let (left, right) = (cx - radius, cx + radius);
        let (low, high) = (cy - radius, cy + radius);
        vec![
            Self::Move(at(right, cy)),
            Self::Curve(at(right, cy + k), at(cx + k, high), at(cx, high)),
            Self::Curve(at(cx - k, high), at(left, cy + k), at(left, cy)),
            Self::Curve(at(left, cy - k), at(cx - k, low), at(cx, low)),
            Self::Curve(at(cx + k, low), at(right, cy - k), at(right, cy)),
        ]
    }
}

#[derive(Clone, Debug)]
pub(super) enum Shape {
    Rect(Rect),
    Segments(Vec<Segment>),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum PaintOp {
    Fill,
    Stroke,
    CloseStroke,
}

#[derive(Clone, Debug)]
pub(super) struct Path {
    pub(super) pen: Pen,
    pub(super) shape: Shape,
    pub(super) paint: PaintOp,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Origin {
    pub(super) at: Point,
    pub(super) skew: f64,
    pub(super) block_scale: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Gap {
    pub(super) glyphs_before: usize,
    /// The distance that the next glyph moves back, in 1/1000 em.
    pub(super) adjust: i32,
}

#[derive(Clone, Debug)]
pub(super) struct TextRun {
    pub(super) font: FontId,
    pub(super) size: f64,
    pub(super) bold: bool,
    pub(super) origin: Option<Origin>,
    pub(super) letter_spacing: Option<f64>,
    pub(super) actual: Option<String>,
    pub(super) glyphs: Vec<u16>,
    pub(super) gaps: Vec<Gap>,
}

/// The object has an origin, or each run has its own origin.
#[derive(Clone, Debug)]
pub(super) struct TextObject {
    pub(super) color: Rgb,
    /// The line width of the bold runs. An object with a bold run needs it.
    pub(super) bold_width: Option<f64>,
    pub(super) origin: Option<Origin>,
    pub(super) actual: Option<String>,
    pub(super) runs: Vec<TextRun>,
}

#[derive(Clone, Debug)]
pub(super) struct HiddenGlyph {
    pub(super) font: FontId,
    pub(super) size: f64,
    pub(super) inline_scale: f64,
    pub(super) at: Point,
    pub(super) glyph: u16,
}

#[derive(Clone, Debug)]
pub(super) struct Symbol {
    pub(super) actual: Option<&'static str>,
    pub(super) paths: Vec<Path>,
    pub(super) glyph: Option<HiddenGlyph>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Artifact {
    Layout,
    Header,
    Footer,
    Background,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Saved {
    Unchanged,
    Shift(f64),
    Cap(Cap),
    Clip(Rect),
}

#[derive(Clone, Debug)]
pub(super) enum DrawOp {
    BeginTagged { tag: &'static str, mcid: usize },
    BeginArtifact(Artifact),
    BeginActual(String),
    End,
    Save(Saved),
    Restore,
    PaperTransform([f64; 6]),
    Fade,
    ScaleText(f64),
    Path(Path),
    Symbol(Symbol),
    Image { index: usize, rect: Rect },
    Text(TextObject),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Canvas {
    pub(super) mode: WritingMode,
    pub(super) write: fn(&mut String, &DrawOp, WritingMode),
}

/// A canvas that writes the debug form of each operation.
#[cfg(test)]
pub(super) const TEST_CANVAS: Canvas = Canvas {
    mode: WritingMode::HorizontalTb,
    write: |out, op, _| {
        let _ = std::fmt::Write::write_fmt(out, format_args!("{op:?}\n"));
    },
};

#[derive(Clone, Debug)]
pub(super) struct DisplayList {
    canvas: Canvas,
    ops: Vec<DrawOp>,
    /// The size of the output, so that the layout can stop at the output limit.
    bytes: usize,
    scratch: String,
}

impl DisplayList {
    pub(super) fn new(canvas: Canvas) -> Self {
        Self {
            canvas,
            ops: Vec::new(),
            bytes: 0,
            scratch: String::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn ops(&self) -> &[DrawOp] {
        &self.ops
    }

    /// Returns the output of the operations, in the form that the canvas gives
    /// to each one.
    pub(super) fn output(&self) -> String {
        let mut out = String::with_capacity(self.bytes);
        for op in &self.ops {
            (self.canvas.write)(&mut out, op, self.canvas.mode);
        }
        debug_assert_eq!(out.len(), self.bytes);
        out
    }

    pub(super) fn byte_len(&self) -> usize {
        self.bytes
    }

    pub(super) fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    #[inline(never)]
    pub(super) fn push(&mut self, op: DrawOp) {
        self.scratch.clear();
        (self.canvas.write)(&mut self.scratch, &op, self.canvas.mode);
        self.bytes += self.scratch.len();
        self.ops.push(op);
    }

    pub(super) fn append(&mut self, mut other: Self) {
        debug_assert_eq!(self.canvas.mode, other.canvas.mode);
        self.bytes += other.bytes;
        self.ops.append(&mut other.ops);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded::graphics::NoGraphics;
    use crate::embedded::{Context, DocInfo, EmbeddedPdfOptions, Fonts, css, layout, settings};
    use weavon_ast::{Block, Inline, Pandoc};

    const MODES: [WritingMode; 2] = [
        WritingMode::HorizontalTb,
        WritingMode::VerticalRl {
            inline_size: 841.89,
        },
    ];

    fn kind(op: &DrawOp) -> usize {
        match op {
            DrawOp::BeginTagged { .. } => 0,
            DrawOp::BeginArtifact(_) => 1,
            DrawOp::BeginActual(_) => 2,
            DrawOp::End => 3,
            DrawOp::Save(_) => 4,
            DrawOp::Restore => 5,
            DrawOp::PaperTransform(_) => 6,
            DrawOp::Fade => 7,
            DrawOp::ScaleText(_) => 8,
            DrawOp::Path(_) => 9,
            DrawOp::Symbol(_) => 10,
            DrawOp::Image { .. } => 11,
            DrawOp::Text(_) => 12,
        }
    }

    fn operations(next: &mut dyn FnMut() -> f64) -> Vec<DrawOp> {
        let color = [next(), next(), next()];
        let at = Point::from((next(), next()));
        let rect = Rect::from([next(), next(), next(), next()]);
        let path = Path {
            pen: Pen::stroke(color, next()).with_ends(Cap::Round, Join::Miter),
            shape: Shape::Segments(vec![
                Segment::Move(at),
                Segment::Line(at),
                Segment::Curve(at, at, at),
                Segment::Close,
            ]),
            paint: PaintOp::CloseStroke,
        };
        let origin = Origin {
            at,
            skew: next(),
            block_scale: next(),
        };
        let run = TextRun {
            font: FontId(17),
            size: next(),
            bold: true,
            origin: Some(origin),
            letter_spacing: Some(next()),
            actual: Some("\u{1F600}a".to_owned()),
            glyphs: vec![0, 9, 65_535],
            gaps: vec![
                Gap {
                    glyphs_before: 1,
                    adjust: next() as i32,
                },
                Gap {
                    glyphs_before: 2,
                    adjust: 0,
                },
                Gap {
                    glyphs_before: 3,
                    adjust: 7,
                },
            ],
        };
        vec![
            DrawOp::BeginTagged {
                tag: "P",
                mcid: 1234,
            },
            DrawOp::BeginArtifact(Artifact::Footer),
            DrawOp::BeginActual("\u{2207}".to_owned()),
            DrawOp::End,
            DrawOp::Save(Saved::Unchanged),
            DrawOp::Save(Saved::Shift(next())),
            DrawOp::Save(Saved::Cap(Cap::Square)),
            DrawOp::Save(Saved::Clip(rect)),
            DrawOp::Restore,
            DrawOp::PaperTransform([next(), next(), next(), next(), next(), next()]),
            DrawOp::Fade,
            DrawOp::ScaleText(next()),
            DrawOp::Path(path.clone()),
            DrawOp::Path(Path {
                pen: Pen::fill(color),
                shape: Shape::Rect(rect),
                paint: PaintOp::Fill,
            }),
            DrawOp::Symbol(Symbol {
                actual: Some("\u{2611}"),
                paths: vec![path],
                glyph: Some(HiddenGlyph {
                    font: FontId(1),
                    size: next(),
                    inline_scale: next(),
                    at,
                    glyph: 0xBEEF,
                }),
            }),
            DrawOp::Image { index: 9, rect },
            DrawOp::Text(TextObject {
                color,
                bold_width: Some(next()),
                origin: Some(origin),
                actual: Some("-".to_owned()),
                runs: vec![
                    TextRun {
                        bold: false,
                        origin: None,
                        gaps: Vec::new(),
                        ..run.clone()
                    },
                    run,
                ],
            }),
        ]
    }

    fn numbers() -> impl FnMut() -> f64 {
        const EDGES: [f64; 9] = [
            0.0,
            -0.0,
            0.004,
            -0.005,
            1e9,
            -1e300,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let scale = 10f64.powi((state >> 8 & 7) as i32 - 3);
            match EDGES.get((state >> 16 & 31) as usize) {
                Some(edge) => *edge,
                None => (state >> 32) as f64 / f64::from(u32::MAX) * scale - scale / 2.0,
            }
        }
    }

    fn list_of(canvas: Canvas, ops: Vec<DrawOp>) -> DisplayList {
        let mut list = DisplayList::new(canvas);
        ops.into_iter().for_each(|op| list.push(op));
        list
    }

    fn written(list: &DisplayList) -> String {
        let mut out = String::new();
        for op in &list.ops {
            (list.canvas.write)(&mut out, op, list.canvas.mode);
        }
        out
    }

    fn is_exact(list: &DisplayList) -> bool {
        written(list).len() == list.byte_len()
    }

    #[test]
    fn the_count_of_a_list_is_the_size_of_its_output() {
        let mut next = numbers();
        for mode in MODES {
            let canvas = Canvas {
                mode,
                ..TEST_CANVAS
            };
            let mut all = DisplayList::new(canvas);
            for round in 0..200 {
                let ops = operations(&mut next);
                let kinds: std::collections::BTreeSet<usize> = ops.iter().map(kind).collect();
                assert!(kinds.into_iter().eq(0..13), "an operation has no sample");
                let list = list_of(canvas, ops);
                assert!(is_exact(&list), "{mode:?} round {round}");
                all.append(list);
            }
            assert!(is_exact(&all), "{mode:?}");
        }
    }

    #[test]
    fn a_lost_operation_makes_the_count_wrong() {
        let list = list_of(TEST_CANVAS, operations(&mut numbers()));
        assert!(is_exact(&list));
        for index in 0..list.ops.len() {
            let mut faulty = list.clone();
            let lost = faulty.ops.remove(index);
            assert!(!is_exact(&faulty), "{lost:?}");
        }
    }

    fn layout(limit: usize) -> crate::PdfResult<Vec<DisplayList>> {
        let words = |text: &str| vec![Inline::Str(text.into())];
        let mut blocks = vec![
            Block::Header(Box::new((1, Default::default(), words("Heading")))),
            Block::BlockQuote(vec![Block::CodeBlock(Box::new((
                Default::default(),
                "let x = 1;".into(),
            )))]),
            Block::BulletList(vec![vec![Block::Plain(vec![
                Inline::Strikeout(words("\u{2611} done")),
                Inline::Note(vec![Block::Para(words("A note."))]),
            ])]]),
        ];
        blocks.extend((0..90).map(|_| Block::Para(words("Text of the columns."))));
        let doc = Pandoc {
            blocks,
            ..Default::default()
        };
        let options = EmbeddedPdfOptions {
            columns: 2,
            ..Default::default()
        };
        let mut context = Context::pure();
        context.limits.max_output_size = limit as u64;
        let rendered = layout::render(
            &doc,
            &DocInfo::default(),
            &settings(&options, &css::PageRule::default())?,
            Fonts::core()?,
            TEST_CANVAS,
            &mut NoGraphics,
            &mut context,
        )?;
        Ok(rendered.pages)
    }

    #[test]
    fn the_layout_stops_one_byte_under_the_size_of_its_pages() {
        let pages = layout(1 << 20).unwrap();
        assert!(pages.len() > 1);
        assert!(pages.iter().all(is_exact));
        let total = pages.iter().map(|page| written(page).len()).sum();
        assert!(layout(total).is_ok());
        assert_eq!(
            layout(total - 1).err(),
            Some(crate::pdf_err(format!(
                "The PDF output exceeds {} bytes.",
                total - 1
            )))
        );
    }
}
