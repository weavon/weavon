//! The resolved slides, with the concepts of a slide section of a layout
//! model.
//!
//! No value of a scene needs a layout, a master or a theme to have a meaning.
//! [`lower`] makes a scene from a [`Deck`](crate::source::Deck).

use crate::color::{ColorScheme, Paint};
use crate::geometry::{Angle, Emu, Flip, Point, Rect, Size};
use crate::numbering::NumberStyle;
use crate::units::{FontSize, Percent};

mod json;
mod lower;
mod meter;
mod paint;
mod table;
mod table_style;
mod text;

pub use crate::source::{
    Align, Anchor, Autofit, Cap, Caps, Dash, FieldKind, Fonts, GradientPath, Image, ImageFit, Join,
    LineEnd, Link, PathFill, Pattern, Place, Placeholder, PlaceholderKind, Preset, RadialForm,
    RunKind, Sides, Spacing, Strike, Tab, TabAlign, TextDirection, Underline,
};
pub use lower::{Limits, LowerError, Lowered, Part, Warning, WarningKind, lower, lower_checked};

/// The slides of a deck, and the layouts and masters that they show.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideScene {
    /// The size of each slide.
    pub size: Size,
    /// The themes.
    pub themes: Vec<SceneTheme>,
    /// The masters.
    pub masters: Vec<SlideMaster>,
    /// The layouts.
    pub layouts: Vec<SlideLayout>,
    /// The slides, in the order of the deck.
    pub slides: Vec<SlideSection>,
}

/// The name, the colours and the fonts of a theme.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneTheme {
    /// The name.
    pub name: String,
    /// The colours.
    pub colors: ColorScheme,
    /// The fonts of headings.
    pub major: Fonts,
    /// The fonts of body text.
    pub minor: Fonts,
}

/// A slide master.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideMaster {
    /// The name.
    pub name: String,
    /// The index in [`SlideScene::themes`].
    pub theme: Option<usize>,
    /// The background.
    pub background: Background,
    /// The shapes that each slide shows, from the bottom to the top. A
    /// placeholder is not one of them.
    pub shapes: Vec<Drawing>,
}

/// A slide layout.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideLayout {
    /// The name.
    pub name: String,
    /// The index in [`SlideScene::masters`], or `None` when the deck does not
    /// have the master.
    pub master: Option<usize>,
    /// The background.
    pub background: Background,
    /// The shapes that each slide of the layout shows, from the bottom to the
    /// top. A placeholder is not one of them.
    pub shapes: Vec<Drawing>,
    /// The layout does not show the shapes of its master.
    pub hide_master_shapes: bool,
}

/// A slide.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideSection {
    /// The number that a slide number field shows.
    pub number: u32,
    /// The index in [`SlideScene::layouts`].
    pub layout: Option<usize>,
    /// The background.
    pub background: Background,
    /// The shapes, from the bottom to the top.
    pub shapes: Vec<Drawing>,
    /// The slide does not show the shapes of its layout and its master.
    pub hide_base_shapes: bool,
    /// The speaker notes.
    pub notes: Option<Vec<Paragraph>>,
    /// The slide is hidden.
    pub hidden: bool,
}

/// The background of a slide, a layout or a master.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Background {
    /// The background of the layout or the master.
    #[default]
    Inherit,
    /// No background.
    None,
    /// A fill.
    Fill {
        /// The fill.
        fill: Fill,
        /// The index of the style of the theme that gave the fill
        /// (`p:bgRef/@idx`).
        theme_index: Option<u32>,
    },
}

/// A drawing of a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The value of [`Element::source`](crate::source::Element::source).
    pub source: u32,
    /// The name.
    pub name: String,
    /// The alternative text.
    pub description: String,
    /// The placeholder that the drawing fills.
    pub placeholder: Option<Placeholder>,
    /// The top left corner before the rotation. It starts at the corner of the
    /// slide, or at [`Content::Group::child_origin`] for the child of a group.
    /// A child has no negative offset.
    pub offset: Point,
    /// The size, at the scale of the groups that hold the drawing.
    pub size: Size,
    /// The rotation around the centre.
    pub rotation: Angle,
    /// The mirror images.
    pub flip: Flip,
    /// The part of the slide that the drawing can cover, after the transforms
    /// of its groups. `None` is a drawing outside the slide.
    pub visible: Option<Rect>,
    /// The content.
    pub content: Content,
}

