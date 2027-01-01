//! The geometry, the fill, the outline and the text frame of a shape.

use weavon_ast::SortColdFn as _;
use weavon_ast::Text;

use crate::NonEmpty;
use crate::page::{Columns, VerticalAlign, WritingMode};
use crate::preset::PrstGeom;
use crate::table::{Flip, HAlign, Insets, Rotation, VAlign};
use crate::units::{ColorRef, Extent, Fraction, Length, Offset, PctThousandths, Scale};

/// The format of a text box.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextBoxFormat {
    /// The inner margins. `start` is the left side and `end` the right side.
    pub insets: Insets,
    /// The geometry, the fill and the outline of the box.
    pub shape: ShapeFormat,
    /// What changes when the text is larger than the box.
    pub fit: TextFit,
    /// The vertical place of the text in the box (`a:bodyPr/@anchor`).
    pub vertical_align: VerticalAlign,
    /// The text block is in the centre from left to right
    /// (`a:bodyPr/@anchorCtr`).
    pub centered: bool,
    /// The direction of the lines (`a:bodyPr/@vert`).
    pub writing_mode: WritingMode,
    /// The lines do not wrap at the box (`a:bodyPr/@wrap="none"`).
    pub no_wrap: bool,
    /// The text columns.
    pub columns: Columns,
}

/// What changes when the text of a box is larger than the box.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextFit {
    /// Nothing. The text goes out of the box.
    #[default]
    Overflow,
    /// The text has the scale that the source file stores (`a:normAutofit`).
    Shrink {
        /// The scale of each font size.
        font: Scale,
        /// The part that each line spacing loses.
        line_reduction: Fraction,
    },
    /// The box grows (`a:spAutoFit`).
    Grow,
}

/// The format of a shape.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShapeFormat {
    /// The outline of the shape.
    pub geometry: Geometry,
    /// The inside of the shape, or `None` for no fill.
    pub fill: Option<Fill>,
    /// The line on the outline, or `None` for no line.
    pub line: Option<Line>,
}

/// The geometry of a shape.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Geometry {
    /// A preset shape (`a:prstGeom`).
    Preset {
        /// The preset.
        shape: PrstGeom,
        /// The adjust values that differ from the preset.
        adjust: Vec<Adjust>,
    },
    /// The paths of the source file (`a:custGeom`). The reader calculates the
    /// guides.
    Custom {
        /// The paths, from the bottom to the top.
        paths: NonEmpty<ShapePath>,
        /// The part of the box that holds the text (`a:rect`).
        text_area: RelativeRect,
    },
}

impl Default for Geometry {
    fn default() -> Self {
        Self::preset(PrstGeom::Rect)
    }
}

impl Geometry {
    /// A preset with its own adjust values.
    pub fn preset(shape: PrstGeom) -> Self {
        Self::Preset {
            shape,
            adjust: Vec::new(),
        }
    }
}

/// An adjust value of a preset shape (`a:avLst/a:gd`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Adjust {
    /// The guide name, for example `adj1`.
    pub name: Text,
    /// The value.
    pub value: i64,
}

impl Adjust {
    /// An adjust value.
    pub fn new(name: Text, value: i64) -> Self {
        Self { name, value }
    }
}

/// A path of a shape. The first step is a [`PathStep::Move`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapePath {
    space: Extent,
    steps: Vec<PathStep>,
    /// How the fill of the shape paints the inside of the path.
    pub fill: PathFill,
    /// The line of the shape does not paint this path.
    pub no_line: bool,
}

impl ShapePath {
    /// A path. The box `space` of the path stretches to the box of the shape.
    /// A side of zero does not stretch. `None` when the first step is not a
    /// move.
    pub fn new(space: Extent, steps: Vec<PathStep>) -> Option<Self> {
        matches!(steps.first(), Some(PathStep::Move { .. })).then_some(Self {
            space,
            steps,
            fill: PathFill::Normal,
            no_line: false,
        })
    }

    /// The box of the coordinates.
    pub fn space(&self) -> Extent {
        self.space
    }

    /// The steps, in order.
    pub fn steps(&self) -> &[PathStep] {
        &self.steps
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        size_of_val(self.steps.as_slice())
    }
}

