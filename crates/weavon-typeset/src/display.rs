//! Typed drawing operations on logical axes. The layout makes them, and an
//! output writes them. This module knows no output.

use super::font::{FontId, Rgb};

/// How the inline axis and the block axis of a page lie on the paper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WritingMode {
    /// Lines go from left to right, and blocks go from top to bottom.
    HorizontalTb,
    /// Lines go from top to bottom, and blocks go from right to left.
    VerticalRl {
        /// The height of the paper, in points.
        inline_size: f64,
    },
}

/// A position on the logical axes of a page, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// The distance from the start edge of the inline axis.
    pub inline: f64,
    /// The distance from the end edge of the block axis.
    pub block_from_end: f64,
}

impl From<(f64, f64)> for Point {
    fn from((inline, block_from_end): (f64, f64)) -> Self {
        Self {
            inline,
            block_from_end,
        }
    }
}

/// A rectangle on the logical axes of a page, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// The corner with the smallest values on both axes.
    pub origin: Point,
    /// The size along the inline axis.
    pub inline_size: f64,
    /// The size along the block axis.
    pub block_size: f64,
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

/// The shape of the end of an open path.
#[derive(Clone, Copy, Debug)]
pub enum Cap {
    /// The path stops at its end point.
    Butt,
    /// A half circle follows the end point.
    Round,
    /// A half square follows the end point.
    Square,
}

/// The shape of the corner between two segments.
#[derive(Clone, Copy, Debug)]
pub enum Join {
    /// The outer edges meet in a point.
    Miter,
    /// A circle fills the corner.
    Round,
}

/// `None` keeps the state of the path before it.
#[derive(Clone, Debug, Default)]
pub struct Pen {
    /// The line color.
    pub stroke: Option<Rgb>,
    /// The fill color.
    pub fill: Option<Rgb>,
    /// The line width, in points.
    pub width: Option<f64>,
    /// The line ends.
    pub cap: Option<Cap>,
    /// The corners.
    pub join: Option<Join>,
}

impl Pen {
    pub(crate) fn fill(color: Rgb) -> Self {
        Self {
            fill: Some(color),
            ..Self::default()
        }
    }

    /// A pen for a line.
    pub fn stroke(color: Rgb, width: f64) -> Self {
        Self {
            stroke: Some(color),
            width: Some(width),
            ..Self::default()
        }
    }

    pub(crate) fn with_ends(mut self, cap: Cap, join: Join) -> Self {
        (self.cap, self.join) = (Some(cap), Some(join));
        self
    }
}

/// One step of a path.
#[derive(Clone, Copy, Debug)]
pub enum Segment {
    /// Starts a new part of the path.
    Move(Point),
    /// A straight line.
    Line(Point),
    /// A cubic Bezier curve with its two control points and its end point.
    Curve(Point, Point, Point),
    /// A straight line to the start of the part.
    Close,
}

impl Segment {
    pub(crate) fn circle(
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

/// The outline of a path.
#[derive(Clone, Debug)]
pub enum Shape {
    /// A rectangle.
    Rect(Rect),
    /// A list of steps.
    Segments(Vec<Segment>),
}

/// How a path is painted.
#[derive(Clone, Copy, Debug)]
pub enum PaintOp {
    /// Fills the inside.
    Fill,
    /// Draws the outline.
    Stroke,
    /// Closes the path and draws the outline.
    CloseStroke,
}

/// A path with its style.
#[derive(Clone, Debug)]
pub struct Path {
    /// The colors and the line style.
    pub pen: Pen,
    /// The outline.
    pub shape: Shape,
    /// How the path is painted.
    pub paint: PaintOp,
}

/// The direction of the glyphs of a text on a page with vertical lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// The baseline follows the inline axis.
    Inline,
    /// The glyphs stand upright on the paper.
    Upright {
        /// The scale of the glyph widths.
        width: f64,
    },
}

/// The start of a text on its baseline.
#[derive(Clone, Copy, Debug)]
pub struct Origin {
    /// The start of the first glyph. For [`FontId::Upright`] it is the top
    /// center of the glyph cell.
    pub at: Point,
    /// The direction of the glyphs.
    pub turn: Turn,
    /// The tangent of the slant of a synthetic italic, or 0.
    pub skew: f64,
    /// The scale along the block axis. 1 keeps the font size.
    pub block_scale: f64,
}

/// A change of the distance between two glyphs.
#[derive(Clone, Copy, Debug)]
pub struct Gap {
    /// The number of glyphs of the run before the gap.
    pub glyphs_before: usize,
    /// The distance that the next glyph moves back, in 1/1000 em.
    pub adjust: i32,
}

/// The text that the glyphs of a [`TextRun`] stand for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunText {
    /// The text that the font gives for each glyph.
    Glyphs,
    /// This text, for the run and for the [`RunText::Joined`] runs after it.
    Actual(String),
    /// The run before it has the text.
    Joined,
}

