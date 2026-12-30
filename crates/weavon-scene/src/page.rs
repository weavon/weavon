//! Sections, page setup and document settings.

use std::num::NonZeroU16;

use weavon_ast::Text;

use crate::NonEmpty;
use crate::ids::{ParaFormatId, RunFormatId, StoryId};
use crate::sheet::SheetSection;
use crate::slide::SlideSection;
use crate::units::{Length, PositiveLength, SignedLength};

/// A section of a source document.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// The kind of the section and its properties.
    pub kind: SectionKind,
}

impl Section {
    /// A section of the given kind.
    pub fn new(kind: SectionKind) -> Self {
        Self { kind }
    }
}

/// The kind of a section.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum SectionKind {
    /// A section of a Word document (`w:sectPr`).
    Word {
        /// The properties.
        section: Box<WordSection>,
    },
    /// A slide of a presentation.
    Slide {
        /// The properties.
        slide: SlideSection,
    },
    /// A sheet of a workbook.
    Sheet {
        /// The properties.
        sheet: SheetSection,
    },
}

/// The properties of a Word section.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WordSection {
    /// The page size and margins.
    pub page: PageSetup,
    /// Where the section starts.
    pub start: SectionStart,
    /// The text columns.
    pub columns: ColumnLayout,
    /// The headers, resolved from the section before when absent.
    pub headers: HeaderSet,
    /// The footers, resolved from the section before when absent.
    pub footers: HeaderSet,
    /// The first page has its own header and footer (`w:titlePg`).
    pub title_page: bool,
    /// The page numbers.
    pub numbering: PageNumbering,
    /// The document grid (`w:docGrid`).
    pub line_grid: Option<LineGrid>,
    /// The vertical alignment of the text on the page (`w:vAlign`).
    pub vertical_align: VerticalAlign,
    /// Where the footnotes and endnotes of the section go.
    pub notes: NotePlacement,
    /// The direction of the lines (`w:textDirection`).
    pub writing_mode: WritingMode,
    /// True when the source section properties included an unmodeled element.
    pub has_unmodeled: bool,
}

/// The direction of the lines and of the characters in them.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WritingMode {
    /// Horizontal lines from top to bottom.
    #[default]
    Horizontal,
    /// Vertical lines from right to left, with upright East Asian characters
    /// (`tbRl`, `eaVert`).
    VerticalRl,
    /// Vertical lines from left to right, with upright East Asian characters
    /// (`mongolianVert`).
    VerticalLr,
    /// Horizontal lines, turned 90 degrees clockwise with each character
    /// (`vert`).
    TurnedRight,
    /// Horizontal lines, turned 90 degrees counterclockwise with each
    /// character (`btLr`, `vert270`).
    TurnedLeft,
    /// Upright characters below each other, in columns from left to right
    /// (`wordArtVert`).
    Stacked,
    /// Upright characters below each other, in columns from right to left
    /// (`wordArtVertRtl`).
    StackedRl,
}

/// The header or footer stories of a section.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeaderSet {
    /// The story of each page that has no other story.
    pub default: Option<StoryId>,
    /// The story of the first page.
    pub first: Option<StoryId>,
    /// The story of each even page.
    pub even: Option<StoryId>,
}

/// Where a section starts (`w:type`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SectionStart {
    /// On the same page.
    Continuous,
    /// On the next page.
    #[default]
    NextPage,
    /// On the next even page.
    EvenPage,
    /// On the next odd page.
    OddPage,
    /// In the next column.
    NextColumn,
}

/// The text columns of a section.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnLayout {
    /// The number and the widths of the columns.
    pub columns: Columns,
    /// A line between the columns (`w:sep`).
    pub separator: bool,
}

/// The columns of a section (`w:cols`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    /// Columns of equal width.
    Equal {
        /// The number of columns.
        count: NonZeroU16,
        /// The gap between two columns.
        gap: Length,
    },
    /// Columns of their own widths.
    Custom {
        /// The columns (`w:col`), in source order.
        columns: NonEmpty<Column>,
    },
}

