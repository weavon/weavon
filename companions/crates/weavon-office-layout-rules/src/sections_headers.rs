//! Sections: page areas, text columns, headers and footers, page borders, page numbers and
//! section breaks (`w:sectPr`).

use crate::numbers::NumberFormat;
use crate::units::Twips;

/// The size and the margins of the pages of a section (`w:pgSz` and `w:pgMar`).
///
/// `w:orient` changes nothing in the layout: the size of a landscape page is already turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageSetup {
    /// The width of the page.
    pub width: Twips,
    /// The height of the page.
    pub height: Twips,
    /// The left margin. The inner margin when the margins are mirrored.
    pub left: Twips,
    /// The right margin. The outer margin when the margins are mirrored.
    pub right: Twips,
    /// The top margin. A negative margin holds its place when the header is taller.
    pub top: Twips,
    /// The bottom margin. A negative margin holds its place when the footer is taller.
    pub bottom: Twips,
    /// The distance from the top of the page to the header.
    pub header: Twips,
    /// The distance from the footer to the bottom of the page.
    pub footer: Twips,
    /// The room for the binding, which comes on top of a margin.
    pub gutter: Twips,
    /// The page side that has the gutter.
    pub gutter_side: GutterSide,
    /// Whether the left and the right margin change sides on even pages (`w:mirrorMargins`).
    pub mirrored: bool,
}

impl Default for PageSetup {
    /// A letter page with margins of one inch, which is what Word takes for absent values.
    fn default() -> Self {
        Self {
            width: Twips(12_240),
            height: Twips(15_840),
            left: Twips(1440),
            right: Twips(1440),
            top: Twips(1440),
            bottom: Twips(1440),
            header: Twips(720),
            footer: Twips(720),
            gutter: Twips::ZERO,
            gutter_side: GutterSide::Left,
            mirrored: false,
        }
    }
}

/// The page side that has the gutter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GutterSide {
    /// The left side, or the inner side when the margins are mirrored.
    #[default]
    Left,
    /// The right side (`w:rtlGutter`).
    Right,
    /// The top (`w:gutterAtTop`).
    Top,
}

/// An area on a page, from its top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageArea {
    /// The left edge.
    pub left: Twips,
    /// The top edge.
    pub top: Twips,
    /// The right edge.
    pub right: Twips,
    /// The bottom edge.
    pub bottom: Twips,
}

impl PageArea {
    /// The width of the area.
    #[must_use]
    pub fn width(&self) -> Twips {
        (self.right - self.left).at_least_zero()
    }

    /// The height of the area.
    #[must_use]
    pub fn height(&self) -> Twips {
        (self.bottom - self.top).at_least_zero()
    }
}

impl PageSetup {
    /// The area between the margins of a page.
    #[must_use]
    pub fn margins(&self, even_page: bool) -> PageArea {
        let gutter = self.gutter.at_least_zero();
        let swapped = self.mirrored && even_page;
        let (mut left, mut right) = if swapped {
            (self.right, self.left)
        } else {
            (self.left, self.right)
        };
        left = left.at_least_zero();
        right = right.at_least_zero();
        let mut top = Twips(self.top.0.saturating_abs());
        match (self.gutter_side, swapped) {
            (GutterSide::Top, _) => top += gutter,
            (GutterSide::Left, false) | (GutterSide::Right, true) => left += gutter,
            (GutterSide::Left, true) | (GutterSide::Right, false) => right += gutter,
        }
        PageArea {
            left,
            top,
            right: self.width - right,
            bottom: self.height - Twips(self.bottom.0.saturating_abs()),
        }
    }

    /// The area for the body text of a page whose header and footer are `header` and `footer`
    /// tall. A header or a footer that is taller than its margin pushes the text away.
    #[must_use]
    pub fn body(&self, even_page: bool, header: Twips, footer: Twips) -> PageArea {
        let mut area = self.margins(even_page);
        if self.top >= Twips::ZERO && header > Twips::ZERO {
            area.top = area.top.max(self.header.at_least_zero() + header);
        }
        if self.bottom >= Twips::ZERO && footer > Twips::ZERO {
            area.bottom = area.bottom.min(self.footer_top(footer));
        }
        area
    }