/// Glyphs of one font at one size.
#[derive(Clone, Debug)]
pub struct TextRun {
    /// The font variant.
    pub font: FontId,
    /// The font size, in points.
    pub size: f64,
    /// Draws the outline too, for a synthetic bold.
    pub bold: bool,
    /// The start of the run. `None` follows the run before it.
    pub origin: Option<Origin>,
    /// The distance after each glyph, in points.
    pub letter_spacing: Option<f64>,
    /// The distance of the glyphs above the baseline, in points.
    pub rise: f64,
    /// The text that the glyphs stand for.
    pub text: RunText,
    /// The glyph indexes of the font file.
    pub glyphs: Vec<u16>,
    /// The gaps, in the order of the glyphs.
    pub gaps: Vec<Gap>,
}

/// The object has an origin, or each run has its own origin.
#[derive(Clone, Debug)]
pub struct TextObject {
    /// The color of all runs.
    pub color: Rgb,
    /// The line width of the bold runs. An object with a bold run needs it.
    pub bold_width: Option<f64>,
    /// The start of the first run.
    pub origin: Option<Origin>,
    /// The text that all runs stand for, when the glyphs do not give it.
    pub actual: Option<String>,
    /// The runs, in drawing order.
    pub runs: Vec<TextRun>,
}

/// A glyph that a reader can select and copy but cannot see.
#[derive(Clone, Debug)]
pub struct HiddenGlyph {
    /// The font variant.
    pub font: FontId,
    /// The font size, in points.
    pub size: f64,
    /// The scale along the inline axis.
    pub inline_scale: f64,
    /// The start of the glyph on its baseline.
    pub at: Point,
    /// The glyph index of the font file.
    pub glyph: u16,
}

/// A character that paths draw, for example a check box.
#[derive(Clone, Debug)]
pub struct Symbol {
    /// The text that the symbol stands for.
    pub actual: Option<&'static str>,
    /// The paths, in drawing order.
    pub paths: Vec<Path>,
    /// The hidden glyph that carries the text of the symbol.
    pub glyph: Option<HiddenGlyph>,
}

/// The kind of content that is not a part of the document text.
#[derive(Clone, Copy, Debug)]
pub enum Artifact {
    /// Rules, fills and other decoration.
    Layout,
    /// The page header.
    Header,
    /// The page footer.
    Footer,
    /// Content behind or over the full page, for example a watermark.
    Background,
}

/// The change that follows a saved graphics state.
#[derive(Clone, Copy, Debug)]
pub enum Saved {
    /// No change.
    Unchanged,
    /// Moves the content along the inline axis, in points.
    Shift(f64),
    /// Sets the line ends.
    Cap(Cap),
    /// Shows only the content inside a rectangle.
    Clip(Rect),
}

/// One drawing operation.
#[derive(Clone, Debug)]
pub enum DrawOp {
    /// Opens a marked-content sequence of a structure element.
    BeginTagged {
        /// The type of the structure element, for example `P`.
        tag: &'static str,
        /// The identifier of the sequence on its page.
        mcid: usize,
    },
    /// Opens a sequence of content that is not a part of the text.
    BeginArtifact(Artifact),
    /// Opens a sequence that stands for a text.
    BeginActual(String),
    /// Closes the last open sequence.
    End,
    /// Saves the graphics state and changes it.
    Save(Saved),
    /// Brings back the last saved graphics state.
    Restore,
    /// Applies the matrix `[a, b, c, d, x, y]` on the axes of the paper.
    PaperTransform([f64; 6]),
    /// Makes the content after it transparent, for a watermark.
    Fade,
    /// Sets the scale of text along the inline axis, in percent.
    ScaleText(f64),
    /// Draws a path.
    Path(Path),
    /// Draws a symbol.
    Symbol(Symbol),
    /// Draws the graphic that [`Graphics`](crate::graphics::Graphics) gave.
    Image {
        /// The [`Graphic::index`](crate::graphics::Graphic::index) of the graphic.
        index: usize,
        /// The box of the image on the page.
        rect: Rect,
    },
    /// Draws a text object.
    Text(TextObject),
    /// Draws a list on its own axes, for example the horizontal header of a
    /// page with vertical lines.
    List(DisplayList),
}