impl Default for Columns {
    fn default() -> Self {
        Self::Equal {
            count: NonZeroU16::MIN,
            gap: Length::twips(720),
        }
    }
}

/// One column of [`Columns::Custom`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// The width of the text of the column.
    pub width: PositiveLength,
    /// The gap after the column.
    pub gap_after: Length,
}

impl Column {
    /// A column with its gap.
    pub fn new(width: PositiveLength, gap_after: Length) -> Self {
        Self { width, gap_after }
    }
}

/// The page numbers of a section (`w:pgNumType`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageNumbering {
    /// The first number, when the section restarts the count.
    pub start: Option<u32>,
    /// The number format, for example `decimal` or `lowerRoman`.
    pub format: Option<Text>,
}

/// The document grid of a section (`w:docGrid`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineGrid {
    /// The pitch of a line.
    pub line_pitch: Length,
    /// The pitch of a character, when the grid snaps characters.
    pub char_pitch: Option<Length>,
    /// How the characters follow `char_pitch`.
    pub char_snap: CharSnap,
}

/// How the characters follow the document grid (`w:docGrid/@w:type`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CharSnap {
    /// Each character gets the same added space (`linesAndChars`).
    #[default]
    Spread,
    /// Each character is in the centre of its grid cells (`snapToChars`).
    Cell,
}

/// The vertical alignment of the text on a page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VerticalAlign {
    /// At the top.
    #[default]
    Top,
    /// In the centre.
    Center,
    /// Spread over the page.
    Both,
    /// At the bottom.
    Bottom,
}

/// Where the notes of a section go.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NotePlacement {
    /// At the bottom of the page.
    #[default]
    PageBottom,
    /// Below the text.
    BeneathText,
    /// At the end of the section.
    SectionEnd,
    /// At the end of the document.
    DocumentEnd,
}

/// The page size, the margins and the orientation of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSetup {
    size: PageSize,
    margins: PageMargins,
    orientation: Orientation,
}

impl PageSetup {
    /// A page setup. It never fails, because each value is a source fact.
    pub fn new(size: PageSize, margins: PageMargins, orientation: Orientation) -> Self {
        Self {
            size,
            margins,
            orientation,
        }
    }

    /// The page size.
    pub fn size(&self) -> PageSize {
        self.size
    }

    /// The page margins (`w:pgMar`).
    pub fn margins(&self) -> &PageMargins {
        &self.margins
    }

    /// The `w:orient` value. The layout uses [`PageSetup::size`].
    pub fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// The body area by ECMA-376 17.6.11 and 17.15.1.50: the width less the
    /// left and right margins and a side gutter, and the height less the
    /// absolute top and bottom margins and a top gutter. `Degenerate` when a
    /// side is not above zero.
    pub fn body(&self) -> BodyArea {
        let m = &self.margins;
        let (side_gutter, top_gutter) = match m.gutter_edge {
            GutterEdge::Top => (Length::ZERO, m.gutter),
            _ => (m.gutter, Length::ZERO),
        };
        let width = self
            .size
            .width
            .get()
            .checked_sub(m.left)
            .and_then(|w| w.checked_sub(m.right))
            .and_then(|w| w.checked_sub(side_gutter))
            .and_then(PositiveLength::new);
        let height = self
            .size
            .height
            .get()
            .checked_sub(m.top.abs())
            .and_then(|h| h.checked_sub(m.bottom.abs()))
            .and_then(|h| h.checked_sub(top_gutter))
            .and_then(PositiveLength::new);
        match (width, height) {
            (Some(width), Some(height)) => BodyArea::Fits { width, height },
            _ => BodyArea::Degenerate,
        }
    }
}

impl Default for PageSetup {
    /// US Letter with one-inch margins, the page of a new Word document.
    fn default() -> Self {
        let side = |twips| PositiveLength::new(Length::twips(twips)).unwrap_or(PositiveLength::MIN);
        Self {
            size: PageSize {
                width: side(12_240),
                height: side(15_840),
            },
            margins: PageMargins::default(),
            orientation: Orientation::Portrait,
        }
    }
}

