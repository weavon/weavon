//! The room that is left on a page.

use crate::LayoutGrid;
use crate::lines::{Line, LineKind};
use crate::section::Body;
use weavon_office_metrics::VerticalPosition;

/// A line that ends this far below the body still fits. The value is less
/// than one twentieth of a point, the unit of Word.
pub(crate) const TOLERANCE: f64 = 0.01;

/// The free part of a page. A copy of it makes a forecast.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Room {
    /// Where the next line starts, from the top of the page.
    y: f64,
    scaled: Option<Scaled>,
    /// The bottom of the body.
    bottom: f64,
    /// The height of the footnotes on the page.
    notes: f64,
    /// The height of the line above the footnotes.
    separator: f64,
    /// The height of the footnotes that continue on the next page. When it is
    /// above zero, only `bound` more lines go on this page.
    carried: f64,
    /// The lines that must stay with the line whose footnotes split.
    bound: usize,
    /// The page starts with footnotes from the page before. Word does not
    /// split the footnotes of such a page.
    continued: bool,
}

/// What must be below a line on its page.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Below<'a> {
    /// The space after the paragraph when this line or its last bound line is
    /// the last one of the paragraph.
    pub(crate) after: f64,
    /// The lines that must be on the page of the line. They need room here
    /// only when the footnotes of the line split.
    pub(crate) bound: &'a [Line],
    /// `w:keepLines` puts all the lines below on the same page, so the
    /// footnotes of the line do not split.
    pub(crate) whole: bool,
}

#[derive(Debug, Clone, Copy)]
struct Scaled {
    y: VerticalPosition,
    bottom: VerticalPosition,
    grid: LayoutGrid,
}

impl Room {
    pub(crate) fn top(&self) -> f64 {
        self.scaled
            .map_or(self.y, |pos| pos.y.position(pos.grid).points())
    }

    /// The room of a new page that starts with `carried` points of footnotes
    /// from the page before. If the available space cannot reduce the
    /// remaining height, the page takes all the notes.
    pub(crate) fn new(body: Body, separator: f64, carried: f64, grid: Option<LayoutGrid>) -> Self {
        let mut room = Self {
            y: body.top,
            scaled: grid.map(|grid| Scaled {
                y: VerticalPosition::default().advanced(body.top),
                bottom: VerticalPosition::default().advanced(body.bottom),
                grid,
            }),
            bottom: body.bottom,
            separator: crate::length(separator),
            continued: carried > 0.0,
            ..Self::default()
        };
        if carried - room.free_for_notes() < carried {
            room.hold(carried);
        } else {
            room.notes = carried;
        }
        room
    }

    pub(crate) fn carried(&self) -> f64 {
        self.carried
    }

    /// The footnotes on the page and the ones that it carries.
    pub(crate) fn all_notes(&self) -> f64 {
        (self.notes + self.carried).min(f64::MAX)
    }

    /// The height of the footnotes with the line above them.
    pub(crate) fn note_area(&self) -> f64 {
        self.area_with(0.0)
    }

    pub(crate) fn advance(&mut self, height: f64) {
        if let Some(pos) = &mut self.scaled {
            pos.y = pos.y.advanced(crate::length(height));
        } else {
            self.y = (self.y + crate::length(height)).min(f64::MAX);
        }
    }

    /// Puts a line on the page when it has room.
    pub(crate) fn take(&mut self, line: &Line, below: Below<'_>) -> bool {
        if line.kind == LineKind::Break {
            self.advance(line.height);
            return true;
        }
        if self.carried > 0.0 {
            let stays = self.bound > 0;
            if stays {
                self.bound -= 1;
                self.advance(line.height);
                self.carried = (self.carried + crate::length(line.notes.height)).min(f64::MAX);
            }
            return stays;
        }
        let notes = crate::length(line.notes.height);
        let area = self.area_with(notes);
        let need = if area > 0.0 {
            crate::length(line.height)
                + if below.bound.is_empty() {
                    below.after
                } else {
                    0.0
                }
        } else {
            crate::length(line.text)
        };
        let fits = match self.scaled {
            Some(pos) => {
                pos.y.advanced(need).position(pos.grid)
                    <= pos.bottom.advanced(-area).position(pos.grid)
            }
            None => self.y + need <= self.bottom - area + TOLERANCE,
        };
        let here = if fits {
            notes
        } else if let Some(part) = self.part_of_notes(line, notes, below) {
            self.bound = below.bound.len();
            part
        } else {
            return false;
        };
        self.advance(line.height);
        self.notes += here;
        self.carried = notes - here;
        true
    }

    /// The part of the footnotes of a line that has room below the line and
    /// the lines that are bound to it.
    fn part_of_notes(&self, line: &Line, notes: f64, below: Below<'_>) -> Option<f64> {
        let splits = notes > 0.0 && !self.continued && !below.whole;
        let split = line.notes.split.filter(|_| splits)?;
        let lines = std::iter::once(line).chain(below.bound);
        let lines: f64 = lines.map(|line| crate::length(line.height)).sum();
        let room = self.free_for_notes() - lines - below.after;
        split.part(notes, room)
    }

    /// Puts a line on the page that has no room for it.
    pub(crate) fn force(&mut self, line: &Line) {
        self.advance(line.height);
        self.hold(line.notes.height);
    }

    fn area_with(&self, notes: f64) -> f64 {
        let notes = self.notes + notes;
        if notes > 0.0 {
            (notes + self.separator).min(f64::MAX)
        } else {
            0.0
        }
    }

    fn free_for_notes(&self) -> f64 {
        match self.scaled {
            Some(pos) => {
                pos.bottom
                    .advanced(-self.separator)
                    .advanced(-self.notes)
                    .position(LayoutGrid::Unquantized)
                    .points()
                    - pos.y.position(LayoutGrid::Unquantized).points()
            }
            None => self.bottom - self.y - self.separator - self.notes,
        }
    }

    /// Adds footnotes up to the bottom of the body and carries the rest.
    fn hold(&mut self, notes: f64) {
        let notes = crate::length(notes);
        let here = notes.min(self.free_for_notes().max(0.0));
        self.notes += here;
        self.carried = (self.carried + (notes - here)).min(f64::MAX);
    }
}
