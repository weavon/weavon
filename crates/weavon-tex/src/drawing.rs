//! The types of the vector drawings of a page.

use std::rc::Rc;

use crate::scaled::Scaled;
use crate::ship::{Point, rounded};

/// A map from the point (x, y) to the point (a x + c y + e, b x + d y + f), in
/// the coordinates of [`Point`]. The numbers `e` and `f` are scaled points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    /// The numbers `a`, `b`, `c`, `d`, `e` and `f`.
    pub values: [f64; 6],
}

impl Matrix {
    pub(crate) const IDENTITY: Matrix = Matrix {
        values: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };

    pub(crate) fn after(&self, inner: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.values;
        let [a2, b2, c2, d2, e2, f2] = inner.values;
        let turn = |x: f64, y: f64| (a * x + c * y, b * x + d * y);
        let ((a2, b2), (c2, d2), (e2, f2)) = (turn(a2, b2), turn(c2, d2), turn(e2, f2));
        Matrix {
            values: [a2, b2, c2, d2, e2 + e, f2 + f],
        }
    }

    pub(crate) fn apply(&self, at: Point) -> Point {
        let [a, b, c, d, e, f] = self.values;
        let (x, y) = (f64::from(at.x.0), f64::from(at.y.0));
        Point {
            x: rounded(a * x + c * y + e),
            y: rounded(b * x + d * y + f),
        }
    }

    /// Returns the matrix for a map in a system with its origin at `origin`
    /// and with a `y` that is larger further up.
    /// Returns `None` when a number is too large.
    pub(crate) fn upward([a, b, c, d, e, f]: [f64; 6], origin: Point) -> Option<Matrix> {
        let (x, y) = (f64::from(origin.x.0), f64::from(origin.y.0));
        let (b, c, f) = (-b, -c, -f);
        let values = [a, b, c, d, x + e - a * x - c * y, y + f - b * x - d * y];
        let is_finite = values.iter().all(|value| value.is_finite());
        is_finite.then_some(Matrix { values })
    }
}

/// A part of a page or of a tile that has no TeX font. The parts are in
/// painting order.
///
/// Each [`Graphic::Restore`] ends the last [`Graphic::Save`] that is open, and
/// a page and a tile have the same number of both. The ink is black at the
/// start of a page and of a tile.
#[derive(Debug, Clone, PartialEq)]
pub enum Graphic {
    /// A character that has no font. The packages `CJK` and `CJKutf8` in
    /// `packs/latex/shims` give the Chinese, Japanese and Korean text in this
    /// form, and the program that paints the page selects a font.
    Character {
        /// The character.
        character: char,
        /// The size of the font. The character has a square with this side.
        size: Scaled,
        /// The reference point, which is at the left on the baseline.
        at: Point,
    },
    /// A filled rectangle.
    Rule {
        /// The lower left corner.
        at: Point,
        /// The size to the right.
        width: Scaled,
        /// The size up.
        height: Scaled,
    },
    /// The ink of the glyphs and rules until the next change. A
    /// [`Graphic::Restore`] does not change it.
    Ink(Ink),
    /// The start of a scope.
    Save,
    /// The end of a scope and of its transformations and clips.
    Restore,
    /// Changes the places of all items that follow. The map of an earlier
    /// `Transform` applies after this one.
    Transform(Rc<Matrix>),
    /// Limits the items that follow to the inside of the path.
    Clip {
        /// The path. An open part has a straight line to its start.
        path: Rc<[Segment]>,
        /// The inside of the path.
        rule: FillRule,
    },
    /// A path with a fill, a line or both.
    Drawing(Rc<Drawing>),
    /// A rectangle with a color that changes.
    Shading(Rc<Shading>),
}

/// A part of a path. The first segment of a path is a [`Segment::Move`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment {
    /// The start of a line that the segment before does not draw.
    Move(Point),
    /// A straight line to the point.
    Line(Point),
    /// A cubic Bézier curve with two control points and its end.
    Curve(Point, Point, Point),
    /// A straight line to the last [`Segment::Move`] and a join.
    Close,
}

