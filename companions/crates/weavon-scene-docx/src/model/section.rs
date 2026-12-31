//! Sections: the page, the columns, the headers and the page numbers.

use super::Block;
use super::list::NumberFormat;
use super::props::Align;
use super::table::VerticalAlign;
use crate::units::{SignedTwips, Twips};

/// A part of the document with its own page setup.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Section {
    /// The page setup.
    pub props: SectionProps,
    /// The content.
    pub blocks: Vec<Block>,
}

/// The page setup of a section (`w:sectPr`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SectionProps {
    /// The page size.
    pub page: PageSize,
    /// The margins.
    pub margins: Margins,
    /// Where the section starts.
    pub start: SectionStart,
    /// The text columns.
    pub columns: Columns,
    /// The page headers.
    pub headers: HeaderSet,
    /// The page footers.
    pub footers: HeaderSet,
    /// The first page has its own header and footer (`w:titlePg`). A section with
    /// [`HeaderSet::first`] always has them.
    pub title_page: bool,
    /// The page numbers.
    pub page_numbers: PageNumbers,
    /// The place of the text between the top and the bottom margin.
    pub vertical_align: VerticalAlign,
    /// The document grid, which East Asian text follows.
    pub grid: Option<LineGrid>,
}

pub(crate) const MAX_TEXT_COLUMNS: u16 = 45;

impl SectionProps {
    /// The width of the text between the margins, or of the narrowest column.
    pub fn text_width(&self) -> Twips {
        let margins = self.margins.on(self.page);
        let used = margins.left.get() + margins.right.get() + margins.side_gutter().get();
        let text = self.page.width.get().saturating_sub(used).max(1);
        match &self.columns.layout {
            ColumnLayout::Equal { count, gap } => {
                let count = u32::from((*count).clamp(1, MAX_TEXT_COLUMNS));
                let gaps = gap.get().saturating_mul(count - 1);
                Twips::new((text.saturating_sub(gaps) / count).max(1))
            }
            ColumnLayout::Widths(columns) => columns
                .iter()
                .take(usize::from(MAX_TEXT_COLUMNS))
                .map(|column| column.width.max(Twips::new(1)))
                .min()
                .unwrap_or(Twips::new(text)),
        }
    }
}

/// The size of a page, from 1/10 inch to 22 inches on each side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageSize {
    width: Twips,
    height: Twips,
}

impl PageSize {
    /// US Letter, 8.5 by 11 inches.
    pub const LETTER: Self = Self::new(12_240, 15_840);
    /// ISO A4, 210 by 297 millimetres.
    pub const A4: Self = Self::new(11_906, 16_838);

    /// A page size in twips. A side that Word does not accept becomes the nearest
    /// one that it does.
    pub const fn new(width: u32, height: u32) -> Self {
        const fn side(twips: u32) -> Twips {
            Twips::new(if twips < 144 { 144 } else { twips })
        }
        Self {
            width: side(width),
            height: side(height),
        }
    }

    /// The width.
    pub const fn width(self) -> Twips {
        self.width
    }

    /// The height.
    pub const fn height(self) -> Twips {
        self.height
    }

    /// Whether the page is wider than it is high.
    pub const fn is_landscape(self) -> bool {
        self.width.get() > self.height.get()
    }

    /// The page after a turn of 90 degrees.
    #[must_use]
    pub const fn turned(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
        }
    }
}

impl Default for PageSize {
    /// US Letter, the page of a new Word document.
    fn default() -> Self {
        Self::LETTER
    }
}

/// The margins of a page (`w:pgMar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Margins {
    /// Above the text. A negative margin keeps the text in its place when the
    /// header is high.
    pub top: SignedTwips,
    /// At the right side.
    pub right: Twips,
    /// Below the text. It can be negative, like `top`.
    pub bottom: SignedTwips,
    /// At the left side.
    pub left: Twips,
    /// From the top of the page to the header.
    pub header: Twips,
    /// From the bottom of the page to the footer.
    pub footer: Twips,
    /// The added margin for the binding.
    pub gutter: Twips,
    /// The gutter is at the top, not at the side.
    pub gutter_at_top: bool,
}

impl Margins {
    /// The same margin on each side, with the header and footer in the middle of
    /// it.
    pub const fn all(margin: Twips) -> Self {
        let half = Twips::new(margin.get() / 2);
        let side = SignedTwips::new(margin.get().cast_signed());
        Self {
            top: side,
            right: margin,
            bottom: side,
            left: margin,
            header: half,
            footer: half,
            gutter: Twips::MIN,
            gutter_at_top: false,
        }
    }

    const fn side_gutter(&self) -> Twips {
        if self.gutter_at_top {
            Twips::MIN
        } else {
            self.gutter
        }
    }

