//! Tab stops, paragraph indents, and the labels of lists.
//!
//! A [`Ruler`] holds what one paragraph needs to place its tabs. [`ListState`] counts the
//! paragraphs of the lists of a document and gives their labels.

mod lists;

pub use lists::{LEVELS, Level, List, ListState};

use crate::units::Twips;

/// The distance between default tab stops when the document sets none (`w:defaultTabStop`).
pub const DEFAULT_TAB: Twips = Twips(720);

/// The kind of a tab stop (`w:tab w:val`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabKind {
    /// The text starts at the stop (`left`, `start`, and `num` of old documents).
    #[default]
    Left,
    /// The middle of the text is at the stop.
    Center,
    /// The text ends at the stop (`right` or `end`).
    Right,
    /// The decimal point of the text is at the stop.
    Decimal,
    /// A vertical line at the position. It stops no tab.
    Bar,
    /// Removes the stop of an earlier level of the style cascade at this position.
    Clear,
}

/// A custom tab stop (`w:tabs/w:tab`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabStop {
    /// The distance from the left edge of the text column.
    pub position: Twips,
    /// The kind of the stop.
    pub kind: TabKind,
}

/// Adds the stops of one level of the style cascade to those of the earlier levels. A stop
/// replaces an earlier one at its position, and [`TabKind::Clear`] removes it. The result is
/// in rising order.
pub fn add_tab_stops(stops: &mut Vec<TabStop>, own: &[TabStop]) {
    for stop in own {
        let place = stops.binary_search_by_key(&stop.position, |old| old.position);
        match (place, stop.kind) {
            (Ok(index), TabKind::Clear) => {
                stops.remove(index);
            }
            (Err(_), TabKind::Clear) => {}
            (Ok(index), _) => {
                if let Some(old) = stops.get_mut(index) {
                    *old = *stop;
                }
            }
            (Err(index), _) => stops.insert(index, *stop),
        }
    }
}

/// The indents of a paragraph (`w:ind`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Indents {
    /// The left indent of the lines after the first.
    pub left: Twips,
    /// The right indent.
    pub right: Twips,
    /// The start of the first line from `left`: `w:firstLine`, or `w:hanging` as a negative
    /// length. The two are one property, so a later level of the cascade that sets one of them
    /// replaces the other.
    pub first_line: Twips,
}

impl Indents {
    /// The start of a line, from the left edge of the text column.
    #[must_use]
    pub fn line_start(&self, first: bool) -> Twips {
        if first {
            self.left + self.first_line
        } else {
            self.left
        }
    }
}

/// The widths of the text between a tab and the next tab or the end of the line. Spaces count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    /// The width of the text.
    pub width: Twips,
    /// The width of the text before its decimal point, or `width` when it has none.
    pub before_point: Twips,
}

/// What a paragraph needs to place its tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ruler<'a> {
    /// The custom stops in rising order.
    pub stops: &'a [TabStop],
    /// The distance between default stops.
    pub default_tab: Twips,
    /// The indents of the paragraph.
    pub indents: Indents,
}

impl Default for Ruler<'_> {
    fn default() -> Self {
        Self {
            stops: &[],
            default_tab: DEFAULT_TAB,
            indents: Indents::default(),
        }
    }
}

