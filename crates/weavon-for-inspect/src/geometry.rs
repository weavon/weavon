/// Points in one inch.
pub(crate) const POINTS_PER_INCH: f64 = 72.0;

/// A rectangle in points, 72 to the inch. The y axis goes up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// The left edge.
    pub left: f64,
    /// The bottom edge.
    pub bottom: f64,
    /// The right edge.
    pub right: f64,
    /// The top edge.
    pub top: f64,
}

impl Rect {
    pub(crate) fn around(points: &[(f64, f64)]) -> Self {
        let empty = Self {
            left: f64::INFINITY,
            bottom: f64::INFINITY,
            right: f64::NEG_INFINITY,
            top: f64::NEG_INFINITY,
        };
        points.iter().fold(empty, |rect, (x, y)| Self {
            left: rect.left.min(*x),
            bottom: rect.bottom.min(*y),
            right: rect.right.max(*x),
            top: rect.top.max(*y),
        })
    }

    /// The width in points.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    /// The height in points.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.top - self.bottom
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            bottom: self.bottom.min(other.bottom),
            right: self.right.max(other.right),
            top: self.top.max(other.top),
        }
    }

    pub(crate) fn intersection(self, other: Self) -> Option<Self> {
        let both = Self {
            left: self.left.max(other.left),
            bottom: self.bottom.max(other.bottom),
            right: self.right.min(other.right),
            top: self.top.min(other.top),
        };
        (both.left <= both.right && both.bottom <= both.top).then_some(both)
    }

    /// Whether this area touches or crosses an edge of `page`.
    pub(crate) fn reaches_edge_of(self, page: Self) -> bool {
        /// The distance in points that counts as contact.
        const CONTACT: f64 = 0.01;
        self.left <= page.left + CONTACT
            || self.right >= page.right - CONTACT
            || self.bottom <= page.bottom + CONTACT
            || self.top >= page.top - CONTACT
    }

    pub(crate) fn grown(self, by: f64) -> Self {
        Self {
            left: self.left - by,
            bottom: self.bottom - by,
            right: self.right + by,
            top: self.top + by,
        }
    }
}

/// The matrix `[a b c d e f]` of PDF, for row vectors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Matrix(pub(crate) [f64; 6]);

impl Matrix {
    pub(crate) const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// This matrix, then `next`.
    pub(crate) fn then(self, next: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let (x, y) = next.apply(e, f);
        let [na, nb, nc, nd, ..] = next.0;
        Self([
            a * na + b * nc,
            a * nb + b * nd,
            c * na + d * nc,
            c * nb + d * nd,
            x,
            y,
        ])
    }

    pub(crate) fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    pub(crate) fn map(self, rect: Rect) -> Rect {
        Rect::around(&[
            self.apply(rect.left, rect.bottom),
            self.apply(rect.right, rect.bottom),
            self.apply(rect.left, rect.top),
            self.apply(rect.right, rect.top),
        ])
    }

    /// The length of a horizontal unit after the transformation.
    pub(crate) fn x_scale(self) -> f64 {
        self.0[0].hypot(self.0[1])
    }

    /// The length of a vertical unit after the transformation.
    pub(crate) fn y_scale(self) -> f64 {
        self.0[2].hypot(self.0[3])
    }
}
