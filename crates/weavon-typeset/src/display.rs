//! Typed drawing operations on logical axes. The layout makes them, and an
//! output writes them. This module knows no output.

use std::ops::Range;
use std::sync::Arc;

use super::font::{FontId, Rgb};
use super::tags::HEADINGS;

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
    /// The output form of the glyphs and the gaps, when a worker made it. The
    /// lists of glyphs and gaps are then empty.
    pub written: Option<Arc<Drawn>>,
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
}

/// The output of drawing operations.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    /// The output form of each operation, in drawing order, without glyph
    /// codes. A subset font gives each glyph its code after the layout.
    pub text: String,
    /// The places of the glyphs in the text, in the order of the text.
    pub runs: Vec<GlyphRun>,
    /// The glyph indexes of all runs, in the order of the text.
    pub glyphs: Vec<u16>,
    /// The size of the glyph codes, in bytes.
    pub codes_len: usize,
}

impl Drawn {
    /// Appends an output that has no [`Drawn::runs`].
    pub fn append_glyphs(&mut self, other: &Self) {
        self.text.push_str(&other.text);
        self.glyphs.extend_from_slice(&other.glyphs);
        self.codes_len += other.codes_len;
    }
}

/// The place of the glyphs of one [`TextRun`].
#[derive(Clone, Debug)]
pub struct GlyphRun {
    /// The font variant of the glyphs.
    pub font: FontId,
    /// The bytes of the text that show the glyphs.
    pub range: Range<usize>,
}

/// The output of a layout.
#[derive(Clone, Copy, Debug)]
pub struct Canvas {
    /// The axes of each page.
    pub mode: WritingMode,
    /// Appends the output form of one operation.
    pub write: fn(&mut Drawn, &DrawOp, WritingMode),
    /// Appends the output form of the glyphs and the gaps of a run, without
    /// [`Drawn::runs`]. A worker can call it before the layout knows the page.
    pub write_glyphs: fn(&mut Drawn, &TextRun),
}

#[cfg(test)]
pub(crate) const TEST_CANVAS: Canvas = Canvas {
    mode: WritingMode::HorizontalTb,
    write: |out, op, _| {
        let _ = std::fmt::Write::write_fmt(&mut out.text, format_args!("{op:?}\n"));
    },
    write_glyphs: |out, run| out.glyphs.extend(&run.glyphs),
};

/// How the content of a list lies in marked-content sequences.
#[derive(Clone, Debug, Default)]
pub struct Marking {
    depth: i32,
    lowest_spare_depth: i32,
    sequence: Option<Sequence>,
    images: Vec<Option<usize>>,
}

#[derive(Clone, Copy, Debug)]
enum Sequence {
    Tagged(usize),
    Artifact,
}

impl Marking {
    fn push(&mut self, op: &DrawOp) {
        match op {
            DrawOp::BeginTagged { mcid, .. } => {
                self.depth += 1;
                self.sequence = Some(Sequence::Tagged(*mcid));
            }
            DrawOp::BeginArtifact(_) => {
                self.depth += 1;
                self.sequence = Some(Sequence::Artifact);
            }
            DrawOp::BeginActual(_) => self.depth += 1,
            DrawOp::End => {
                self.depth -= 1;
                self.lowest_spare_depth = self.lowest_spare_depth.min(self.depth);
                if self.depth == 0 {
                    self.sequence = None;
                }
            }
            DrawOp::Path(_) | DrawOp::Symbol(_) | DrawOp::Text(_) => {
                self.lowest_spare_depth = self.lowest_spare_depth.min(self.depth - 1);
            }
            DrawOp::Image { .. } => {
                self.lowest_spare_depth = self.lowest_spare_depth.min(self.depth - 1);
                match self.sequence {
                    Some(Sequence::Artifact) => {}
                    Some(Sequence::Tagged(mcid)) => self.images.push(Some(mcid)),
                    None => self.images.push(None),
                }
            }
            DrawOp::Save(_)
            | DrawOp::Restore
            | DrawOp::PaperTransform(_)
            | DrawOp::Fade
            | DrawOp::ScaleText(_) => {}
        }
    }

    fn append(&mut self, other: Self) {
        self.lowest_spare_depth = self
            .lowest_spare_depth
            .min(self.depth + other.lowest_spare_depth);
        self.depth += other.depth;
        self.images.extend(other.images);
        if other.depth != 0 {
            self.sequence = other.sequence;
        }
    }

    /// Returns `true` when each sequence has one end and all content is in a
    /// sequence.
    pub fn is_complete(&self) -> bool {
        self.depth == 0 && self.lowest_spare_depth >= 0
    }