/// Which points are inside a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    /// The points with a winding number that is not zero.
    NonZero,
    /// The points with an odd winding number.
    EvenOdd,
}

/// A color in the model that the program uses. Each number is from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Color {
    /// The brightness.
    Gray(f32),
    /// Red, green and blue.
    Rgb([f32; 3]),
    /// Cyan, magenta, yellow and black.
    Cmyk([f32; 4]),
}

impl Color {
    pub(crate) const BLACK: Color = Color::Gray(0.0);
}

/// A color with its opacity, which is 0 for clear and 1 for solid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    /// The color.
    pub color: Color,
    /// The opacity.
    pub opacity: f32,
}

impl Ink {
    pub(crate) const BLACK: Ink = Ink {
        color: Color::BLACK,
        opacity: 1.0,
    };
}

/// The form of the two ends of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    /// The line stops at its end.
    Butt,
    /// The end has a half circle.
    Round,
    /// The line is longer by the half of its width.
    Square,
}

/// The form of a corner of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineJoin {
    /// A sharp corner, until [`Stroke::miter_limit`].
    Miter,
    /// A part of a circle.
    Round,
    /// A flat corner.
    Bevel,
}

/// The dashes of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dash {
    /// The lengths of a dash and a space in turn. A solid line has no lengths.
    /// The number of lengths is even, and one or more of them are positive.
    pub lengths: Rc<[Scaled]>,
    /// The distance from the start of the pattern to the start of the line.
    pub phase: Scaled,
}

/// How to draw the line of a path.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// The color of the line.
    pub ink: Ink,
    /// The width of the line. A line of zero is the thinnest possible line.
    pub width: Scaled,
    /// The ends of the line.
    pub cap: LineCap,
    /// The corners of the line.
    pub join: LineJoin,
    /// The largest ratio of the length of a sharp corner to the width.
    pub miter_limit: f32,
    /// The dashes.
    pub dash: Dash,
}

/// What covers the inside of a path.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// One color.
    Ink(Ink),
    /// The copies of a tile.
    Tiles {
        /// The tile.
        tiles: Rc<Tiles>,
        /// The opacity of all copies.
        opacity: f32,
    },
    /// The pattern or the color space of the PDF file with this name. Only a
    /// literal of the PDF mode has it.
    Resource(Rc<str>),
}

/// A tile that repeats in two directions. Its place on the page does not
/// depend on the transformations around the path.
#[derive(Debug, Clone, PartialEq)]
pub struct Tiles {
    /// The parts of one tile. A part outside `corners` does not show.
    pub items: Vec<Graphic>,
    /// The upper left and the lower right corner of one tile.
    pub corners: [Point; 2],
    /// The distances from one tile to the next one.
    pub step: Point,
    /// The map from the points of the tile to the points of the page.
    pub matrix: Matrix,
}

/// The fill of a path. A part of the path that is open has a straight line to
/// its start.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    /// What covers the inside.
    pub paint: Paint,
    /// The inside.
    pub rule: FillRule,
}

/// A path that a program has to fill, to stroke or both. The fill comes first.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The path.
    pub path: Rc<[Segment]>,
    /// The fill.
    pub fill: Option<Fill>,
    /// The line.
    pub stroke: Option<Stroke>,
}

/// The line or the circles along which the color of a [`Shading`] changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gradient {
    /// The color changes from the first point to the second point.
    Linear(Point, Point),
    /// The color changes from the point `focus` to the circle.
    Radial {
        /// The point of the first color.
        focus: Point,
        /// The center of the circle of the last color.
        center: Point,
        /// The radius of the circle.
        radius: Scaled,
    },
}

/// A rectangle with a color that changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shading {
    /// The lower left corner.
    pub at: Point,
    /// The size to the right.
    pub width: Scaled,
    /// The size up.
    pub height: Scaled,
    /// The direction of the change.
    pub gradient: Gradient,
    /// The place from 0 to 1 and the color of each stop, in order. There are
    /// two or more stops, and a place is not smaller than the place before it.
    pub stops: Vec<(f32, Color)>,
    /// The opacity.
    pub opacity: f32,
}
