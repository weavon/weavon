//! DrawingML objects: the place of anchored drawings and the text that flows around them.
//!
//! [`Anchored::place`] gives the box of a drawing on its page (`wp:anchor`), and [`wrap`] gives
//! the parts of each line that stay free for text. An inline drawing (`wp:inline`) needs no
//! rule of its own: it is one wide character of the line, and its extent is its size.
//!
//! All lengths are in EMUs, and all places count from the top left corner of the page.

pub mod wrap;

use crate::CompatMode;
use crate::units::Emu;

/// A rectangle on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// The left edge.
    pub left: Emu,
    /// The top edge.
    pub top: Emu,
    /// The right edge.
    pub right: Emu,
    /// The bottom edge.
    pub bottom: Emu,
}

impl Rect {
    /// A rectangle from its top left corner and its size.
    #[must_use]
    pub fn new(left: Emu, top: Emu, size: Size) -> Self {
        Self {
            left,
            top,
            right: left + size.width.at_least_zero(),
            bottom: top + size.height.at_least_zero(),
        }
    }

    /// The width.
    #[must_use]
    pub fn width(&self) -> Emu {
        (self.right - self.left).at_least_zero()
    }

    /// The height.
    #[must_use]
    pub fn height(&self) -> Emu {
        (self.bottom - self.top).at_least_zero()
    }
}

/// The size of a drawing (`wp:extent`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// The width (`cx`).
    pub width: Emu,
    /// The height (`cy`).
    pub height: Emu,
}

/// What a horizontal place is measured from (`wp:positionH relativeFrom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HorizontalBase {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The text column of the anchor.
    #[default]
    Column,
    /// The place of the anchor in its line.
    Character,
    /// The left page margin.
    LeftMargin,
    /// The right page margin.
    RightMargin,
    /// The page margin at the binding: the left one on odd pages.
    InsideMargin,
    /// The page margin at the open side: the right one on odd pages.
    OutsideMargin,
}

/// What a vertical place is measured from (`wp:positionV relativeFrom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerticalBase {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The top of the anchor's paragraph.
    #[default]
    Paragraph,
    /// The line of the anchor.
    Line,
    /// The top page margin.
    TopMargin,
    /// The bottom page margin.
    BottomMargin,
    /// The top page margin on odd pages, and the bottom one on even pages.
    InsideMargin,
    /// The bottom page margin on odd pages, and the top one on even pages.
    OutsideMargin,
}

/// An alignment in the base area (`wp:align`), for both directions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// At the left or the top.
    #[default]
    Start,
    /// In the middle.
    Center,
    /// At the right or the bottom.
    End,
    /// At the start on odd pages, and at the end on even pages.
    Inside,
    /// At the end on odd pages, and at the start on even pages.
    Outside,
}

/// A place in one direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    /// A distance from the start of the base area (`wp:posOffset`).
    Offset(Emu),
    /// An alignment in the base area (`wp:align`).
    Align(Align),
    /// A distance as a share of the base area, in thousandths of a percent
    /// (`wp14:pctPosHOffset` and `wp14:pctPosVOffset`).
    Percent(i64),
}

/// The distances that text keeps from a drawing (`distT`, `distB`, `distL` and `distR`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Distances {
    /// The distance above the drawing.
    pub top: Emu,
    /// The distance below the drawing.
    pub bottom: Emu,
    /// The distance at the left.
    pub left: Emu,
    /// The distance at the right.
    pub right: Emu,
}

/// The page of an anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The size of the page.
    pub size: Size,
    /// The area between the page margins.
    pub text: Rect,
    /// Whether the page number is even, which swaps inside and outside.
    pub even: bool,
}

/// The place of the anchor of a drawing on its page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchor {
    /// The left edge of the text column.
    pub column_left: Emu,
    /// The width of the text column.
    pub column_width: Emu,
    /// The left edge of the character before which the anchor stands.
    pub character: Emu,
    /// The top of the paragraph.
    pub paragraph_top: Emu,
    /// The top of the line of the anchor.
    pub line_top: Emu,
    /// The height of the line of the anchor.
    pub line_height: Emu,
}

