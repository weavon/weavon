//! The grid, the cells, the cell styles and the print setup of a sheet.

use std::collections::BTreeMap;
use std::num::NonZeroU16;

use weavon_ast::SortCold as _;
use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;

use crate::NonEmpty;
use crate::ids::{DrawingId, RunFormatId, SheetStyleId};
use crate::page::{HeaderSet, Orientation, PageMargins, PageSetup};
use crate::para::{Border, Direction};
use crate::shape::{Fill, Paint};
use crate::table::RowHeight;
use crate::units::{Fraction, Length, Scale, SignedLength};

/// An index of a row or a column of a sheet, from 0.
pub trait GridIndex: Copy + Ord {
    /// `None` after the last row or column of a sheet.
    fn new(index: u32) -> Option<Self>;

    /// The index.
    fn get(self) -> u32;
}

macro_rules! grid_index {
    ($(#[$doc:meta])* $name:ident, $count:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        pub struct $name(u32);

        impl GridIndex for $name {
            fn new(index: u32) -> Option<Self> {
                (index < $count).then_some(Self(index))
            }

            fn get(self) -> u32 {
                self.0
            }
        }
    };
}

grid_index!(
    /// A row of a sheet. A sheet has 1,048,576 rows.
    RowIx,
    1_048_576
);
grid_index!(
    /// A column of a sheet. A sheet has 16,384 columns.
    ColIx,
    16_384
);

/// The place of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CellPos {
    /// The row.
    pub row: RowIx,
    /// The column.
    pub col: ColIx,
}

impl CellPos {
    /// The place at a row and a column.
    pub fn new(row: RowIx, col: ColIx) -> Self {
        Self { row, col }
    }
}

/// One or more rows or columns side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span<I> {
    first: I,
    last: I,
}

impl<I: GridIndex> Span<I> {
    /// The span between two indexes, in any order. It contains both.
    pub fn new(a: I, b: I) -> Self {
        Self {
            first: a.min(b),
            last: a.max(b),
        }
    }

    /// The first index.
    pub fn first(&self) -> I {
        self.first
    }

    /// The last index.
    pub fn last(&self) -> I {
        self.last
    }

    /// The span contains `index`.
    pub fn contains(&self, index: I) -> bool {
        self.first <= index && index <= self.last
    }
}

/// A rectangle of cells.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellRange {
    /// The rows.
    pub rows: Span<RowIx>,
    /// The columns.
    pub cols: Span<ColIx>,
}

impl CellRange {
    /// The range between two opposite corners, in any order.
    pub fn new(a: CellPos, b: CellPos) -> Self {
        Self {
            rows: Span::new(a.row, b.row),
            cols: Span::new(a.col, b.col),
        }
    }

    /// The first cell of the first row.
    pub fn first(&self) -> CellPos {
        CellPos::new(self.rows.first, self.cols.first)
    }

    /// The range contains the cell at `pos`.
    pub fn contains(&self, pos: CellPos) -> bool {
        self.rows.contains(pos.row) && self.cols.contains(pos.col)
    }

    fn is_one_cell(&self) -> bool {
        self.rows.first == self.rows.last && self.cols.first == self.cols.last
    }
}

/// The properties of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SheetSection {
    /// The sheet name.
    pub name: Text,
    /// The page setup and the print options.
    pub page: Box<SheetPage>,
    /// The ranges to print, each from a new page. An empty list prints each
    /// used cell.
    pub print_areas: Vec<CellRange>,
    /// The rows at the top of each page.
    pub title_rows: Option<Span<RowIx>>,
    /// The columns at the start of each page.
    pub title_cols: Option<Span<ColIx>>,
    /// The manual page breaks between rows.
    pub row_breaks: Breaks<RowIx>,
    /// The manual page breaks between columns.
    pub col_breaks: Breaks<ColIx>,
    /// The width of a column that is not in `columns`.
    pub default_width: ColumnWidth,
    /// The height of a row that is not in `rows`.
    pub default_height: RowHeight,
    /// The widths and the styles of columns.
    pub columns: Bands<ColIx, ColumnWidth>,
    /// The heights and the styles of rows.
    pub rows: Bands<RowIx, RowHeight>,
    /// The cells and the merged ranges.
    pub grid: SheetGrid,
    /// The drawings, from the bottom to the top. The rules of
    /// [`crate::SlideSection::shapes`] apply.
    pub drawings: Vec<DrawingId>,
    /// The first column is at the right side.
    pub right_to_left: bool,
    /// The sheet is hidden.
    pub hidden: bool,
}