/// The content of a [`Drawing`].
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// A shape with text.
    TextBox {
        /// The outline and the fill.
        shape: ShapeFormat,
        /// The frame of the text.
        frame: TextFrame,
        /// The text.
        paragraphs: Vec<Paragraph>,
    },
    /// A shape with no text.
    Shape {
        /// The outline and the fill.
        shape: ShapeFormat,
    },
    /// A picture. Its fill is the image.
    ImageRef {
        /// The image.
        image: Image,
        /// The geometry that cuts the image.
        geometry: Geometry,
        /// The outline.
        line: Option<Line>,
    },
    /// A table.
    Table {
        /// The table.
        table: Table,
    },
    /// A group.
    Group {
        /// The point from which the children measure their offset, from the
        /// corner of the group. No coordinate is above zero.
        child_origin: Point,
        /// The children, from the bottom to the top.
        children: Vec<Drawing>,
    },
}

/// The outline of a shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Geometry {
    /// A preset shape.
    Preset(Preset),
    /// The paths of the file, with the values of their guides.
    Custom {
        /// The paths, from the bottom to the top. There is at least one.
        paths: Vec<ShapePath>,
        /// The distance of each side of the text area from the same side of
        /// the box.
        text_area: Sides<Percent>,
    },
}

impl Default for Geometry {
    fn default() -> Self {
        Self::Preset(Preset::new("rect"))
    }
}

/// A path of a custom shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapePath {
    /// The box of the coordinates, which stretches to the box of the shape. A
    /// side of zero does not stretch.
    pub space: Size,
    /// The steps. The first one is a [`PathStep::Move`].
    pub steps: Vec<PathStep>,
    /// How the fill of the shape paints the path.
    pub fill: PathFill,
    /// The line of the shape does not paint the path.
    pub no_line: bool,
}

/// A step of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStep {
    /// Starts a new outline.
    Move {
        /// The first point.
        to: Point,
    },
    /// A straight line.
    Line {
        /// The end point.
        to: Point,
    },
    /// A quadratic curve.
    Quad {
        /// The control point.
        control: Point,
        /// The end point.
        to: Point,
    },
    /// A cubic curve.
    Cubic {
        /// The control point of the start.
        control1: Point,
        /// The control point of the end.
        control2: Point,
        /// The end point.
        to: Point,
    },
    /// An arc of an ellipse from the current point.
    Arc {
        /// The horizontal radius.
        rx: Emu,
        /// The vertical radius.
        ry: Emu,
        /// The angle of the current point on the ellipse.
        start: Angle,
        /// The angle that the arc covers, in 60,000ths of a degree. A value
        /// below zero goes against the clock.
        sweep: i32,
    },
    /// Closes the outline.
    Close,
}

/// The outline and the fill of a shape.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeFormat {
    /// The geometry.
    pub geometry: Geometry,
    /// The fill, or `None` for no fill.
    pub fill: Option<Fill>,
    /// The outline, or `None` for no line.
    pub line: Option<Line>,
}

/// A fill.
#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    /// One colour.
    Solid(Paint),
    /// A gradient.
    Gradient {
        /// The position and the colour of each stop, sorted by position. There
        /// are at least two.
        stops: Vec<(Percent, Paint)>,
        /// The direction.
        path: GradientPath,
        /// The gradient does not turn with the shape.
        upright: bool,
    },
    /// An image.
    Image(Image),
    /// A pattern of two colours.
    Pattern {
        /// The dots.
        pattern: Pattern,
        /// The colour of the set dots.
        foreground: Paint,
        /// The colour of the other dots.
        background: Paint,
    },
}