/// A step of a path.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStep {
    /// Starts a new outline.
    Move {
        /// The first point.
        to: Offset,
    },
    /// A straight line.
    Line {
        /// The end point.
        to: Offset,
    },
    /// A quadratic curve.
    Quad {
        /// The control point.
        control: Offset,
        /// The end point.
        to: Offset,
    },
    /// A cubic curve.
    Cubic {
        /// The control point of the start.
        control1: Offset,
        /// The control point of the end.
        control2: Offset,
        /// The end point.
        to: Offset,
    },
    /// An arc of an ellipse that starts at the current point (`a:arcTo`).
    Arc {
        /// The horizontal radius.
        rx: Length,
        /// The vertical radius.
        ry: Length,
        /// The angle of the current point on the ellipse.
        start: Rotation,
        /// The angle that the arc covers.
        sweep: Rotation,
    },
    /// Closes the outline.
    Close,
}

/// How the fill of a shape paints a path (`a:path/@fill`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PathFill {
    /// With the fill.
    #[default]
    Normal,
    /// With no fill.
    None,
    /// With a lighter fill.
    Lighten,
    /// With a slightly lighter fill.
    LightenLess,
    /// With a darker fill.
    Darken,
    /// With a slightly darker fill.
    DarkenLess,
}

/// A colour with an opacity. The reader applies each other colour transform,
/// for example `a:lumMod`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Paint {
    /// The colour.
    pub color: ColorRef,
    /// The opacity.
    pub opacity: Fraction,
}

impl Paint {
    /// An opaque colour.
    pub fn new(color: ColorRef) -> Self {
        Self {
            color,
            opacity: Fraction::FULL,
        }
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self::new(ColorRef::Auto)
    }
}

/// The fill of a shape, a slide or a cell.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fill {
    /// One colour.
    Solid {
        /// The colour.
        paint: Paint,
    },
    /// A gradient.
    Gradient {
        /// The gradient.
        gradient: Gradient,
    },
    /// An image.
    Image {
        /// The image and its place.
        image: ImageFill,
    },
    /// A pattern of two colours.
    Pattern {
        /// The pattern.
        pattern: PatternFill,
    },
}

impl Default for Fill {
    fn default() -> Self {
        Self::Solid {
            paint: Paint::default(),
        }
    }
}

impl Fill {
    /// An opaque fill of one colour.
    pub fn solid(color: ColorRef) -> Self {
        Self::Solid {
            paint: Paint::new(color),
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        match self {
            Self::Gradient { gradient } => size_of_val(gradient.stops.get()),
            Self::Image { image } => image.src.len(),
            _ => 0,
        }
    }
}

/// A gradient fill (`a:gradFill`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gradient {
    /// The colours.
    pub stops: GradientStops,
    /// The direction in which the colours change.
    pub path: GradientPath,
    /// The gradient does not turn with the shape (`rotWithShape="0"`).
    pub upright: bool,
}

impl Gradient {
    /// A gradient that turns with its shape.
    pub fn new(stops: GradientStops, path: GradientPath) -> Self {
        Self {
            stops,
            path,
            upright: false,
        }
    }
}

/// The colours of a gradient, sorted by position. There are at least two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradientStops(Vec<GradientStop>);

impl GradientStops {
    /// Sorts the stops by position. Stops at one position keep their order.
    /// `None` for fewer than two stops.
    pub fn from_source(mut stops: Vec<GradientStop>) -> Option<Self> {
        stops.sort_cold_fn(|a, b| a.at.cmp(&b.at));
        (stops.len() >= 2).then_some(Self(stops))
    }

    /// The stops.
    pub fn get(&self) -> &[GradientStop] {
        &self.0
    }
}

/// A colour of a gradient.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GradientStop {
    /// The position from the start of the gradient.
    pub at: Fraction,
    /// The colour.
    pub paint: Paint,
}

impl GradientStop {
    /// A colour at a position.
    pub fn new(at: Fraction, paint: Paint) -> Self {
        Self { at, paint }
    }
}

/// The direction of a gradient.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientPath {
    /// Along a line.
    Linear {
        /// The clockwise angle of the line. Zero is from left to right.
        angle: Rotation,
        /// The angle scales with the shape.
        scaled: bool,
    },
    /// From an inner area to the edge of the shape.
    Radial {
        /// The form of the bands.
        form: RadialForm,
        /// The area of the first colour.
        focus: FocusRect,
    },
}

/// The form of the bands of a radial gradient (`a:path/@path`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RadialForm {
    /// Circles.
    #[default]
    Circle,
    /// Rectangles.
    Rect,
    /// The outline of the shape.
    Shape,
}

/// The inner area of a radial gradient (`a:fillToRect`), as the distance of
/// each side from the same side of the shape. The area can be one point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusRect {
    left: Fraction,
    top: Fraction,
    right: Fraction,
    bottom: Fraction,
}