/// An anchored drawing (`wp:anchor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchored {
    /// The size of the drawing.
    pub size: Size,
    /// The horizontal place (`wp:positionH`).
    pub horizontal: (HorizontalBase, Position),
    /// The vertical place (`wp:positionV`).
    pub vertical: (VerticalBase, Position),
    /// How text flows around the drawing.
    pub wrap: wrap::Wrap,
    /// The distances to the text.
    pub distances: Distances,
}

/// The start and the length of a base area in one direction.
type Area = (Emu, Emu);

impl Anchored {
    /// The box of the drawing on its page.
    ///
    /// A drawing with text around it stays on the page: Word moves it back when a side goes
    /// over an edge. A drawing in front of or behind the text can leave the page.
    #[must_use]
    pub fn place(&self, mode: CompatMode, page: &Page, anchor: &Anchor) -> Rect {
        let (base, position) = self.horizontal;
        let area = horizontal_area(base, page, anchor);
        let mut left = position.resolve(area, self.size.width, page.even);
        let (base, position) = self.vertical;
        let area = vertical_area(base, page, anchor);
        let mut top = position.resolve(area, self.size.height, page.even);
        if self.wrap.moves_text() {
            left = keep_inside(left, self.size.width, Emu::ZERO, page.size.width);
            if matches!(base, VerticalBase::Paragraph | VerticalBase::Line) {
                let (from, to) = if mode.keeps_drawings_in_body() {
                    (page.text.top, page.text.bottom)
                } else {
                    (Emu::ZERO, page.size.height)
                };
                top = keep_inside(top, self.size.height, from, to);
            }
        }
        Rect::new(left, top, self.size)
    }
}

/// The start of an object that is `length` long, moved so that it lies between `from` and `to`.
/// An object that is too long starts at `from`.
fn keep_inside(start: Emu, length: Emu, from: Emu, to: Emu) -> Emu {
    start.min(to - length.at_least_zero()).max(from)
}

impl Position {
    fn resolve(self, (start, length): Area, size: Emu, even: bool) -> Emu {
        let length = length.at_least_zero();
        let free = length - size.at_least_zero();
        match self {
            Self::Offset(offset) => start + offset,
            Self::Percent(share) => start + length.scale(share, 100_000),
            Self::Align(align) => match (align, even) {
                (Align::Start, _) | (Align::Inside, false) | (Align::Outside, true) => start,
                (Align::Center, _) => start + Emu(free.0 / 2),
                (Align::End, _) | (Align::Inside, true) | (Align::Outside, false) => start + free,
            },
        }
    }
}

fn horizontal_area(base: HorizontalBase, page: &Page, anchor: &Anchor) -> Area {
    let left_margin = (Emu::ZERO, page.text.left);
    let right_margin = (page.text.right, page.size.width - page.text.right);
    match (base, page.even) {
        (HorizontalBase::Page, _) => (Emu::ZERO, page.size.width),
        (HorizontalBase::Margin, _) => (page.text.left, page.text.width()),
        (HorizontalBase::Column, _) => (anchor.column_left, anchor.column_width),
        (HorizontalBase::Character, _) => (anchor.character, Emu::ZERO),
        (HorizontalBase::LeftMargin, _)
        | (HorizontalBase::InsideMargin, false)
        | (HorizontalBase::OutsideMargin, true) => left_margin,
        (HorizontalBase::RightMargin, _)
        | (HorizontalBase::InsideMargin, true)
        | (HorizontalBase::OutsideMargin, false) => right_margin,
    }
}

fn vertical_area(base: VerticalBase, page: &Page, anchor: &Anchor) -> Area {
    let top_margin = (Emu::ZERO, page.text.top);
    let bottom_margin = (page.text.bottom, page.size.height - page.text.bottom);
    match (base, page.even) {
        (VerticalBase::Page, _) => (Emu::ZERO, page.size.height),
        (VerticalBase::Margin, _) => (page.text.top, page.text.height()),
        (VerticalBase::Paragraph, _) => (anchor.paragraph_top, Emu::ZERO),
        (VerticalBase::Line, _) => (anchor.line_top, anchor.line_height),
        (VerticalBase::TopMargin, _)
        | (VerticalBase::InsideMargin, false)
        | (VerticalBase::OutsideMargin, true) => top_margin,
        (VerticalBase::BottomMargin, _)
        | (VerticalBase::InsideMargin, true)
        | (VerticalBase::OutsideMargin, false) => bottom_margin,
    }
}