/// A line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// The thickness.
    pub width: Emu,
    /// The colour.
    pub paint: Paint,
    /// The dashes.
    pub dash: Dash,
    /// The ends of the line and of each dash.
    pub cap: Cap,
    /// The corners.
    pub join: Join,
    /// The arrow at the first point.
    pub head: Option<LineEnd>,
    /// The arrow at the last point.
    pub tail: Option<LineEnd>,
}

/// The frame of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFrame {
    /// The inner margins.
    pub insets: Sides<Emu>,
    /// The vertical place of the text.
    pub anchor: Anchor,
    /// The text block is in the centre from left to right.
    pub centered: bool,
    /// The lines wrap at the box.
    pub wrap: bool,
    /// The direction of the lines.
    pub direction: TextDirection,
    /// The number of text columns, 1 to 16.
    pub columns: u32,
    /// The gap between two text columns.
    pub column_gap: Emu,
    /// What changes when the text is larger than the box. The font sizes of
    /// the runs are the sizes before the scale.
    pub autofit: Autofit,
}

/// A paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    /// The level, 0 to 8.
    pub level: u8,
    /// The left margin.
    pub margin_left: Emu,
    /// The right margin.
    pub margin_right: Emu,
    /// The indent of the first line, negative for a hanging indent.
    pub indent: Emu,
    /// The alignment.
    pub align: Align,
    /// The text goes from right to left.
    pub rtl: bool,
    /// The line spacing.
    pub line: Spacing,
    /// The space before the paragraph.
    pub before: Spacing,
    /// The space after the paragraph.
    pub after: Spacing,
    /// The tab stops, sorted by position.
    pub tabs: Vec<Tab>,
    /// The bullet or the number. A paragraph with no text has none.
    pub label: Option<Label>,
    /// The runs.
    pub runs: Vec<Run>,
    /// The format of the paragraph mark. It gives the height of a paragraph
    /// with no text.
    pub mark: RunFormat,
}

/// The bullet or the number of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The characters, for example `•` or `(iv)`. A symbol font can give them
    /// a different look.
    pub text: String,
    /// The style and the value of a number.
    pub number: Option<(NumberStyle, u32)>,
    /// The colour.
    pub paint: Paint,
    /// The font size.
    pub size: FontSize,
    /// The font.
    pub font: Option<String>,
}

/// A run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The content. A slide number field has the number of the slide as its
    /// text.
    pub kind: RunKind,
    /// The format.
    pub format: RunFormat,
}

/// The format of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFormat {
    /// The font size.
    pub size: FontSize,
    /// Bold text.
    pub bold: bool,
    /// Italic text.
    pub italic: bool,
    /// The line under the text.
    pub underline: Underline,
    /// The line through the text.
    pub strike: Strike,
    /// The capitals.
    pub caps: Caps,
    /// The distance above the line, in parts of the font size.
    pub baseline: Percent,
    /// The added space between characters.
    pub spacing: Emu,
    /// The colour of the text.
    pub paint: Paint,
    /// The colour behind the text.
    pub highlight: Option<Paint>,
    /// The fonts, with the names of the theme fonts.
    pub fonts: Fonts,
    /// The target of a click.
    pub link: Option<Link>,
    /// The language.
    pub language: Option<String>,
}

/// A table.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The width of each column.
    pub columns: Vec<Emu>,
    /// The smallest height of each row.
    pub rows: Vec<Emu>,
    /// The first row is a header.
    pub has_header: bool,
    /// The cells, in row order. Each cell is in the grid, and no two cells
    /// cover one place of it.
    pub cells: Vec<Cell>,
}

/// A cell of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// The first row.
    pub row: u32,
    /// The first column.
    pub column: u32,
    /// The number of rows, at least one.
    pub row_span: u32,
    /// The number of columns, at least one.
    pub column_span: u32,
    /// The inner margins.
    pub insets: Sides<Emu>,
    /// The vertical place of the text.
    pub anchor: Anchor,
    /// The direction of the lines of text.
    pub direction: TextDirection,
    /// The fill, or `None` for no fill.
    pub fill: Option<Fill>,
    /// The line on each side.
    pub lines: Sides<Option<Line>>,
    /// The text.
    pub paragraphs: Vec<Paragraph>,
}
