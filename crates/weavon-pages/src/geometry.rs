/// A point with finite coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    x: f32,
    y: f32,
}

impl Point {
    /// The point (0, 0).
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    /// The point (x, y), or `None` when a coordinate is NaN or infinite.
    pub fn new(x: f32, y: f32) -> Option<Self> {
        (x.is_finite() && y.is_finite()).then_some(Self { x, y })
    }

    /// The horizontal coordinate.
    pub fn x(self) -> f32 {
        self.x
    }

    /// The vertical coordinate.
    pub fn y(self) -> f32 {
        self.y
    }
}

/// A rectangle with finite edges, `x0 <= x1` and `y0 <= y1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Rect {
    /// The rectangle between two corners in any order, or `None` when an
    /// edge is NaN or infinite.
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Self> {
        Some(Self::from_points(Point::new(x0, y0)?, Point::new(x1, y1)?))
    }

    /// The rectangle between two corners in any order.
    pub fn from_points(a: Point, b: Point) -> Self {
        Self {
            x0: a.x.min(b.x),
            y0: a.y.min(b.y),
            x1: a.x.max(b.x),
            y1: a.y.max(b.y),
        }
    }

    pub(crate) fn ordered(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Self> {
        let finite = [x0, y0, x1, y1].iter().all(|edge| edge.is_finite());
        (finite && x0 <= x1 && y0 <= y1).then_some(Self { x0, y0, x1, y1 })
    }

    /// The smallest x.
    pub fn x0(self) -> f32 {
        self.x0
    }

    /// The smallest y.
    pub fn y0(self) -> f32 {
        self.y0
    }

    /// The largest x.
    pub fn x1(self) -> f32 {
        self.x1
    }

    /// The largest y.
    pub fn y1(self) -> f32 {
        self.y1
    }

    /// `x1 - x0`.
    pub fn width(self) -> f32 {
        self.x1 - self.x0
    }

    /// `y1 - y0`.
    pub fn height(self) -> f32 {
        self.y1 - self.y0
    }

    /// The width times the height.
    pub fn area(self) -> f32 {
        self.area64() as f32
    }

    fn area64(self) -> f64 {
        (f64::from(self.x1) - f64::from(self.x0)) * (f64::from(self.y1) - f64::from(self.y0))
    }

    /// The point halfway between the corners.
    pub fn center(self) -> Point {
        Point {
            x: self.x0 / 2.0 + self.x1 / 2.0,
            y: self.y0 / 2.0 + self.y1 / 2.0,
        }
    }

    /// The smallest rectangle that holds both rectangles.
    pub fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    /// The common part of both rectangles, or `None` when they do not
    /// touch. Rectangles that share only an edge give a rectangle with no
    /// area.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let rect = Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        };
        (rect.x0 <= rect.x1 && rect.y0 <= rect.y1).then_some(rect)
    }

    /// The area of the intersection divided by the area of the union, from
    /// 0 to 1. It is 0 when the union has no area.
    pub fn iou(self, other: Self) -> f32 {
        let common = self.intersect(other).map_or(0.0, Self::area64);
        let total = self.area64() + other.area64() - common;
        if total > 0.0 {
            (common / total) as f32
        } else {
            0.0
        }
    }

    /// Whether the point is inside the rectangle or on its edge.
    pub fn contains_point(self, point: Point) -> bool {
        (self.x0..=self.x1).contains(&point.x) && (self.y0..=self.y1).contains(&point.y)
    }

    /// Whether the other rectangle is inside this rectangle or on its edge.
    pub fn contains_rect(self, other: Self) -> bool {
        self.x0 <= other.x0 && self.y0 <= other.y0 && other.x1 <= self.x1 && other.y1 <= self.y1
    }
}

/// The clockwise rotation of a page when it is shown, as the PDF key
/// `/Rotate` gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Rotation {
    /// No rotation.
    #[default]
    Deg0,
    /// A quarter turn clockwise.
    Deg90,
    /// A half turn.
    Deg180,
    /// Three quarter turns clockwise, or a quarter turn counterclockwise.
    Deg270,
}

