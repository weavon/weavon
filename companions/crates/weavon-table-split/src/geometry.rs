//! Positions of text and drawn lines on a page.

const DESCENT_RATIO: f32 = 0.2;
const SHARED_COLUMN_OVERLAP: f32 = 0.25;

/// A closed range of coordinates on one axis, with `lo <= hi`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    /// The smaller coordinate.
    pub lo: f32,
    /// The larger coordinate.
    pub hi: f32,
}

impl Interval {
    /// The interval between two coordinates in any order.
    pub fn new(a: f32, b: f32) -> Self {
        Self {
            lo: a.min(b),
            hi: a.max(b),
        }
    }

    /// The length of the interval.
    pub fn width(self) -> f32 {
        self.hi - self.lo
    }

    /// The middle of the interval.
    pub fn center(self) -> f32 {
        self.lo.midpoint(self.hi)
    }

    /// The smallest interval that holds both intervals.
    pub fn union(self, other: Self) -> Self {
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }

    /// The shared length. It is negative when a gap separates the intervals,
    /// and its size is then the width of the gap.
    pub fn overlap(self, other: Self) -> f32 {
        self.hi.min(other.hi) - self.lo.max(other.lo)
    }

    /// Whether `value` is in the interval.
    pub fn contains(self, value: f32) -> bool {
        self.lo <= value && value <= self.hi
    }

    pub(crate) fn shares_column(self, other: Self) -> bool {
        self.overlap(other) > SHARED_COLUMN_OVERLAP * self.width().min(other.width())
    }
}

/// A piece of positioned text.
///
/// The origin is the top left corner of the upright page, x grows to the
/// right and y grows downwards. A span can hold one glyph, one word or a
/// whole line. A span with spaces inside is cut at the spaces, and all its
/// characters then count as equally wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanBox<'a> {
    /// The left edge.
    pub x0: f32,
    /// The top edge.
    pub y0: f32,
    /// The right edge.
    pub x1: f32,
    /// The bottom edge.
    pub y1: f32,
    /// The font size in points.
    pub font_size: f32,
    /// The Unicode text.
    pub text: &'a str,
}

impl<'a> SpanBox<'a> {
    /// A span from a run in PDF user space, where y grows upwards and
    /// `baseline` is the height of the baseline above the bottom of the page.
    pub fn from_baseline(
        text: &'a str,
        (x0, x1): (f32, f32),
        baseline: f32,
        font_size: f32,
        page_height: f32,
    ) -> Self {
        let bottom = page_height - baseline + DESCENT_RATIO * font_size;
        Self {
            x0,
            y0: bottom - font_size,
            x1,
            y1: bottom,
            font_size,
            text,
        }
    }

    pub(crate) fn is_usable(&self) -> bool {
        let edges = [self.x0, self.y0, self.x1, self.y1, self.font_size];
        edges.iter().all(|edge| edge.is_finite())
            && self.x0 <= self.x1
            && self.y0 <= self.y1
            && self.font_size > 0.0
    }
}

/// The direction of a [`GridLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// The line goes from left to right.
    Horizontal,
    /// The line goes from top to bottom.
    Vertical,
}

/// A drawn table rule, in the coordinates of [`SpanBox`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLine {
    /// The direction of the line.
    pub axis: Axis,
    /// The y of a horizontal line, or the x of a vertical line.
    pub at: f32,
    /// The start of the line on the other axis.
    pub from: f32,
    /// The end of the line on the other axis.
    pub to: f32,
}

impl GridLine {
    /// A line from PDF user space, where y grows upwards.
    pub fn from_page_space(axis: Axis, at: f32, from: f32, to: f32, page_height: f32) -> Self {
        match axis {
            Axis::Horizontal => Self {
                axis,
                at: page_height - at,
                from,
                to,
            },
            Axis::Vertical => Self {
                axis,
                at,
                from: page_height - to,
                to: page_height - from,
            },
        }
    }

    pub(crate) fn extent(&self) -> Interval {
        Interval::new(self.from, self.to)
    }

    pub(crate) fn ordered(&self) -> Self {
        let extent = self.extent();
        Self {
            from: extent.lo,
            to: extent.hi,
            ..*self
        }
    }

    pub(crate) fn is_usable(&self) -> bool {
        self.at.is_finite() && self.from.is_finite() && self.to.is_finite()
    }
}