/// The page setup and the print options of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPage {
    /// The page size, the margins and the orientation.
    pub setup: PageSetup,
    /// The scale of the sheet on the page.
    pub scaling: SheetScaling,
    /// The order of the pages when the sheet is wider than one page.
    pub order: PageOrder,
    /// The sheet is in the centre from left to right.
    pub center_h: bool,
    /// The sheet is in the centre from top to bottom.
    pub center_v: bool,
    /// The lines between the cells print.
    pub gridlines: bool,
    /// The row numbers and the column letters print.
    pub headings: bool,
    /// Each colour prints as black or white.
    pub black_and_white: bool,
    /// The number of the first page, when it is not 1.
    pub first_page: Option<u32>,
    /// The headers.
    pub headers: SheetHeaders,
    /// The footers.
    pub footers: SheetHeaders,
    /// The headers and footers do not follow the scale of the sheet
    /// (`scaleWithDoc="0"`).
    pub fixed_headers: bool,
}

impl Default for SheetPage {
    /// US Letter with the margins of a new Excel workbook.
    fn default() -> Self {
        let margins = PageMargins {
            top: SignedLength::twips(1080),
            bottom: SignedLength::twips(1080),
            left: Length::twips(1008),
            right: Length::twips(1008),
            header: Length::twips(432),
            footer: Length::twips(432),
            ..PageMargins::default()
        };
        Self {
            setup: PageSetup::new(PageSetup::default().size(), margins, Orientation::Portrait),
            scaling: SheetScaling::default(),
            order: PageOrder::default(),
            center_h: false,
            center_v: false,
            gridlines: false,
            headings: false,
            black_and_white: false,
            first_page: None,
            headers: SheetHeaders::default(),
            footers: SheetHeaders::default(),
            fixed_headers: false,
        }
    }
}

/// The scale of a sheet on the page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SheetScaling {
    /// A fixed scale.
    Scale {
        /// The scale.
        scale: Scale,
    },
    /// The largest scale, up to full size, that fits the sheet on a number of
    /// pages.
    Fit {
        /// The number of pages side by side, or `None` for any number.
        width: Option<NonZeroU16>,
        /// The number of pages below each other, or `None` for any number.
        height: Option<NonZeroU16>,
    },
}

impl Default for SheetScaling {
    fn default() -> Self {
        Self::Scale { scale: Scale::FULL }
    }
}

/// The order of the pages of a sheet (`ST_PageOrder`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PageOrder {
    /// Down first.
    #[default]
    DownThenOver,
    /// To the next columns first.
    OverThenDown,
}

/// The headers or footers of a sheet. The three parts can overlap.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SheetHeaders {
    /// The left part (`&L`).
    pub left: HeaderSet,
    /// The centre part (`&C`).
    pub center: HeaderSet,
    /// The right part (`&R`).
    pub right: HeaderSet,
}

/// The manual page breaks of a sheet, sorted. A page starts at each index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breaks<I>(Vec<I>);

impl<I> Default for Breaks<I> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<I: GridIndex> Breaks<I> {
    /// Sorts the breaks, and drops a break before the first index and each
    /// second break at one index.
    pub fn from_source(mut starts: Vec<I>) -> Self {
        starts.retain(|start| start.get() > 0);
        starts.sort_cold();
        starts.dedup();
        Self(starts)
    }

    /// The first row or column of each new page.
    pub fn get(&self) -> &[I] {
        &self.0
    }
}

/// The width of a column.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColumnWidth {
    /// The default width of the sheet, or of a new Excel workbook.
    #[default]
    Default,
    /// Characters (`col/@width`).
    Chars {
        /// The width.
        width: DigitWidths,
    },
    /// A length.
    Abs {
        /// The width.
        length: Length,
    },
}

/// A width in 256ths of the widest digit of the default font. The default font
/// is the font of [`crate::SceneDoc::defaults`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DigitWidths(u32);

impl DigitWidths {
    /// A width in 256ths.
    pub const fn new(n: u32) -> Self {
        Self(n)
    }

    /// The width in 256ths.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Rows or columns side by side with one size and one style.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band<I, S> {
    /// The rows or the columns.
    pub span: Span<I>,
    /// The size.
    pub size: S,
    /// The rows or the columns are hidden.
    pub hidden: bool,
    /// The style of a cell that is not in the sheet.
    pub style: Option<SheetStyleId>,
}