impl FocusRect {
    /// `None` when two opposite sides cross.
    pub fn new(left: Fraction, top: Fraction, right: Fraction, bottom: Fraction) -> Option<Self> {
        let fits = |a: Fraction, b: Fraction| a.get() + b.get() <= Fraction::FULL.get();
        (fits(left, right) && fits(top, bottom)).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    /// The distance from the left side.
    pub fn left(&self) -> Fraction {
        self.left
    }

    /// The distance from the top side.
    pub fn top(&self) -> Fraction {
        self.top
    }

    /// The distance from the right side.
    pub fn right(&self) -> Fraction {
        self.right
    }

    /// The distance from the bottom side.
    pub fn bottom(&self) -> Fraction {
        self.bottom
    }
}

/// An image that fills a shape (`a:blipFill`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFill {
    /// The path of the media file, as the tree `Image` shows it.
    pub src: Text,
    /// The part of the image that shows (`a:srcRect`).
    pub crop: RelativeRect,
    /// The opacity.
    pub opacity: Fraction,
    /// How the image covers the shape.
    pub fit: ImageFit,
}

impl ImageFill {
    /// A full, opaque image that stretches to the shape.
    pub fn new(src: Text) -> Self {
        Self {
            src,
            crop: RelativeRect::default(),
            opacity: Fraction::FULL,
            fit: ImageFit::default(),
        }
    }
}

/// How an image covers a shape.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFit {
    /// One image (`a:stretch`).
    Stretch {
        /// The part of the shape that the image covers.
        area: RelativeRect,
    },
    /// Many images side by side (`a:tile`).
    Tile {
        /// The size and the place of the tiles.
        tile: Tile,
    },
}

impl Default for ImageFit {
    fn default() -> Self {
        Self::Stretch {
            area: RelativeRect::default(),
        }
    }
}

/// The tiles of an image fill.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tile {
    /// The offset of the first tile.
    pub offset: Offset,
    /// The horizontal scale of the image.
    pub scale_x: Scale,
    /// The vertical scale of the image.
    pub scale_y: Scale,
    /// The directions in which each second tile is a mirror image.
    pub mirror: Flip,
    /// The horizontal place of the first tile.
    pub h: HAlign,
    /// The vertical place of the first tile.
    pub v: VAlign,
}

/// A rectangle in a box, as the distance of each side from the same side of
/// the box. A negative distance is outside the box. The rectangle has a width
/// and a height above zero. The default is the full box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RelativeRect {
    left: PctThousandths,
    top: PctThousandths,
    right: PctThousandths,
    bottom: PctThousandths,
}

impl RelativeRect {
    /// `None` when the rectangle has no area.
    pub fn new(
        left: PctThousandths,
        top: PctThousandths,
        right: PctThousandths,
        bottom: PctThousandths,
    ) -> Option<Self> {
        let open = |a: PctThousandths, b: PctThousandths| {
            i64::from(a.get()) + i64::from(b.get()) < i64::from(Fraction::FULL.get())
        };
        (open(left, right) && open(top, bottom)).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    /// The distance from the left side.
    pub fn left(&self) -> PctThousandths {
        self.left
    }

    /// The distance from the top side.
    pub fn top(&self) -> PctThousandths {
        self.top
    }

    /// The distance from the right side.
    pub fn right(&self) -> PctThousandths {
        self.right
    }

    /// The distance from the bottom side.
    pub fn bottom(&self) -> PctThousandths {
        self.bottom
    }
}

/// A pattern of two colours (`a:pattFill`, or a `patternFill` of a cell).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternFill {
    /// The tile of 8 by 8 dots, one byte for each row from the top. The high
    /// bit is the left dot. A set bit has the foreground colour.
    pub tile: [u8; 8],
    /// The colour of the set bits.
    pub foreground: Paint,
    /// The colour of the other bits.
    pub background: Paint,
}

impl PatternFill {
    /// A pattern.
    pub fn new(tile: [u8; 8], foreground: Paint, background: Paint) -> Self {
        Self {
            tile,
            foreground,
            background,
        }
    }
}

/// A line of a shape (`a:ln`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    /// The thickness of the line.
    pub width: Length,
    /// The colour.
    pub paint: Paint,
    /// The dashes, or an empty list for a solid line.
    pub dashes: Vec<Dash>,
    /// The end of the line and of each dash.
    pub cap: LineCap,
    /// The corners.
    pub join: LineJoin,
    /// The arrow at the first point.
    pub head: Option<LineEnd>,
    /// The arrow at the last point.
    pub tail: Option<LineEnd>,
}

/// A dash and the gap after it, in parts of the line width.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dash {
    /// The length of the dash.
    pub on: Scale,
    /// The length of the gap.
    pub off: Scale,
}