    /// The top of a footer that is `footer` tall. The footer ends at its distance from the
    /// bottom of the page.
    #[must_use]
    pub fn footer_top(&self, footer: Twips) -> Twips {
        self.height - self.footer.at_least_zero() - footer.at_least_zero()
    }
}

/// The text columns of a section (`w:cols`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columns<'a> {
    /// Columns of one width (`w:num` and `w:space`).
    Equal {
        /// The number of columns. Zero counts as one.
        count: usize,
        /// The distance between two columns.
        space: Twips,
    },
    /// Columns with their own widths (`w:equalWidth="0"` with `w:col` elements).
    Own(&'a [ColumnSpec]),
}

impl Default for Columns<'_> {
    fn default() -> Self {
        Self::Equal {
            count: 1,
            space: Twips(720),
        }
    }
}

/// One column with its own width (`w:col`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnSpec {
    /// The width.
    pub width: Twips,
    /// The distance to the next column.
    pub space: Twips,
}

/// The place of a text column, from the left edge of the text area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Column {
    /// The left edge.
    pub left: Twips,
    /// The width.
    pub width: Twips,
}

impl Columns<'_> {
    /// The number of columns.
    #[must_use]
    pub fn count(&self) -> usize {
        match self {
            Self::Equal { count, .. } => (*count).max(1),
            Self::Own(columns) => columns.len(),
        }
    }

    /// The column at `index` in reading order, in a text area of `width` twips. A right-to-left
    /// section (`w:bidi`) has its first column at the right. `None` past the last column.
    #[must_use]
    pub fn column(&self, index: usize, width: Twips, right_to_left: bool) -> Option<Column> {
        let width = width.at_least_zero();
        let column = match self {
            Self::Equal { space, .. } => {
                let count = i64::try_from(self.count()).ok()?;
                let index = i64::try_from(index).ok().filter(|index| *index < count)?;
                let gaps = count - 1;
                let spacing = space.0.max(0).min(width.0 / gaps.max(1));
                let text = width - Twips(spacing * gaps);
                let start = text.scale(index, count);
                Column {
                    left: start + Twips(spacing * index),
                    width: text.scale(index + 1, count) - start,
                }
            }
            Self::Own(columns) => Column {
                left: columns
                    .iter()
                    .take(index)
                    .map(|c| c.width.at_least_zero() + c.space.at_least_zero())
                    .sum(),
                width: columns.get(index)?.width.at_least_zero(),
            },
        };
        Some(if right_to_left {
            Column {
                left: width - column.left - column.width,
                ..column
            }
        } else {
            column
        })
    }
}

/// The three kinds of headers and footers (`w:headerReference w:type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HeaderKind {
    /// The header of the first page of a section with `w:titlePg`.
    First,
    /// The header of the even pages when the document has `w:evenAndOddHeaders`.
    Even,
    /// The header of all other pages.
    #[default]
    Default,
}

/// The kind of header and footer of a page. `first_page` tells whether the page is the first
/// one of its section, and `number` is the page number that `PAGE` shows.
#[must_use]
pub fn header_kind(
    title_page: bool,
    even_and_odd: bool,
    first_page: bool,
    number: i64,
) -> HeaderKind {
    if title_page && first_page {
        HeaderKind::First
    } else if even_and_odd && number % 2 == 0 {
        HeaderKind::Even
    } else {
        HeaderKind::Default
    }
}

/// The headers, or the footers, that one section has itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderSet<T> {
    /// The header of the first page.
    pub first: Option<T>,
    /// The header of the even pages.
    pub even: Option<T>,
    /// The header of the other pages.
    pub default: Option<T>,
}

impl<T: Copy> HeaderSet<T> {
    fn get(&self, kind: HeaderKind) -> Option<T> {
        match kind {
            HeaderKind::First => self.first,
            HeaderKind::Even => self.even,
            HeaderKind::Default => self.default,
        }
    }
}

/// The header of `kind` in the section at `section`. A section without one takes it from the
/// nearest section before it. `None` is an empty header: Word does not use another kind.
#[must_use]
pub fn resolve_header<T: Copy>(
    sections: &[HeaderSet<T>],
    section: usize,
    kind: HeaderKind,
) -> Option<T> {
    sections
        .iter()
        .take(section.saturating_add(1))
        .rev()
        .find_map(|set| set.get(kind))
}