impl<I, S> Band<I, S> {
    /// A band with no style.
    pub fn new(span: Span<I>, size: S) -> Self {
        Self {
            span,
            size,
            hidden: false,
            style: None,
        }
    }
}

/// The bands of a sheet, sorted. No two bands contain one index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bands<I, S>(Vec<Band<I, S>>);

impl<I, S> Default for Bands<I, S> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<I: GridIndex, S> Bands<I, S> {
    /// Sorts the bands by their first index. When two bands overlap, the band
    /// that starts first keeps the indexes. Of two bands that start at one
    /// index, the first one in the source keeps them.
    pub fn from_source(mut bands: Vec<Band<I, S>>) -> Self {
        bands.sort_cold_by_key(|band| band.span.first);
        let mut free = I::new(0);
        bands.retain_mut(|band| {
            let Some(from) = free.map(|free| free.max(band.span.first)) else {
                return false;
            };
            if from > band.span.last {
                return false;
            }
            band.span.first = from;
            free = I::new(band.span.last.get() + 1);
            true
        });
        Self(bands)
    }

    /// The bands, in order.
    pub fn get(&self) -> &[Band<I, S>] {
        &self.0
    }

    /// The band that contains `index`.
    pub fn at(&self, index: I) -> Option<&Band<I, S>> {
        let after = self.0.partition_point(|band| band.span.first <= index);
        let band = self.0.get(after.checked_sub(1)?)?;
        band.span.contains(index).then_some(band)
    }
}

/// The cells of a sheet in row order, and its merged ranges.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SheetGrid {
    cells: Vec<SheetCell>,
    merges: Vec<CellRange>,
    dropped_cells: usize,
    dropped_merges: usize,
}

impl SheetGrid {
    /// Sorts the cells and the merged ranges by row and column. Of two cells
    /// at one place, the last one stays. A merged range that covers a cell of
    /// a merged range before it in that order is dropped. A range of one cell
    /// is not a merged range. [`crate::SceneBuilder::end_section`] adds a
    /// warning for the dropped items.
    pub fn from_source(mut cells: Vec<SheetCell>, merges: Vec<CellRange>) -> Self {
        let all_cells = cells.len();
        cells.reverse();
        cells.sort_cold_by_key(|cell| cell.pos);
        cells.dedup_by_key(|cell| cell.pos);
        let (merges, dropped_merges) = separate(merges);
        Self {
            dropped_cells: all_cells - cells.len(),
            cells,
            merges,
            dropped_merges,
        }
    }

    /// The cells with a value or a style, in row order.
    pub fn cells(&self) -> &[SheetCell] {
        &self.cells
    }

    /// The merged ranges, sorted by their first cell. No two ranges overlap. A
    /// range shows the value of its first cell.
    pub fn merges(&self) -> &[CellRange] {
        &self.merges
    }

    /// The index in [`SheetGrid::cells`] of the cell at `pos`.
    pub fn index_of(&self, pos: CellPos) -> Option<u32> {
        let index = self
            .cells
            .binary_search_by_key(&pos, |cell| cell.pos)
            .ok()?;
        Some(index as u32)
    }

    /// The cell at `pos`.
    pub fn cell(&self, pos: CellPos) -> Option<&SheetCell> {
        self.index_of(pos).map(|ix| self.cells.at(ix as usize))
    }

    /// The cells of a row, in column order.
    pub fn row(&self, row: RowIx) -> &[SheetCell] {
        let start = self.cells.partition_point(|cell| cell.pos.row < row);
        let end = self.cells.partition_point(|cell| cell.pos.row <= row);
        self.cells.at(start..end)
    }

    pub(crate) fn dropped(&self) -> (usize, usize) {
        (self.dropped_cells, self.dropped_merges)
    }
}

fn separate(mut merges: Vec<CellRange>) -> (Vec<CellRange>, usize) {
    merges.retain(|range| !range.is_one_cell());
    let all = merges.len();
    merges.sort_cold_by_key(|range| range.first());
    let mut last_kept: BTreeMap<ColIx, CellRange> = BTreeMap::new();
    let mut ended = Vec::new();
    merges.retain(|range| {
        let mut free = true;
        for (&col, before) in last_kept.range(..=range.cols.last).rev() {
            if before.cols.last < range.cols.first {
                break;
            }
            if before.rows.last >= range.rows.first {
                free = false;
                break;
            }
            ended.push(col);
        }
        for col in ended.drain(..) {
            last_kept.remove(&col);
        }
        if free {
            last_kept.insert(range.cols.first, *range);
        }
        free
    });
    let dropped = all - merges.len();
    (merges, dropped)
}