/// The body area of a page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyArea {
    /// The margins leave an area.
    Fits {
        /// The page width minus the left margin, the right margin and a side gutter.
        width: PositiveLength,
        /// The page height minus the top margin, the bottom margin and a top gutter.
        height: PositiveLength,
    },
    /// The margins leave no area. The layout crate uses the margins of a new
    /// Word document, with the warning `scene-page-margins`.
    Degenerate,
}

/// The size of a page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSize {
    /// The width of the page.
    pub width: PositiveLength,
    /// The height of the page.
    pub height: PositiveLength,
}

impl PageSize {
    /// A size from its two sides.
    pub fn new(width: PositiveLength, height: PositiveLength) -> Self {
        Self { width, height }
    }
}

/// The margins of a page (`w:pgMar`). The top and bottom margins can be
/// negative: the text then may overlap the header or the footer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageMargins {
    /// The top margin.
    pub top: SignedLength,
    /// The bottom margin.
    pub bottom: SignedLength,
    /// The left margin.
    pub left: Length,
    /// The right margin.
    pub right: Length,
    /// The distance from the top edge to the header.
    pub header: Length,
    /// The distance from the bottom edge to the footer.
    pub footer: Length,
    /// The added margin for binding, at `gutter_edge`.
    pub gutter: Length,
    /// The edge that holds the gutter.
    pub gutter_edge: GutterEdge,
}

impl Default for PageMargins {
    /// One-inch margins, the margins of a new Word document.
    fn default() -> Self {
        Self {
            top: SignedLength::twips(1440),
            bottom: SignedLength::twips(1440),
            left: Length::twips(1440),
            right: Length::twips(1440),
            header: Length::twips(720),
            footer: Length::twips(720),
            gutter: Length::ZERO,
            gutter_edge: GutterEdge::Left,
        }
    }
}

/// The edge that holds the gutter. The reader resolves it from
/// `w:gutterAtTop`, `w:rtlGutter` and `w:mirrorMargins` of `settings.xml`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GutterEdge {
    /// The left edge.
    #[default]
    Left,
    /// The right edge.
    Right,
    /// The top edge.
    Top,
}

/// The `w:orient` value of a page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Orientation {
    /// `portrait`.
    #[default]
    Portrait,
    /// `landscape`.
    Landscape,
}

/// The settings of a document.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DocSettings {
    /// The Word compatibility mode, when known.
    pub compatibility_mode: Option<u32>,
    /// Ignore external leading in the font.
    pub no_leading: bool,
    /// Add paragraph spacing on both sides of a boundary.
    pub no_html_spacing: bool,
    /// The reader mode of tracked changes: which runs are in the tree.
    pub track_changes: TrackChanges,
    /// Even pages have their own headers (`w:evenAndOddHeaders`).
    pub even_and_odd_headers: bool,
    /// The margins mirror on facing pages (`w:mirrorMargins`).
    pub mirror_margins: bool,
    /// The distance of the default tab stops (`w:defaultTabStop`).
    pub default_tab: Length,
    /// The settings of footnotes (`w:footnotePr`).
    pub footnotes: NoteSettings,
    /// The settings of endnotes (`w:endnotePr`).
    pub endnotes: NoteSettings,
}

/// The reader mode of tracked changes (`--track-changes`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrackChanges {
    /// Inserts are in the tree, deletes are not.
    #[default]
    Accept,
    /// Deletes are in the tree, inserts are not.
    Reject,
    /// Both are in the tree, with their marks.
    All,
}

/// The settings of footnotes or endnotes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteSettings {
    /// The number format, for example `decimal`.
    pub format: Option<Text>,
    /// The first number.
    pub start: Option<u32>,
}

/// The format of a paragraph and of a run that has no style
/// (`w:docDefaults`, or the Word built-in values when absent).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocDefaults {
    /// The paragraph format.
    pub para: ParaFormatId,
    /// The run format of a run that has no style.
    pub run: RunFormatId,
}

impl DocDefaults {
    /// The defaults of a paragraph format and a run format.
    pub fn new(para: ParaFormatId, run: RunFormatId) -> Self {
        Self { para, run }
    }
}