    /// The identifier of the marked-content sequence of each image that is
    /// document content, or `None` when the list does not know the sequence.
    pub fn images(&self) -> &[Option<usize>] {
        &self.images
    }
}

/// The drawing operations of one page or of one layer of a page, in the form
/// that the canvas gives to each one.
#[derive(Clone, Debug)]
pub struct DisplayList {
    canvas: Canvas,
    drawn: Drawn,
    marking: Marking,
    /// The identifier and the output range of the start of each heading.
    headings: Vec<(usize, Range<usize>)>,
    #[cfg(test)]
    ops: Vec<DrawOp>,
    /// The scale of text along the inline axis. 1 is the full width.
    text_scale: f64,
}

impl DisplayList {
    /// Makes an empty list for a canvas.
    pub fn new(canvas: Canvas) -> Self {
        Self {
            canvas,
            drawn: Drawn::default(),
            marking: Marking::default(),
            headings: Vec::new(),
            #[cfg(test)]
            ops: Vec::new(),
            text_scale: 1.0,
        }
    }

    pub(crate) fn empty_like(&self) -> Self {
        let mut list = Self::new(self.canvas);
        let more = |len: usize| len + len / 8;
        list.drawn.text.reserve(more(self.drawn.text.len()));
        list.drawn.runs.reserve(more(self.drawn.runs.len()));
        list.drawn.glyphs.reserve(more(self.drawn.glyphs.len()));
        list
    }

    pub(crate) fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    #[cfg(test)]
    pub(crate) fn ops(&self) -> &[DrawOp] {
        &self.ops
    }

    /// Returns the output of the operations.
    pub fn drawn(&self) -> &Drawn {
        &self.drawn
    }

    /// Returns how the operations use marked-content sequences.
    pub fn marking(&self) -> &Marking {
        &self.marking
    }

    /// The size of the output, in bytes. The layout stops at the output limit.
    pub fn byte_len(&self) -> usize {
        self.drawn.text.len() + self.drawn.codes_len
    }

    /// Returns `true` when the list has no operation.
    pub fn is_empty(&self) -> bool {
        self.drawn.text.is_empty()
    }

    pub(crate) fn text_scale(&self) -> f64 {
        self.text_scale
    }

    /// Adds an operation.
    #[inline(never)]
    pub fn push(&mut self, op: DrawOp) {
        if let DrawOp::ScaleText(percent) = op {
            self.text_scale = percent / 100.0;
        }
        self.marking.push(&op);
        let start = self.drawn.text.len();
        (self.canvas.write)(&mut self.drawn, &op, self.canvas.mode);
        if let DrawOp::BeginTagged { tag, mcid } = op
            && HEADINGS.contains(&tag)
        {
            self.headings.push((mcid, start..self.drawn.text.len()));
        }
        #[cfg(test)]
        self.ops.push(op);
    }

    /// Writes the start of each heading again with the type that `tag` gives
    /// for its identifier. The types in [`HEADINGS`] have the same length, so
    /// all other content keeps its place.
    pub(crate) fn retag_headings(&mut self, tag: impl Fn(usize) -> Option<&'static str>) {
        for (mcid, range) in &self.headings {
            if let Some(tag) = tag(*mcid) {
                let mut start = Drawn::default();
                let op = DrawOp::BeginTagged { tag, mcid: *mcid };
                (self.canvas.write)(&mut start, &op, self.canvas.mode);
                self.drawn.text.replace_range(range.clone(), &start.text);
            }
        }
    }

