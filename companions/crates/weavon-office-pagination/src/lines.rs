//! How many lines of a paragraph go on a page.

use crate::room::TOLERANCE;

/// The fewest lines that widow control leaves on each side of a page break.
const WIDOW_LINES: usize = 2;

/// What a line holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineKind {
    /// Text or an object.
    #[default]
    Text,
    /// Only the paragraph mark. The paragraph is empty.
    Mark,
    /// Text and then `w:br w:type="page"`.
    TextThenBreak,
    /// Only `w:br w:type="page"`. The line never moves to the next page.
    Break,
}

/// The footnotes that a line or a table row refers to.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Notes {
    /// The height of all the notes.
    pub height: f64,
    /// How the notes split between two pages, or `None` when they do not.
    pub split: Option<NoteSplit>,
}

/// How footnotes split between the page of their reference and the next page.
///
/// Since Word 2013 only the last footnote of a line splits. So
/// [`NoteSplit::stays`] holds the other footnotes and the first lines of the
/// last one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NoteSplit {
    /// The least height that stays on the page of the reference.
    pub stays: f64,
    /// The least height that goes to the next page.
    pub goes: f64,
    /// The height of one line of the notes. With zero the notes split at each
    /// height between the two limits.
    pub line: f64,
}

impl NoteSplit {
    /// The largest part of notes of the height `height` that `room` holds.
    pub(crate) fn part(&self, height: f64, room: f64) -> Option<f64> {
        let stays = crate::length(self.stays);
        let limit = height - crate::length(self.goes);
        if stays > limit || stays > room + TOLERANCE {
            return None;
        }
        let line = crate::length(self.line);
        if line == 0.0 {
            return Some(room.max(stays).min(limit));
        }
        let extra = (room + TOLERANCE).min(limit) - stays;
        Some(
            (stays + (extra / line).floor() * line)
                .min(limit)
                .min(room + TOLERANCE),
        )
    }
}

/// One line of a paragraph.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Line {
    /// The height of the line.
    pub height: f64,
    /// The height from the top of the line to the bottom of its text. The
    /// space that `w:line` adds below the text can go below the body.
    pub text: f64,
    /// The footnotes of the line.
    pub notes: Notes,
    /// What the line holds.
    pub kind: LineKind,
}

impl Line {
    /// A line of text with this height and no space below the text.
    pub fn new(height: f64) -> Self {
        Self {
            height,
            text: height,
            ..Self::default()
        }
    }

    pub(crate) const fn ends_page(&self) -> bool {
        matches!(self.kind, LineKind::TextThenBreak | LineKind::Break)
    }
}

/// The settings of a paragraph that control page breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepRules {
    /// `w:keepNext`.
    pub next: bool,
    /// `w:keepLines`.
    pub lines: bool,
    /// `w:widowControl`, which is on by default.
    pub widow_control: bool,
    /// `w:pageBreakBefore`.
    pub break_before: bool,
}

impl Default for KeepRules {
    fn default() -> Self {
        Self {
            next: false,
            lines: false,
            widow_control: true,
            break_before: false,
        }
    }
}

impl KeepRules {
    /// The number of lines to put on a page when `fitting` of the `count`
    /// lines that are left have room there.
    ///
    /// With zero, all the lines go to the next page. On a page that has no
    /// content the caller must put at least one line, because a paragraph can
    /// be higher than a page.
    pub fn lines_here(&self, fitting: usize, count: usize) -> usize {
        if fitting >= count {
            return count;
        }
        if self.lines {
            return 0;
        }
        if !self.widow_control {
            return fitting;
        }
        let most = fitting.min(count.saturating_sub(WIDOW_LINES));
        if most < WIDOW_LINES { 0 } else { most }
    }

    /// The number of its `count` lines that the paragraph needs on the page
    /// where it starts.
    pub fn least_lines(&self, count: usize) -> usize {
        match (self.lines, self.widow_control) {
            (true, _) => count,
            (false, true) if count < 2 * WIDOW_LINES => count,
            (false, true) => WIDOW_LINES,
            (false, false) => count.min(1),
        }
    }

    /// The number of lines below the line `at` of `count` lines that widow
    /// control puts on the same page.
    pub(crate) fn bound_lines(&self, at: usize, count: usize) -> usize {
        let below = count.saturating_sub(at + 1);
        let bound = if self.widow_control && count < 2 * WIDOW_LINES {
            below
        } else if self.widow_control && (at + 1 < WIDOW_LINES || below < WIDOW_LINES) {
            1
        } else {
            0
        };
        bound.min(below)
    }

    /// The number of last lines that a kept paragraph of `count` lines can
    /// send to the page of the next paragraph, or `None` when the paragraph
    /// cannot split.
    pub fn tail_lines(&self, count: usize) -> Option<usize> {
        let tail = if self.widow_control { WIDOW_LINES } else { 1 };
        (self.next && !self.lines && count >= 2 * tail).then_some(tail)
    }
}