/// Where a section starts (`w:type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionStart {
    /// On a new page. This is the rule when `w:type` is absent.
    #[default]
    NextPage,
    /// Below the section before it, on the same page.
    Continuous,
    /// On the next page with an even number.
    EvenPage,
    /// On the next page with an odd number.
    OddPage,
    /// In the next column.
    NextColumn,
}

/// The first page of a section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionPage {
    /// The number of the page.
    pub number: i64,
    /// Whether an empty page without header and footer comes before it.
    pub blank_before: bool,
    /// Whether the section goes on with the page of the section before it.
    pub same_page: bool,
}

/// The first page of a section that starts after the page `last`. `restart` is the first page
/// number that the section sets (`w:pgNumType w:start`), and `same_size` tells whether its
/// pages have the size of the page before.
///
/// A continuous section with another page size starts on a new page. A section on an even or an
/// odd page skips a number when the next page has the wrong side, and Word leaves the page
/// between them empty.
#[must_use]
pub fn section_page(
    start: SectionStart,
    last: i64,
    restart: Option<i64>,
    same_size: bool,
) -> SectionPage {
    section_page_with_facing_pages(start, last, restart, same_size, false)
}

/// Like [`section_page`], with separate odd and even headers or mirrored margins.
#[must_use]
pub fn section_page_with_facing_pages(
    start: SectionStart,
    last: i64,
    restart: Option<i64>,
    same_size: bool,
    facing: bool,
) -> SectionPage {
    let same_page =
        same_size && matches!(start, SectionStart::Continuous | SectionStart::NextColumn);
    if same_page {
        return SectionPage {
            number: last,
            blank_before: false,
            same_page,
        };
    }
    let next = last.saturating_add(1);
    let wrong = |number: i64| match start {
        SectionStart::EvenPage => number % 2 != 0,
        SectionStart::OddPage => number % 2 == 0,
        _ => false,
    };
    let number = match restart {
        Some(number) => number,
        None if wrong(next) => next.saturating_add(1),
        None => next,
    };
    SectionPage {
        number,
        blank_before: match restart {
            Some(number) => {
                (facing || matches!(start, SectionStart::EvenPage | SectionStart::OddPage))
                    && next.rem_euclid(2) != number.rem_euclid(2)
            }
            None => wrong(next),
        },
        same_page,
    }
}

/// The page number of a page as `PAGE` shows it.
#[must_use]
pub fn page_label(number: i64, format: NumberFormat) -> String {
    format.format(number)
}

/// One line of a page border.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageBorder {
    /// The width of the line in eighths of a point (`w:sz`).
    pub width: i64,
    /// The distance to the text or to the edge of the page in points (`w:space`).
    pub space: i64,
}

/// What the distances of page borders are measured from (`w:pgBorders w:offsetFrom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderOffset {
    /// The text area. This is the rule when `w:offsetFrom` is absent.
    #[default]
    Text,
    /// The edges of the page.
    Page,
}

/// The borders of a page (`w:pgBorders`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageBorders {
    /// What the distances are measured from.
    pub offset: BorderOffset,
    /// The left line.
    pub left: Option<PageBorder>,
    /// The top line.
    pub top: Option<PageBorder>,
    /// The right line.
    pub right: Option<PageBorder>,
    /// The bottom line.
    pub bottom: Option<PageBorder>,
}

impl PageBorders {
    /// The outer edges of the lines on a page of `width` by `height`, whose body text is in
    /// `text`. A side without a line keeps the edge of the text or of the page.
    #[must_use]
    pub fn outer_edges(&self, width: Twips, height: Twips, text: PageArea) -> PageArea {
        let space = |line: Option<PageBorder>| {
            Twips(line.unwrap_or_default().space.max(0).saturating_mul(20))
        };
        let whole =
            |line: Option<PageBorder>| space(line) + Twips::border(line.unwrap_or_default().width);
        match self.offset {
            BorderOffset::Page => PageArea {
                left: space(self.left),
                top: space(self.top),
                right: width - space(self.right),
                bottom: height - space(self.bottom),
            },
            BorderOffset::Text => PageArea {
                left: text.left - whole(self.left),
                top: text.top - whole(self.top),
                right: text.right + whole(self.right),
                bottom: text.bottom + whole(self.bottom),
            },
        }
    }
}