/// A cell of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SheetCell {
    /// The place.
    pub pos: CellPos,
    /// The value. The layout uses its type for the general alignment.
    pub value: CellValue,
    /// The text that the cell shows, after the number format.
    pub text: CellText,
    /// The style, or `None` for the defaults of the document.
    pub style: Option<SheetStyleId>,
    /// The result of the conditional formats, and the colour of a number
    /// format.
    pub conditional: Option<Box<ConditionalFormat>>,
}

impl SheetCell {
    /// A cell with no style.
    pub fn new(pos: CellPos, value: CellValue, text: Text) -> Self {
        Self {
            pos,
            value,
            text: CellText::Plain { text },
            style: None,
            conditional: None,
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let text = match &self.text {
            CellText::Plain { text } => text.len(),
            CellText::Rich { runs } => {
                size_of_val(runs.get()) + runs.get().iter().map(|r| r.text.len()).sum::<usize>()
            }
        };
        let conditional = self.conditional.as_ref().map_or(0, |format| {
            size_of::<ConditionalFormat>() + format.icon.as_ref().map_or(0, |i| i.set.len())
        });
        text + conditional
    }
}

/// The value of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CellValue {
    /// No value.
    #[default]
    Blank,
    /// Text.
    Text,
    /// A number, a date or a time.
    Number {
        /// The number.
        value: f64,
    },
    /// A logical value.
    Bool {
        /// The value.
        value: bool,
    },
    /// An error, for example `#N/A`.
    Error,
}

/// The text of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellText {
    /// Text in the font of the cell style.
    Plain {
        /// The text.
        text: Text,
    },
    /// Text with more than one format.
    Rich {
        /// The parts, in order.
        runs: NonEmpty<CellRun>,
    },
}

/// A part of the text of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRun {
    /// The text.
    pub text: Text,
    /// The format.
    pub format: RunFormatId,
}

impl CellRun {
    /// A part with its format.
    pub fn new(text: Text, format: RunFormatId) -> Self {
        Self { text, format }
    }
}

/// The result of the conditional formats of a cell. The reader evaluates the
/// rules.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConditionalFormat {
    /// The style that takes the place of the cell style. It holds the cell
    /// style with the changes of the rules.
    pub style: Option<SheetStyleId>,
    /// A data bar.
    pub bar: Option<DataBar>,
    /// An icon.
    pub icon: Option<CellIcon>,
    /// The cell shows only the bar or the icon.
    pub hide_text: bool,
}

/// A data bar of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataBar {
    /// The place of the value zero in the cell.
    pub axis: Fraction,
    /// The place of the value in the cell.
    pub end: Fraction,
    /// The colour.
    pub paint: Paint,
    /// The bar becomes lighter at its end.
    pub gradient: bool,
}

impl DataBar {
    /// A bar of one colour.
    pub fn new(axis: Fraction, end: Fraction, paint: Paint) -> Self {
        Self {
            axis,
            end,
            paint,
            gradient: false,
        }
    }
}

/// An icon of a cell.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellIcon {
    /// The icon set (`ST_IconSetType`), for example `3TrafficLights1`.
    pub set: Text,
    /// The index in the set, from 0.
    pub index: u8,
}

impl CellIcon {
    /// An icon of a set.
    pub fn new(set: Text, index: u8) -> Self {
        Self { set, index }
    }
}

/// A cell style (`cellXfs/xf`). No value is inherited.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetStyle {
    /// The font.
    pub font: RunFormatId,
    /// The background, or `None` for no fill.
    pub fill: Option<Fill>,
    /// The borders.
    pub borders: SheetBorders,
    /// The number format code, or `None` for the general format.
    pub number_format: Option<Text>,
    /// The horizontal alignment.
    pub h: CellHAlign,
    /// The vertical alignment.
    pub v: CellVAlign,
    /// The text wraps at the width of the cell.
    pub wrap: bool,
    /// The font becomes smaller until the text fits the width.
    pub shrink: bool,
    /// The indent, in steps of three spaces of the default font.
    pub indent: u8,
    /// The direction of the text on the page.
    pub rotation: CellRotation,
    /// The reading order, or `None` for the order of the first character.
    pub direction: Option<Direction>,
}