    /// Adds the operations of a list, which can have its own axes, for example
    /// the horizontal header of a page with vertical lines.
    pub(crate) fn append(&mut self, other: Self) {
        #[cfg(test)]
        self.ops.extend(other.ops);
        self.marking.append(other.marking);
        let start = self.drawn.text.len();
        let headings = other.headings.into_iter();
        self.headings
            .extend(headings.map(|(mcid, range)| (mcid, range.start + start..range.end + start)));
        if self.is_empty() {
            self.drawn = other.drawn;
            return;
        }
        self.drawn.text.push_str(&other.drawn.text);
        let moved = other.drawn.runs.into_iter().map(|run| GlyphRun {
            range: run.range.start + start..run.range.end + start,
            ..run
        });
        self.drawn.runs.extend(moved);
        self.drawn.glyphs.extend(other.drawn.glyphs);
        self.drawn.codes_len += other.drawn.codes_len;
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

    const GLYPHS: Canvas = Canvas {
        mode: WritingMode::HorizontalTb,
        write: |out, op, mode| {
            (TEST_CANVAS.write)(out, op, mode);
            let DrawOp::Text(object) = op else { return };
            for run in &object.runs {
                let start = out.text.len();
                out.text.extend(run.glyphs.iter().map(|_| '#'));
                out.runs.push(GlyphRun {
                    font: run.font,
                    range: start..out.text.len(),
                });
                out.glyphs.extend(&run.glyphs);
                out.codes_len += run.glyphs.len();
            }
        },
        write_glyphs: TEST_CANVAS.write_glyphs,
    };

    fn text(font: usize, glyphs: usize) -> DrawOp {
        let run = TextRun {
            font: FontId::Program(font),
            size: 10.0,
            bold: false,
            origin: None,
            letter_spacing: None,
            rise: 0.0,
            text: RunText::Glyphs,
            glyphs: (0..glyphs as u16).collect(),
            gaps: Vec::new(),
            written: None,
        };
        DrawOp::Text(TextObject {
            color: [0.0; 3],
            bold_width: None,
            origin: None,
            actual: None,
            runs: vec![run.clone(), run],
        })
    }

    fn tagged(mcid: usize) -> DrawOp {
        DrawOp::BeginTagged { tag: "P", mcid }
    }

    fn image() -> DrawOp {
        DrawOp::Image {
            index: 0,
            rect: Rect::from([0.0; 4]),
        }
    }

    const ARTIFACT: DrawOp = DrawOp::BeginArtifact(Artifact::Layout);

    fn list_of(ops: &[DrawOp]) -> DisplayList {
        let mut list = DisplayList::new(GLYPHS);
        ops.iter().for_each(|op| list.push(op.clone()));
        list
    }

    fn runs(list: &DisplayList) -> Vec<(FontId, &str)> {
        (list.drawn().runs.iter())
            .map(|run| (run.font, &list.drawn().text[run.range.clone()]))
            .collect()
    }

    #[test]
    fn joined_lists_are_the_same_as_one_list() {
        let ops = [
            tagged(3),
            text(1, 2),
            image(),
            DrawOp::End,
            ARTIFACT,
            image(),
            text(2, 5),
            DrawOp::End,
            tagged(4),
            image(),
            text(1, 1),
            DrawOp::End,
        ];
        let whole = list_of(&ops);
        assert_eq!(whole.marking().images(), [Some(3), Some(4)]);
        for split in 0..=ops.len() {
            let mut joined = list_of(&ops[..split]);
            joined.append(list_of(&ops[split..]));
            assert_eq!(joined.drawn().text, whole.drawn().text, "{split}");
            assert_eq!(runs(&joined), runs(&whole), "{split}");
            assert_eq!(joined.drawn().glyphs, whole.drawn().glyphs, "{split}");
            assert_eq!(joined.byte_len(), whole.byte_len(), "{split}");
            assert!(joined.marking().is_complete(), "{split}");
        }
        let (one, two) = (FontId::Program(1), FontId::Program(2));
        let expected = [(one, 2), (one, 2), (two, 5), (two, 5), (one, 1), (one, 1)];
        assert_eq!(whole.byte_len(), whole.drawn().text.len() + 16);
        let lengths = runs(&whole).into_iter();
        assert!(lengths.eq(expected.map(|(font, count)| (font, &"#####"[..count]))));
    }

    #[test]
    fn a_list_knows_the_sequence_of_an_image_only_from_its_own_operations() {
        let mut open = list_of(&[tagged(3)]);
        open.append(list_of(&[image(), DrawOp::End]));
        assert_eq!(open.marking().images(), [None]);
    }

    #[test]
    fn content_out_of_a_sequence_and_a_sequence_without_an_end_are_not_complete() {
        let complete: [&[DrawOp]; 4] = [
            &[],
            &[DrawOp::Fade],
            &[tagged(0), text(1, 1), DrawOp::End, ARTIFACT, DrawOp::End],
            &[
                tagged(0),
                DrawOp::BeginActual("a".to_owned()),
                text(1, 1),
                DrawOp::End,
                DrawOp::End,
            ],
        ];
        for ops in complete {
            assert!(list_of(ops).marking().is_complete(), "{ops:?}");
        }
        let faulty: [&[DrawOp]; 6] = [
            &[text(1, 1)],
            &[image()],
            &[tagged(0), text(1, 1)],
            &[DrawOp::End],
            &[tagged(0), DrawOp::End, text(1, 1)],
            &[DrawOp::End, tagged(0)],
        ];
        for ops in faulty {
            assert!(!list_of(ops).marking().is_complete(), "{ops:?}");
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
        let total = pages.iter().map(DisplayList::byte_len).sum();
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