/// The output of a layout.
#[derive(Clone, Copy, Debug)]
pub struct Canvas {
    /// The axes of each page.
    pub mode: WritingMode,
    /// Appends the output form of one operation. The layout counts the bytes,
    /// so that it can stop at the output limit.
    pub write: fn(&mut String, &DrawOp, WritingMode),
}

#[cfg(test)]
pub(crate) const TEST_CANVAS: Canvas = Canvas {
    mode: WritingMode::HorizontalTb,
    write: |out, op, _| {
        let _ = std::fmt::Write::write_fmt(out, format_args!("{op:?}\n"));
    },
};

/// The drawing operations of one page or of one layer of a page.
#[derive(Clone, Debug)]
pub struct DisplayList {
    canvas: Canvas,
    ops: Vec<DrawOp>,
    /// The size of the output, so that the layout can stop at the output limit.
    bytes: usize,
    scratch: String,
    /// The scale of text along the inline axis. 1 is the full width.
    text_scale: f64,
}

impl DisplayList {
    /// Makes an empty list for a canvas.
    pub fn new(canvas: Canvas) -> Self {
        Self {
            canvas,
            ops: Vec::new(),
            bytes: 0,
            scratch: String::new(),
            text_scale: 1.0,
        }
    }

    pub(crate) fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    #[cfg(test)]
    pub(crate) fn ops(&self) -> &[DrawOp] {
        &self.ops
    }

    /// Returns the output of the operations, in the form that the canvas gives
    /// to each one.
    pub fn output(&self) -> String {
        let mut out = String::with_capacity(self.bytes);
        for op in &self.ops {
            (self.canvas.write)(&mut out, op, self.canvas.mode);
        }
        debug_assert_eq!(out.len(), self.bytes);
        out
    }

    /// The size of [`DisplayList::output`], in bytes.
    pub fn byte_len(&self) -> usize {
        self.bytes
    }

    /// Returns `true` when the list has no operation.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// The scale that the last [`DrawOp::ScaleText`] set.
    pub(crate) fn text_scale(&self) -> f64 {
        self.text_scale
    }

    /// Adds an operation.
    #[inline(never)]
    pub fn push(&mut self, op: DrawOp) {
        if let DrawOp::ScaleText(percent) = op {
            self.text_scale = percent / 100.0;
        }
        self.scratch.clear();
        (self.canvas.write)(&mut self.scratch, &op, self.canvas.mode);
        self.bytes += self.scratch.len();
        self.ops.push(op);
    }

    pub(crate) fn append(&mut self, mut other: Self) {
        if self.canvas.mode != other.canvas.mode {
            self.push(DrawOp::List(other));
            return;
        }
        self.bytes += other.bytes;
        self.ops.append(&mut other.ops);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Fonts;
    use crate::graphics::NoGraphics;
    use crate::layout::{self, DocInfo, Settings};
    use weavon_ast::{Block, Inline, Pandoc};
    use weavon_core::Context;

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
            DrawOp::List(_) => 13,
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
            turn: Turn::Upright { width: next() },
            skew: next(),
            block_scale: next(),
        };
        let run = TextRun {
            font: FontId::Program(17),
            size: next(),
            bold: true,
            origin: Some(origin),
            letter_spacing: Some(next()),
            rise: next(),
            text: RunText::Actual("\u{1F600}a".to_owned()),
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
                    font: FontId::Program(1),
                    size: next(),
                    inline_scale: next(),
                    at,
                    glyph: 0xBEEF,
                }),
            }),
            DrawOp::Image { index: 9, rect },
            DrawOp::List(list_of(TEST_CANVAS, vec![DrawOp::Image { index: 1, rect }])),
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
                assert!(kinds.into_iter().eq(0..14), "an operation has no sample");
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
        let settings = Settings {
            columns: 2,
            ..Default::default()
        };
        let mut context = Context::pure();
        context.limits.max_output_size = limit as u64;
        let rendered = layout::render(
            &doc,
            &DocInfo::default(),
            &settings,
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
