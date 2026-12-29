//! The parts of a line that stay free beside the drawings of a page.

use super::{Distances, Rect};
use crate::units::Emu;

/// The least width of a free part in which Word puts text beside a drawing, one inch.
pub const LEAST_WIDTH: Emu = Emu(914_400);

/// The length of the side of the grid on which a wrap polygon is drawn (`wp:wrapPolygon`).
pub const POLYGON_SIDE: i64 = 21_600;

/// The sides of a drawing that take text (`wrapText`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapSide {
    /// Both sides (`bothSides`).
    #[default]
    Both,
    /// Only the left side.
    Left,
    /// Only the right side.
    Right,
    /// Only the wider side.
    Largest,
}

/// How text flows around an anchored drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    /// The text ignores the drawing, which lies in front of it, or behind it when `behind` is
    /// set (`wp:wrapNone` with `behindDoc`).
    None {
        /// Whether the text covers the drawing.
        behind: bool,
    },
    /// The text flows around the box of the drawing (`wp:wrapSquare`).
    #[default]
    Square,
    /// The text follows the outline of the drawing (`wp:wrapTight`).
    Tight,
    /// The text follows the outline, also where it opens inwards (`wp:wrapThrough`).
    Through,
    /// No text beside the drawing (`wp:wrapTopAndBottom`).
    TopAndBottom,
}

impl Wrap {
    /// Whether the drawing takes room from the text.
    #[must_use]
    pub fn moves_text(self) -> bool {
        !matches!(self, Self::None { .. })
    }
}

/// The part of a line, or of a column, between two horizontal places.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interval {
    /// The left end.
    pub left: Emu,
    /// The right end.
    pub right: Emu,
}

impl Interval {
    fn bounds(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            right: self.right.max(other.right),
        }
    }

    fn intersects(&self, column: Self) -> bool {
        self.right > self.left && self.right > column.left && self.left < column.right
    }

    /// The width, or zero when the ends have changed sides.
    #[must_use]
    pub fn width(&self) -> Emu {
        (self.right - self.left).at_least_zero()
    }
}

/// The room that one drawing takes from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exclusion<'a> {
    /// The box of the drawing.
    pub area: Rect,
    /// How text flows around the drawing.
    pub wrap: Wrap,
    /// The sides that take text.
    pub side: WrapSide,
    /// The distances to the text. [`Wrap::Tight`] and [`Wrap::Through`] use only the left and
    /// the right one, and [`Wrap::TopAndBottom`] only the other two.
    pub distances: Distances,
    /// The outline of [`Wrap::Tight`] and [`Wrap::Through`], on a grid of [`POLYGON_SIDE`] by
    /// [`POLYGON_SIDE`] over the box. The box itself when it is empty.
    pub polygon: &'a [(i64, i64)],
}