impl Rotation {
    /// The rotation of a `/Rotate` value, which must be a multiple of 90.
    /// Each value counts modulo 360, so -90 gives `Deg270` and 450 gives
    /// `Deg90`. A value that is not a multiple of 90 gives `None`.
    pub fn from_degrees(degrees: i64) -> Option<Self> {
        match degrees.rem_euclid(360) {
            0 => Some(Self::Deg0),
            90 => Some(Self::Deg90),
            180 => Some(Self::Deg180),
            270 => Some(Self::Deg270),
            _ => None,
        }
    }

    /// The rotation in degrees, which is 0, 90, 180 or 270.
    pub fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    /// Whether the rotation swaps the width and the height.
    pub fn is_quarter_turn(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }
}

/// A 2D affine transform with finite coefficients `[a, b, c, d, e, f]`.
///
/// The convention is that of a PDF matrix. The point (x, y) goes to
/// (a·x + c·y + e, b·x + d·y + f). Each method computes in `f64` and
/// rounds the result to `f32` once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D([f32; 6]);

impl Transform2D {
    /// The transform that changes no point.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// The transform with these coefficients, or `None` when a coefficient
    /// is NaN or infinite.
    pub fn new(coefficients: [f32; 6]) -> Option<Self> {
        coefficients
            .iter()
            .all(|value| value.is_finite())
            .then_some(Self(coefficients))
    }

    fn from_f64(coefficients: [f64; 6]) -> Option<Self> {
        Self::new(coefficients.map(|value| value as f32))
    }

    pub(crate) const fn from_finite(coefficients: [f32; 6]) -> Self {
        Self(coefficients)
    }

    /// The coefficients `[a, b, c, d, e, f]`.
    pub fn coefficients(self) -> [f32; 6] {
        self.0
    }

    fn wide(self) -> [f64; 6] {
        self.0.map(f64::from)
    }

    /// The transform that applies `self` first and `next` second. In PDF
    /// terms it is the matrix product `self × next`, as the operator `cm`
    /// joins a matrix to the current transformation matrix. `None` when a
    /// coefficient of the product is not finite.
    pub fn multiply(self, next: Self) -> Option<Self> {
        let [a1, b1, c1, d1, e1, f1] = self.wide();
        let [a2, b2, c2, d2, e2, f2] = next.wide();
        Self::from_f64([
            a1 * a2 + b1 * c2,
            a1 * b2 + b1 * d2,
            c1 * a2 + d1 * c2,
            c1 * b2 + d1 * d2,
            e1 * a2 + f1 * c2 + e2,
            e1 * b2 + f1 * d2 + f2,
        ])
    }

    /// `a·d - b·c`, the factor by which the transform scales an area.
    pub fn determinant(self) -> f32 {
        let [a, b, c, d, _, _] = self.wide();
        (a * d - b * c) as f32
    }

    /// The transform that undoes this transform, or `None` when the
    /// determinant is 0 or the inverse is not finite.
    pub fn invert(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.wide();
        let det = a * d - b * c;
        if det == 0.0 {
            return None;
        }
        Self::from_f64([
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ])
    }

    /// The image of a point, or `None` when it is not finite.
    pub fn transform_point(self, point: Point) -> Option<Point> {
        let [a, b, c, d, e, f] = self.wide();
        let (x, y) = (f64::from(point.x), f64::from(point.y));
        Point::new((a * x + c * y + e) as f32, (b * x + d * y + f) as f32)
    }

    /// The smallest rectangle that holds the image of each corner, or
    /// `None` when an image is not finite.
    pub fn transform_rect(self, rect: Rect) -> Option<Rect> {
        let corner = |x, y| self.transform_point(Point { x, y });
        let diagonal = Rect::from_points(corner(rect.x0, rect.y0)?, corner(rect.x1, rect.y1)?);
        let other = Rect::from_points(corner(rect.x1, rect.y0)?, corner(rect.x0, rect.y1)?);
        Some(diagonal.union(other))
    }
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}