    /// The margins, when they leave a place for text on `page`. If they do not,
    /// the sides that have no place get at most a quarter of the page.
    #[must_use]
    pub fn on(&self, page: PageSize) -> Self {
        let mut out = *self;
        let quarter = |side: Twips| Twips::new((side.get() / 4).min(1440));
        let side = self.left.get() + self.right.get() + self.side_gutter().get();
        if side >= page.width.get() {
            out.left = quarter(page.width);
            out.right = quarter(page.width);
            if !self.gutter_at_top {
                out.gutter = Twips::MIN;
            }
        }
        let top_gutter = self.gutter.get() - self.side_gutter().get();
        let up = self.top.get().unsigned_abs() + self.bottom.get().unsigned_abs() + top_gutter;
        if up >= page.height.get() {
            let margin = SignedTwips::new(quarter(page.height).get().cast_signed());
            out.top = margin;
            out.bottom = margin;
            if self.gutter_at_top {
                out.gutter = Twips::MIN;
            }
        }
        out
    }
}

impl Default for Margins {
    /// One inch on each side, the margins of a new Word document.
    fn default() -> Self {
        Self::all(Twips::new(1440))
    }
}

/// Where a section starts (`w:type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SectionStart {
    /// On the next page.
    #[default]
    NextPage,
    /// On the same page.
    Continuous,
    /// On the next even page.
    EvenPage,
    /// On the next odd page.
    OddPage,
    /// In the next column.
    NextColumn,
}

/// The text columns of a section (`w:cols`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Columns {
    /// The number and the widths.
    pub layout: ColumnLayout,
    /// A line between the columns.
    pub separator: bool,
}

/// The number and the widths of the text columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnLayout {
    /// Columns of equal width. 0 counts as 1, and Word has at most 45.
    Equal {
        /// The number of columns.
        count: u16,
        /// The space between two columns.
        gap: Twips,
    },
    /// Columns of their own widths.
    Widths(Vec<Column>),
}

/// A text column of its own width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// The width of the text.
    pub width: Twips,
    /// The space after the column.
    pub gap: Twips,
}

impl Default for ColumnLayout {
    /// One column.
    fn default() -> Self {
        Self::Equal {
            count: 1,
            gap: Twips::new(720),
        }
    }
}

/// The headers or the footers of a section. `None` takes the one of the section
/// before, as Word does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeaderSet {
    /// On each page that has no other one.
    pub default: Option<Vec<Block>>,
    /// On the first page.
    pub first: Option<Vec<Block>>,
    /// On each even page.
    pub even: Option<Vec<Block>>,
}

impl HeaderSet {
    pub(crate) fn each(&self) -> [(&'static str, Option<&Vec<Block>>); 3] {
        [
            ("default", self.default.as_ref()),
            ("first", self.first.as_ref()),
            ("even", self.even.as_ref()),
        ]
    }

    pub(crate) fn each_mut(&mut self) -> [Option<&mut Vec<Block>>; 3] {
        [
            self.default.as_mut(),
            self.first.as_mut(),
            self.even.as_mut(),
        ]
    }
}

/// The page numbers of a section (`w:pgNumType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageNumbers {
    /// The number of the first page. `None` continues the count.
    pub start: Option<u32>,
    /// The kind of number.
    pub format: Option<NumberFormat>,
}

/// The document grid (`w:docGrid`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineGrid {
    /// What follows the grid.
    pub kind: GridKind,
    /// The height of a line.
    pub line_pitch: Twips,
    /// The added width of a character, in 4096ths of a point.
    pub char_space: i32,
}

/// What follows the document grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridKind {
    /// Nothing. Word keeps the values and does not use them.
    #[default]
    None,
    /// The lines.
    Lines,
    /// The lines and the characters.
    LinesAndChars,
    /// The lines, and the centre of each character.
    SnapToChars,
}

/// The settings of the document (`word/settings.xml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSettings {
    /// The layout rules of a version of Word.
    pub layout_rules: LayoutRules,
    /// The left and right margins change places on facing pages.
    pub mirror_margins: bool,
    /// Even pages have their own headers. A document with [`HeaderSet::even`]
    /// always has them.
    pub even_and_odd_headers: bool,
    /// The distance between the default tab stops.
    pub default_tab: Twips,
    /// Word hyphenates the text.
    pub hyphenate: bool,
}

impl Default for DocSettings {
    fn default() -> Self {
        Self {
            layout_rules: LayoutRules::Word2013,
            mirror_margins: false,
            even_and_odd_headers: false,
            default_tab: Twips::new(720),
            hyphenate: false,
        }
    }
}

/// The version of Word whose layout rules the document has
/// (`compatibilityMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutRules {
    /// Word 2007.
    Word2007,
    /// Word 2010.
    Word2010,
    /// Word 2013 and each later version. Word then shows no "Compatibility
    /// Mode" in the title of the window.
    #[default]
    Word2013,
}

impl LayoutRules {
    pub(crate) const fn number(self) -> u8 {
        match self {
            Self::Word2007 => 12,
            Self::Word2010 => 14,
            Self::Word2013 => 15,
        }
    }
}

pub(crate) const fn is_block_align(align: Align) -> bool {
    matches!(align, Align::Start | Align::Center | Align::End)
}