impl Dash {
    /// A dash and its gap.
    pub fn new(on: Scale, off: Scale) -> Self {
        Self { on, off }
    }
}

/// The end of a line.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineCap {
    /// At the last point.
    #[default]
    Flat,
    /// A half circle after the last point.
    Round,
    /// Half a line width after the last point.
    Square,
}

/// The corner of two lines.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineJoin {
    /// Round.
    #[default]
    Round,
    /// Cut off.
    Bevel,
    /// Sharp.
    Miter {
        /// The longest corner, in parts of the line width.
        limit: Scale,
    },
}

/// An arrow at an end of a line.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LineEnd {
    /// The form of the arrow.
    pub form: ArrowForm,
    /// The size across the line.
    pub width: ArrowSize,
    /// The size along the line.
    pub length: ArrowSize,
}

/// The form of an arrow.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArrowForm {
    /// A triangle.
    #[default]
    Triangle,
    /// A triangle with a cut back side.
    Stealth,
    /// A diamond.
    Diamond,
    /// An ellipse.
    Oval,
    /// Two open lines.
    Open,
}

/// The size of an arrow.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ArrowSize {
    /// Small.
    Small,
    /// Medium.
    #[default]
    Medium,
    /// Large.
    Large,
}

impl ShapeFormat {
    /// The path of the image that fills the shape.
    pub fn image_src(&self) -> Option<&Text> {
        match &self.fill {
            Some(Fill::Image { image }) => Some(&image.src),
            _ => None,
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let geometry = match &self.geometry {
            Geometry::Preset { adjust, .. } => {
                size_of_val(adjust.as_slice()) + adjust.iter().map(|a| a.name.len()).sum::<usize>()
            }
            Geometry::Custom { paths, .. } => {
                size_of_val(paths.get())
                    + paths.get().iter().map(ShapePath::heap_bytes).sum::<usize>()
            }
        };
        let dashes = self
            .line
            .as_ref()
            .map_or(0, |line| size_of_val(line.dashes.as_slice()));
        geometry + dashes + self.fill.as_ref().map_or(0, Fill::heap_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SignedLength;

    fn at(n: u32) -> Fraction {
        Fraction::new(n).unwrap()
    }

    #[test]
    fn each_preset_name_gives_its_preset_and_back() {
        assert_eq!(PrstGeom::ALL.len(), 187);
        for (name, preset) in PrstGeom::ALL {
            assert_eq!(PrstGeom::from_name(name), Some(*preset));
            assert_eq!(preset.name(), *name);
        }
        assert_eq!(
            PrstGeom::from_name("flowChartOffpageConnector"),
            Some(PrstGeom::FlowChartOffpageConnector)
        );
        assert_eq!(PrstGeom::from_name("RoundRect"), None);
    }

    #[test]
    fn gradient_stops_are_sorted_and_need_two_colours() {
        let stop = |n, r| {
            GradientStop::new(
                at(n),
                Paint::new(ColorRef::Rgb {
                    color: crate::Color::rgb(r, 0, 0),
                }),
            )
        };
        let stops =
            GradientStops::from_source(vec![stop(100_000, 1), stop(0, 2), stop(100_000, 3)])
                .unwrap();
        assert_eq!(
            stops.get(),
            [stop(0, 2), stop(100_000, 1), stop(100_000, 3)]
        );
        assert_eq!(GradientStops::from_source(vec![stop(0, 1)]), None);
    }

    #[test]
    fn a_path_starts_with_a_move() {
        let to = Offset::new(SignedLength::points(1), SignedLength::points(2));
        let good = ShapePath::new(
            Extent::default(),
            vec![PathStep::Move { to }, PathStep::Close],
        );
        assert_eq!(good.unwrap().steps().len(), 2);
        assert_eq!(
            ShapePath::new(Extent::default(), vec![PathStep::Line { to }]),
            None
        );
        assert_eq!(ShapePath::new(Extent::default(), vec![]), None);
    }

    #[test]
    fn a_relative_rect_has_an_area_and_a_focus_can_be_a_point() {
        let pct = PctThousandths::new;
        let half = pct(50_000);
        assert!(RelativeRect::new(half, pct(-10_000), pct(49_999), pct(0)).is_some());
        assert!(RelativeRect::new(half, pct(0), half, pct(0)).is_none());
        assert!(RelativeRect::new(pct(i32::MAX), pct(0), pct(i32::MAX), pct(0)).is_none());
        assert!(FocusRect::new(at(50_000), at(50_000), at(50_000), at(50_000)).is_some());
        assert!(FocusRect::new(at(0), at(60_000), at(0), at(40_001)).is_none());
    }
}