impl SheetStyle {
    /// A style with a font and no other property.
    pub fn new(font: RunFormatId) -> Self {
        Self {
            font,
            fill: None,
            borders: SheetBorders::default(),
            number_format: None,
            h: CellHAlign::General,
            v: CellVAlign::Bottom,
            wrap: false,
            shrink: false,
            indent: 0,
            rotation: CellRotation::default(),
            direction: None,
        }
    }
}

/// The borders of a cell of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SheetBorders {
    /// The top border.
    pub top: Option<Border>,
    /// The bottom border.
    pub bottom: Option<Border>,
    /// The border at the start.
    pub start: Option<Border>,
    /// The border at the end.
    pub end: Option<Border>,
    /// The line from the top start corner to the bottom end corner.
    pub diagonal_down: Option<Border>,
    /// The line from the bottom start corner to the top end corner.
    pub diagonal_up: Option<Border>,
}

/// The horizontal alignment of a cell of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CellHAlign {
    /// Text at the start, a number at the end, and a logical value or an error
    /// in the centre.
    #[default]
    General,
    /// Left.
    Left,
    /// Centre.
    Center,
    /// Right.
    Right,
    /// The text repeats until it fills the cell.
    Fill,
    /// Justified.
    Justify,
    /// In the centre of the cell and the blank cells after it
    /// (`centerContinuous`).
    CenterAcross,
    /// Each line has the full width.
    Distributed,
}

/// The vertical alignment of a cell of a sheet.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CellVAlign {
    /// At the bottom.
    #[default]
    Bottom,
    /// In the centre.
    Center,
    /// At the top.
    Top,
    /// The lines fill the height.
    Justify,
    /// The lines fill the height, with one line in the centre.
    Distributed,
}

/// The direction of the text of a cell on the page.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellRotation {
    /// The lines turn by an angle.
    Turned {
        /// The angle.
        angle: CellAngle,
    },
    /// Upright characters below each other.
    Stacked,
}

impl Default for CellRotation {
    fn default() -> Self {
        Self::Turned {
            angle: CellAngle::default(),
        }
    }
}

/// A counterclockwise angle from -90 to 90 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CellAngle(i8);

impl CellAngle {
    /// `None` outside -90 to 90 degrees.
    pub const fn new(degrees: i8) -> Option<Self> {
        if degrees.unsigned_abs() <= 90 {
            Some(Self(degrees))
        } else {
            None
        }
    }

    /// The angle in degrees.
    pub const fn get(self) -> i8 {
        self.0
    }
}

impl SheetSection {
    pub(crate) fn heap_bytes(&self) -> usize {
        size_of::<SheetPage>()
            + self.name.len()
            + size_of_val(self.print_areas.as_slice())
            + size_of_val(self.row_breaks.get())
            + size_of_val(self.col_breaks.get())
            + size_of_val(self.columns.get())
            + size_of_val(self.rows.get())
            + size_of_val(self.grid.cells())
            + size_of_val(self.grid.merges())
            + size_of_val(self.drawings.as_slice())
            + self
                .grid
                .cells
                .iter()
                .map(SheetCell::heap_bytes)
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(row: u32, col: u32) -> CellPos {
        CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap())
    }

    fn range(a: (u32, u32), b: (u32, u32)) -> CellRange {
        CellRange::new(pos(a.0, a.1), pos(b.0, b.1))
    }

    fn cols(a: u32, b: u32) -> Span<ColIx> {
        Span::new(ColIx::new(a).unwrap(), ColIx::new(b).unwrap())
    }

    #[test]
    fn an_index_stays_inside_the_sheet_and_a_range_takes_any_two_corners() {
        assert!(RowIx::new(1_048_575).is_some());
        assert!(RowIx::new(1_048_576).is_none());
        assert!(ColIx::new(16_383).is_some());
        assert!(ColIx::new(16_384).is_none());
        let area = range((4, 1), (2, 3));
        assert_eq!(area, range((2, 1), (4, 3)));
        assert_eq!(area.first(), pos(2, 1));
        assert!(area.contains(pos(4, 3)));
        assert!(!area.contains(pos(4, 4)));
        assert!(!area.contains(pos(1, 1)));
    }