impl Ruler<'_> {
    /// The stop that a tab at `position` goes to: the first custom stop beyond it, or the left
    /// indent when that comes first, or else the next default stop. All positions count from
    /// the left edge of the text column. `None` when the document has no default stops.
    #[must_use]
    pub fn next_stop(&self, position: Twips) -> Option<TabStop> {
        let custom = self
            .stops
            .iter()
            .copied()
            .filter(|stop| !matches!(stop.kind, TabKind::Bar | TabKind::Clear))
            .find(|stop| stop.position > position);
        let indent = (self.indents.left > position).then_some(TabStop {
            position: self.indents.left,
            kind: TabKind::Left,
        });
        match (custom, indent) {
            (Some(custom), Some(indent)) if indent.position < custom.position => Some(indent),
            (Some(custom), _) => Some(custom),
            (None, Some(indent)) => Some(indent),
            (None, None) => self.default_stop(position),
        }
    }

    fn default_stop(&self, position: Twips) -> Option<TabStop> {
        let step = self.default_tab.0;
        if step <= 0 {
            return None;
        }
        let distance = step - position.0.rem_euclid(step);
        Some(TabStop {
            position: Twips(position.0.checked_add(distance)?),
            kind: TabKind::Left,
        })
    }

    /// The start of the text after a tab at `position`. Text that has no room before its stop
    /// starts at the tab.
    #[must_use]
    pub fn after_tab(&self, position: Twips, segment: Segment) -> Twips {
        let Some(stop) = self.next_stop(position) else {
            return position;
        };
        let before = match stop.kind {
            TabKind::Center => Twips(segment.width.0 / 2),
            TabKind::Right => segment.width,
            TabKind::Decimal => segment.before_point,
            TabKind::Left | TabKind::Bar | TabKind::Clear => Twips::ZERO,
        };
        (stop.position - before.at_least_zero()).max(position)
    }

    /// The places of a list label and of the text after it.
    #[must_use]
    pub fn place_label(&self, label: &Label) -> LabelPlace {
        let anchor = self.indents.line_start(true);
        let width = label.width.at_least_zero();
        let start = match label.alignment {
            LabelAlignment::Left => anchor,
            LabelAlignment::Center => anchor - Twips(width.0 / 2),
            LabelAlignment::Right => anchor - width,
        };
        let end = start + width;
        let text = match label.suffix {
            LabelSuffix::Tab => self.next_stop(end).map_or(end, |stop| stop.position),
            LabelSuffix::Space(width) => end + width.at_least_zero(),
            LabelSuffix::Nothing => end,
        };
        LabelPlace { label: start, text }
    }
}

/// The place of a list label at its anchor, the start of the first line (`w:lvlJc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelAlignment {
    /// The label starts at the anchor.
    #[default]
    Left,
    /// The middle of the label is at the anchor.
    Center,
    /// The label ends at the anchor.
    Right,
}

/// What follows a list label (`w:suff`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelSuffix {
    /// A tab. This is the rule when `w:suff` is absent.
    #[default]
    Tab,
    /// A space of this width, in the font of the label.
    Space(Twips),
    /// Nothing.
    Nothing,
}

/// The label of a list paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Label {
    /// The width of the label.
    pub width: Twips,
    /// The place of the label at the start of the first line.
    pub alignment: LabelAlignment,
    /// What follows the label.
    pub suffix: LabelSuffix,
}

/// The result of [`Ruler::place_label`], from the left edge of the text column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LabelPlace {
    /// The left edge of the label.
    pub label: Twips,
    /// The left edge of the text.
    pub text: Twips,
}

/// What an absolute tab is aligned to (`w:ptab w:relativeTo`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AbsoluteTabBase {
    /// The edges of the text column.
    #[default]
    Margin,
    /// The indents of the paragraph.
    Indent,
}

/// The start of the text after an absolute tab (`w:ptab`) at `position`. `alignment` is
/// [`TabKind::Left`], [`TabKind::Center`] or [`TabKind::Right`], and `width` is the width of the
/// text column. `None` when the place of the text lies before `position`, where Word starts a
/// new line.
#[must_use]
pub fn after_absolute_tab(
    position: Twips,
    alignment: TabKind,
    base: AbsoluteTabBase,
    indents: Indents,
    width: Twips,
    segment: Segment,
) -> Option<Twips> {
    let width = width.at_least_zero();
    let segment_width = segment.width.at_least_zero();
    let (left, right) = match base {
        AbsoluteTabBase::Margin => (Twips::ZERO, width),
        AbsoluteTabBase::Indent => (indents.left, width - indents.right),
    };
    let start = match alignment {
        TabKind::Center => left + Twips((right - left - segment_width).0 / 2),
        TabKind::Right => right - segment_width,
        _ => left,
    };
    (start >= position).then_some(start)
}