impl Exclusion<'_> {
    /// The outer bounds of the blocked parts of a line. Use [`free_parts`] for the gaps
    /// inside a drawing with through wrapping.
    #[must_use]
    pub fn blocked(&self, top: Emu, bottom: Emu, column: Interval) -> Option<Interval> {
        let mut parts = Vec::new();
        self.exclusions(top, bottom, column, &mut parts);
        parts
            .into_iter()
            .filter(|part| part.intersects(column))
            .reduce(Interval::bounds)
    }

    #[inline(never)]
    fn exclusions(&self, top: Emu, bottom: Emu, column: Interval, out: &mut Vec<Interval>) {
        if top >= bottom
            || column.left >= column.right
            || !self.wrap.moves_text()
            || self.area.width() == Emu::ZERO
            || self.area.height() == Emu::ZERO
        {
            return;
        }
        let first = out.len();
        if matches!(self.wrap, Wrap::Tight | Wrap::Through) && self.polygon.len() > 2 {
            self.outline_between(top, bottom, out);
        } else {
            let (from, to) = self.rows();
            if top >= to || bottom <= from {
                return;
            }
            if self.wrap == Wrap::TopAndBottom {
                out.push(column);
                return;
            }
            out.push(Interval {
                left: self.area.left,
                right: self.area.right,
            });
        }
        for part in &mut out[first..] {
            part.left -= self.distances.left.at_least_zero();
            part.right += self.distances.right.at_least_zero();
        }
        if self.wrap == Wrap::Through && self.side == WrapSide::Both {
            return;
        }
        let Some(mut blocked) = out.drain(first..).reduce(Interval::bounds) else {
            return;
        };
        let largest_is_left = blocked.left - column.left >= column.right - blocked.right;
        match self.side {
            WrapSide::Both => {}
            WrapSide::Left => blocked.right = blocked.right.max(column.right),
            WrapSide::Right => blocked.left = blocked.left.min(column.left),
            WrapSide::Largest if largest_is_left => {
                blocked.right = blocked.right.max(column.right);
            }
            WrapSide::Largest => blocked.left = blocked.left.min(column.left),
        }
        out.push(blocked);
    }

    /// The first and the last vertical place at which the drawing takes room.
    fn rows(&self) -> (Emu, Emu) {
        if matches!(self.wrap, Wrap::Tight | Wrap::Through) && self.polygon.len() > 2 {
            let y = |value| self.area.top + self.area.height().scale(value, POLYGON_SIDE);
            let mut rows = self.polygon.iter().map(|&(_, value)| y(value));
            let start = rows.next().unwrap_or(self.area.top);
            return rows.fold((start, start), |(low, high), y| (low.min(y), high.max(y)));
        }
        let distances = match self.wrap {
            Wrap::Tight | Wrap::Through => (Emu::ZERO, Emu::ZERO),
            _ => (
                self.distances.top.at_least_zero(),
                self.distances.bottom.at_least_zero(),
            ),
        };
        (self.area.top - distances.0, self.area.bottom + distances.1)
    }

    /// Project the clipped edges and the filled intervals at the top of the line.
    #[inline(never)]
    fn outline_between(&self, top: Emu, bottom: Emu, out: &mut Vec<Interval>) {
        let point = |&(x, y): &(i64, i64)| {
            (
                self.area.left + self.area.width().scale(x, POLYGON_SIDE),
                self.area.top + self.area.height().scale(y, POLYGON_SIDE),
            )
        };
        let ends = self.polygon.iter().zip(self.polygon.iter().cycle().skip(1));
        let mut crossings = Vec::new();
        for (from, to) in ends {
            let ((x1, y1), (x2, y2)) = (point(from), point(to));
            let ((x1, y1), (x2, y2)) = if y1 <= y2 {
                ((x1, y1), (x2, y2))
            } else {
                ((x2, y2), (x1, y1))
            };
            if y1 >= bottom || y2 <= top {
                continue;
            }
            let at = |y: Emu| x1 + (x2 - x1).scale((y - y1).0, (y2 - y1).0);
            let (first, last) = if y1 == y2 {
                (x1, x2)
            } else {
                (at(y1.max(top)), at(y2.min(bottom)))
            };
            if y1 <= top {
                let pos = crossings.partition_point(|&x| x <= first);
                crossings.insert(pos, first);
            }
            if first != last {
                out.push(Interval {
                    left: first.min(last),
                    right: first.max(last),
                });
            }
        }
        for &[left, right] in crossings.as_chunks::<2>().0 {
            out.push(Interval { left, right });
        }
    }
}

/// Puts the free parts of a line between `top` and `bottom` in `column` into `free`, from left
/// to right. A part beside a drawing that is narrower than `least` takes no text; Word uses
/// [`LEAST_WIDTH`]. A line that meets no drawing keeps the whole column.
#[inline(never)]
pub fn free_parts(
    top: Emu,
    bottom: Emu,
    column: Interval,
    exclusions: &[Exclusion<'_>],
    least: Emu,
    free: &mut Vec<Interval>,
) {
    free.clear();
    if column.width() == Emu::ZERO {
        return;
    }
    let mut blocked = Vec::new();
    for exclusion in exclusions {
        exclusion.exclusions(top, bottom, column, &mut blocked);
    }
    blocked.retain(|part| part.intersects(column));
    if blocked.is_empty() {
        free.push(column);
        return;
    }
    let mut ordered: Vec<Interval> = Vec::with_capacity(blocked.len());
    for part in blocked {
        let pos = ordered.partition_point(|other| other.left <= part.left);
        ordered.insert(pos, part);
    }
    let mut left = column.left;
    for part in ordered {
        if part.left > left && part.left - left >= least {
            free.push(Interval {
                left,
                right: part.left,
            });
        }
        left = left.max(part.right);
    }
    if column.right > left && column.right - left >= least {
        free.push(Interval {
            left,
            right: column.right,
        });
    }
}

/// The first place at or below `top` where a line of `height` has a free part. The free parts
/// of that line are in `free`. The line stays below the last drawing that leaves no room.
#[inline(never)]
pub fn next_free_line(
    top: Emu,
    height: Emu,
    column: Interval,
    exclusions: &[Exclusion<'_>],
    least: Emu,
    free: &mut Vec<Interval>,
) -> Emu {
    let mut top = top;
    loop {
        free_parts(top, top + height, column, exclusions, least, free);
        if !free.is_empty() {
            return top;
        }
        let below = exclusions
            .iter()
            .filter(|item| item.blocked(top, top + height, column).is_some())
            .map(|item| item.rows().1)
            .filter(|end| *end > top)
            .min();
        match below {
            Some(below) => top = below,
            None => return top,
        }
    }
}