    #[test]
    fn breaks_are_sorted_with_no_break_before_the_first_row() {
        let row = |n| RowIx::new(n).unwrap();
        let breaks = Breaks::from_source(vec![row(9), row(0), row(3), row(9)]);
        assert_eq!(breaks.get(), [row(3), row(9)]);
    }

    #[test]
    fn bands_that_overlap_are_cut_and_each_column_has_one_band() {
        let band = |a, b, n| Band::new(cols(a, b), DigitWidths::new(n));
        let bands = Bands::from_source(vec![
            band(4, 9, 1),
            band(0, 5, 2),
            band(0, 2, 3),
            band(16_000, 16_383, 4),
            band(16_383, 16_383, 5),
        ]);
        let got: Vec<_> = bands.get().iter().map(|b| (b.span, b.size.get())).collect();
        assert_eq!(
            got,
            [(cols(0, 5), 2), (cols(6, 9), 1), (cols(16_000, 16_383), 4)]
        );
        let at = |n| bands.at(ColIx::new(n).unwrap()).map(|b| b.size.get());
        assert_eq!(
            [at(0), at(5), at(6), at(10), at(16_383)],
            [Some(2), Some(2), Some(1), None, Some(4)]
        );
    }

    #[test]
    fn the_last_cell_at_a_place_stays_and_the_cells_are_in_row_order() {
        let cell =
            |row, col, text: &str| SheetCell::new(pos(row, col), CellValue::Text, text.into());
        let grid = SheetGrid::from_source(
            vec![
                cell(1, 0, "c"),
                cell(0, 1, "old"),
                cell(0, 0, "a"),
                cell(0, 1, "new"),
            ],
            vec![],
        );
        let order: Vec<_> = grid.cells().iter().map(|c| c.pos).collect();
        assert_eq!(order, [pos(0, 0), pos(0, 1), pos(1, 0)]);
        assert_eq!(grid.cell(pos(0, 1)), Some(&cell(0, 1, "new")));
        assert_eq!(grid.cell(pos(1, 1)), None);
        assert_eq!(grid.index_of(pos(1, 0)), Some(2));
        assert_eq!(grid.row(RowIx::new(0).unwrap()).len(), 2);
        assert!(grid.row(RowIx::new(7).unwrap()).is_empty());
    }

    #[test]
    fn a_merged_range_over_a_range_before_it_is_dropped() {
        let merges = |list: Vec<CellRange>| SheetGrid::from_source(vec![], list).merges;
        let wide = range((0, 0), (0, 3));
        let below = range((1, 0), (2, 1));
        let beside = range((1, 2), (1, 3));
        assert_eq!(merges(vec![beside, below, wide]), [wide, below, beside]);
        assert_eq!(merges(vec![range((0, 3), (4, 4)), wide]), [wide]);
        assert_eq!(merges(vec![range((2, 1), (3, 1)), below]), [below]);
        assert_eq!(merges(vec![range((5, 5), (5, 5))]), []);
        let after = range((3, 0), (4, 3));
        assert_eq!(
            merges(vec![wide, below, beside, after, range((4, 3), (6, 6))]),
            [wide, below, beside, after]
        );
    }

    #[test]
    fn the_merged_ranges_match_a_test_of_each_pair() {
        let mut seed = 7u32;
        let mut next = |limit: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % limit
        };
        for _ in 0..200 {
            let list: Vec<CellRange> = (0..12)
                .map(|_| {
                    let (row, col) = (next(12), next(12));
                    range((row, col), (row + next(4), col + 1 + next(4)))
                })
                .collect();
            let overlap = |a: &CellRange, b: &CellRange| {
                a.rows.first <= b.rows.last
                    && b.rows.first <= a.rows.last
                    && a.cols.first <= b.cols.last
                    && b.cols.first <= a.cols.last
            };
            let mut sorted = list.clone();
            sorted.sort_by_key(CellRange::first);
            let mut expected: Vec<CellRange> = Vec::new();
            for one in sorted {
                if !expected.iter().any(|kept| overlap(kept, &one)) {
                    expected.push(one);
                }
            }
            assert_eq!(SheetGrid::from_source(vec![], list).merges, expected);
        }
    }

    #[test]
    fn a_cell_angle_stops_at_a_quarter_turn() {
        assert_eq!(CellAngle::new(-90).map(CellAngle::get), Some(-90));
        assert_eq!(CellAngle::new(91), None);
        assert_eq!(CellAngle::new(i8::MIN), None);
    }
}
