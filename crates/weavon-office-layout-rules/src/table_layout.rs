//! Tables: column widths, the place of the table and of each cell, row heights and page breaks.
//!
//! Word keeps one grid of vertical lines for a table. [`TableSpec::column_widths`] gives the
//! distances between these lines, [`TableSpec::left_edge`] gives the place of the first line,
//! and [`TableSpec::cell_frames`] gives the box and the text area of each cell of a row.
//! [`rows`] has the rules for the vertical direction.

mod autofit;
mod fixed;
pub mod rows;

use crate::CompatMode;
use crate::units::Twips;

/// The margin that Word gives a cell side when no cell, table or table style sets one.
pub const UNSET_CELL_MARGIN: Twips = Twips(10);

/// A whole in the unit of `w:type="pct"`, fiftieths of a percent.
pub const FULL_PERCENT: i64 = 5000;

/// A preferred width: `w:tblW`, `w:tcW`, `w:tblInd`, `w:wBefore` or `w:wAfter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreferredWidth {
    /// No preference (`auto`, `nil`, or an absent element).
    #[default]
    Auto,
    /// A width in twips (`dxa`).
    Fixed(Twips),
    /// A share in fiftieths of a percent (`pct`). 5000 is the whole.
    Percent(i64),
}

impl PreferredWidth {
    /// The width in twips relative to `whole`. `None` for [`PreferredWidth::Auto`] and for a
    /// width of zero, which Word reads as no preference.
    #[must_use]
    pub fn resolve(self, whole: Twips) -> Option<Twips> {
        match self {
            Self::Fixed(width) if width > Twips::ZERO => Some(width),
            Self::Percent(share) if share > 0 => {
                Some(whole.at_least_zero().scale(share, FULL_PERCENT))
            }
            _ => None,
        }
    }
}

/// How a table finds its column widths (`w:tblLayout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableLayout {
    /// From the content of the cells and their preferred widths. This is the default.
    #[default]
    Autofit,
    /// From the preferred widths and the saved grid only.
    Fixed,
}

/// Where a table lies between the edges of its text column (`w:jc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableAlignment {
    /// At the edge where the first column starts, moved by the indent (`left` or `start`).
    /// This is the right edge for a right-to-left table.
    #[default]
    Start,
    /// In the middle (`center`). Word ignores the indent.
    Center,
    /// At the other edge (`right` or `end`). Word ignores the indent.
    End,
}

/// The horizontal place of a floating table in its anchor area, which is the page, the text
/// area between the margins, or the text column (`w:horzAnchor` of `w:tblpPr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingPlace {
    /// A distance from the left edge of the anchor area (`w:tblpX`). Zero when it is absent.
    Offset(Twips),
    /// An alignment in the anchor area (`w:tblpXSpec`).
    Align(TableAlignment),
}

/// A pair of values for the left and the right side of a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sides<T> {
    /// The value of the left side.
    pub left: T,
    /// The value of the right side.
    pub right: T,
}

/// The widths of the content of a cell without its margins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentWidth {
    /// The widest part that cannot break: a word, a picture or a nested table.
    pub min: Twips,
    /// The widest line when no line wraps.
    pub max: Twips,
}

/// One cell of a row (`w:tc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellSpec {
    /// The number of grid columns that the cell covers (`w:gridSpan`). Zero counts as one.
    pub span: usize,
    /// The preferred width (`w:tcW`).
    pub width: PreferredWidth,
    /// The margins (`w:tcMar`, else `w:tblCellMar`). `None` is a side that nothing sets.
    pub margins: Sides<Option<Twips>>,
    /// The width of the lines on the two sides in eighths of a point (`w:sz`), or zero.
    pub borders: Sides<i64>,
    /// The widths of the content. Only [`TableLayout::Autofit`] reads them.
    pub content: ContentWidth,
    /// Whether the text cannot wrap (`w:noWrap`).
    pub no_wrap: bool,
    /// Whether the cell continues the cell above it (`w:vMerge` without `restart`).
    pub continues_merge: bool,
}

impl CellSpec {
    /// The number of grid columns that the cell covers, at least one.
    #[must_use]
    pub fn columns(&self) -> usize {
        self.span.max(1)
    }

    /// The distances from the grid lines to the text. A margin smaller than half the line on
    /// its side grows to that half.
    #[must_use]
    pub fn text_insets(&self) -> Sides<Twips> {
        let inset = |margin: Option<Twips>, border| {
            margin
                .unwrap_or(UNSET_CELL_MARGIN)
                .max(Twips::half_border(border))
        };
        Sides {
            left: inset(self.margins.left, self.borders.left),
            right: inset(self.margins.right, self.borders.right),
        }
    }

    fn padding(&self) -> Twips {
        let insets = self.text_insets();
        insets.left + insets.right
    }
}

/// One row of a table (`w:tr`), with the grid columns that it leaves empty at its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowSpec<'a> {
    /// The number of grid columns before the first cell (`w:gridBefore`).
    pub skipped_before: usize,
    /// The preferred width of these columns (`w:wBefore`).
    pub width_before: PreferredWidth,
    /// The number of grid columns after the last cell (`w:gridAfter`).
    pub skipped_after: usize,
    /// The preferred width of these columns (`w:wAfter`).
    pub width_after: PreferredWidth,
    /// The cells from left to right.
    pub cells: &'a [CellSpec],
}

impl RowSpec<'_> {
    fn columns(&self) -> usize {
        let count = self.cells.iter().fold(
            self.skipped_before.saturating_add(self.skipped_after),
            |count, cell| count.saturating_add(cell.columns()),
        );
        if count > usize::from(u16::MAX) {
            0
        } else {
            count
        }
    }

    /// Every part of the row with its first grid column: the skipped columns and the cells.
    fn parts(&self) -> impl Iterator<Item = Part<'_>> {
        let count = self.columns();
        let before = Part::skipped(0, self.skipped_before, self.width_before);
        let mut column = self.skipped_before;
        let cells = self.cells.iter().map(move |cell| {
            let first = column;
            column = column.saturating_add(cell.columns());
            Part {
                first,
                span: cell.columns(),
                width: cell.width,
                cell: Some(cell),
            }
        });
        let after = Part::skipped(
            count.saturating_sub(self.skipped_after),
            self.skipped_after,
            self.width_after,
        );
        before.into_iter().chain(cells).chain(after).take(count)
    }
}

/// A cell or a run of skipped grid columns.
struct Part<'a> {
    first: usize,
    span: usize,
    width: PreferredWidth,
    cell: Option<&'a CellSpec>,
}

impl Part<'_> {
    fn skipped(first: usize, span: usize, width: PreferredWidth) -> Option<Self> {
        (span > 0).then_some(Self {
            first,
            span,
            width,
            cell: None,
        })
    }
}

/// The properties of a table (`w:tbl`) that its horizontal layout uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableSpec<'a> {
    /// The compatibility mode of the document.
    pub mode: CompatMode,
    /// The way to find the column widths (`w:tblLayout`).
    pub layout: TableLayout,
    /// The preferred width (`w:tblW`).
    pub width: PreferredWidth,
    /// The indent (`w:tblInd`), or `None` when neither the table nor its style has one.
    pub indent: Option<Twips>,
    /// The alignment (`w:jc`).
    pub alignment: TableAlignment,
    /// Whether the first column is at the right (`w:bidiVisual`).
    pub right_to_left: bool,
    /// The distance around each cell (`w:tblCellSpacing`). Two cells are twice as far apart.
    /// Word reads a negative distance as zero.
    pub cell_spacing: Twips,
    /// The saved widths of the grid columns (`w:tblGrid`).
    pub grid: &'a [Twips],
    /// The rows from top to bottom.
    pub rows: &'a [RowSpec<'a>],
}

/// The horizontal place of one cell, from the left edge of the text column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellFrame {
    /// The grid line at the left of the cell.
    pub left: Twips,
    /// The grid line at the right of the cell.
    pub right: Twips,
    /// The left edge of the text.
    pub text_left: Twips,
    /// The right edge of the text.
    pub text_right: Twips,
}

impl<'a> TableSpec<'a> {
    /// The larger of the saved grid and the widest row. To bound allocation, the layout
    /// ignores rows that request more than 65,535 grid columns.
    #[must_use]
    pub fn column_count(&self) -> usize {
        let widest = self.rows.iter().map(RowSpec::columns).max();
        widest.unwrap_or(0).max(self.grid.len())
    }

    fn spacing(&self) -> Twips {
        self.cell_spacing.at_least_zero()
    }

    /// The distances from the outer grid lines of the table to the text beside them, and the
    /// widths of the outer lines, at the edge where the table starts and at the other edge.
    fn outer(&self) -> Option<Outer> {
        let row = self.rows.first()?;
        let (first, last) = (row.cells.first()?, row.cells.last()?);
        let spacing = self.spacing() + self.spacing();
        let (start, end) = if self.right_to_left {
            (first.text_insets().right, last.text_insets().left)
        } else {
            (first.text_insets().left, last.text_insets().right)
        };
        let (start_line, end_line) = if self.right_to_left {
            (first.borders.right, last.borders.left)
        } else {
            (first.borders.left, last.borders.right)
        };
        Some(Outer {
            start: start + spacing,
            end: end + spacing,
            start_line: Twips::half_border(start_line),
            end_line: Twips::half_border(end_line),
        })
    }

    /// The width that the columns can fill in a text column of `available` twips.
    ///
    /// The columns run from the first grid line, which the indent moves, to a limit at the
    /// other side. From compatibility mode 15 on, the outer line of the table lies inside the
    /// text column there. Before that, the text of the last cell ends at the edge of the text
    /// column.
    #[must_use]
    pub fn room(&self, available: Twips) -> Twips {
        let outer = self.outer().unwrap_or_default();
        let available = available.at_least_zero();
        match (self.alignment, self.mode.aligns_table_borders()) {
            (TableAlignment::Start, true) => available - outer.end_line - self.indented_edge(true),
            (TableAlignment::Start, false) => available + outer.end - self.indented_edge(false),
            (_, true) => available,
            (_, false) => available + outer.start + outer.end,
        }
        .at_least_zero()
    }

    /// The preferred width of the table in twips. The full width is the text column, less the outer
    /// halves of the lines from compatibility mode 15 on, and with the outer cell margins
    /// before that. The indent does not change it.
    fn asked_width(&self, available: Twips) -> Option<Twips> {
        let outer = self.outer().unwrap_or_default();
        let whole = match (self.mode.aligns_table_borders(), self.alignment) {
            (false, _) => available + outer.start + outer.end,
            (true, TableAlignment::Start) => available - outer.start_line - outer.end_line,
            (true, _) => available,
        };
        self.width.resolve(whole)
    }

    /// The width of each grid column when the text column is `available` twips wide.
    #[must_use]
    pub fn column_widths(&self, available: Twips) -> Vec<Twips> {
        match self.layout {
            TableLayout::Fixed => fixed::column_widths(self, Some(available)),
            TableLayout::Autofit => autofit::column_widths(self, available),
        }
    }

    /// The widths that this table asks for as the content of a cell of another table. The text
    /// column of a nested table is the text area of that cell. From compatibility mode 15 on,
    /// the outer halves of its lines need room too.
    #[must_use]
    pub fn content_width(&self) -> ContentWidth {
        let content = match (self.layout, self.width) {
            (TableLayout::Autofit, PreferredWidth::Fixed(width)) if width > Twips::ZERO => {
                let least = autofit::content_width(self).min;
                ContentWidth {
                    min: width.max(least),
                    max: width.max(least),
                }
            }
            (TableLayout::Autofit, _) => autofit::content_width(self),
            (TableLayout::Fixed, _) => {
                let width = fixed::column_widths(self, None).into_iter().sum();
                ContentWidth {
                    min: width,
                    max: width,
                }
            }
        };
        let outer = self.outer().unwrap_or_default();
        let around = if self.mode.aligns_table_borders() {
            outer.start_line + outer.end_line
        } else {
            Twips::ZERO
        };
        ContentWidth {
            min: content.min + around,
            max: content.max + around,
        }
    }

    /// The left grid line, from the left edge of a text column of `available` twips, for a
    /// table whose columns are `width` wide together.
    #[must_use]
    pub fn left_edge(&self, available: Twips, width: Twips) -> Twips {
        self.grid_edge(available, width, None, self.mode.aligns_table_borders())
    }

    /// The left grid line of a floating table (`w:tblpPr`), from the left edge of an anchor
    /// area of `available` twips. An offset moves the table from the place that it would have
    /// at the start of a text column.
    #[must_use]
    pub fn floating_edge(&self, available: Twips, width: Twips, place: FloatingPlace) -> Twips {
        self.grid_edge(
            available,
            width,
            Some(place),
            self.mode.aligns_table_borders(),
        )
    }

    /// The left grid line from the text edge of a parent cell. Even in older modes,
    /// Word places the outer border inside the cell's text area.
    #[must_use]
    pub fn nested_left_edge(
        &self,
        available: Twips,
        width: Twips,
        place: Option<FloatingPlace>,
    ) -> Twips {
        self.grid_edge(available, width, place, true)
    }

    fn grid_edge(
        &self,
        available: Twips,
        width: Twips,
        place: Option<FloatingPlace>,
        align_borders: bool,
    ) -> Twips {
        let (alignment, offset) = match place {
            Some(FloatingPlace::Offset(offset)) => (TableAlignment::Start, offset),
            Some(FloatingPlace::Align(alignment)) => (alignment, Twips::ZERO),
            None => (self.alignment, Twips::ZERO),
        };
        let free = available - width;
        let outer = self.outer().unwrap_or_default();
        let from_start = match (alignment, align_borders) {
            (TableAlignment::Center, _) => return Twips(free.0.div_euclid(2)),
            (TableAlignment::Start, _) => self.indented_edge(align_borders),
            (TableAlignment::End, true) => free - outer.end_line,
            (TableAlignment::End, false) => free + outer.end,
        };
        if self.right_to_left {
            offset + (free - from_start)
        } else {
            offset + from_start
        }
    }

    /// The first grid line, from the edge of the text column where the table starts.
    fn indented_edge(&self, align_borders: bool) -> Twips {
        let indent = self.indent.unwrap_or_default();
        let outer = self.outer().unwrap_or_default();
        if align_borders {
            indent + outer.start_line
        } else if self.indent.is_some() && self.spacing() == Twips::ZERO {
            indent - outer.start
        } else {
            indent
        }
    }

    /// The place of each cell of `row`, in a table whose left grid line is `left` and whose
    /// columns are `widths` wide.
    pub fn cell_frames<'b>(
        &self,
        row: &'b RowSpec<'_>,
        widths: &'b [Twips],
        left: Twips,
    ) -> impl Iterator<Item = CellFrame> + 'b {
        let spacing = self.spacing();
        let mirrored = self.right_to_left;
        let mut grid = widths.iter().copied().map(Twips::at_least_zero);
        let whole: Twips = grid.clone().sum();
        let mut edge: Twips = grid.by_ref().take(row.skipped_before).sum();
        let mut column = row.skipped_before;
        row.cells.iter().map(move |cell| {
            let first = column;
            column = column.saturating_add(cell.columns());
            let gap = |at_end: bool| if at_end { spacing + spacing } else { spacing };
            let (before, after) = (gap(first == 0), gap(column >= widths.len()));
            let start = edge;
            edge += grid.by_ref().take(cell.columns()).sum();
            let end = edge;
            let ((from, before), (to, after)) = if mirrored {
                ((whole - end, after), (whole - start, before))
            } else {
                ((start, before), (end, after))
            };
            let insets = cell.text_insets();
            let (left, right) = (left + from, left + to);
            let text_left = (left + before + insets.left).min(right);
            CellFrame {
                left,
                right,
                text_left,
                text_right: (right - after - insets.right).max(text_left),
            }
        })
    }
}

/// The distances at the two outer edges of a table.
#[derive(Clone, Copy, Default)]
struct Outer {
    /// From the grid line to the text at the edge where the first column starts.
    start: Twips,
    /// From the text to the grid line at the other edge.
    end: Twips,
    /// Half the line at the edge where the first column starts.
    start_line: Twips,
    /// Half the line at the other edge.
    end_line: Twips,
}

/// Shares `total` among the columns in proportion to `weights`, in whole twips. The twips that
/// rounding leaves over go to the first columns, one each. Equal shares when no weight is above
/// zero.
fn share(total: Twips, weights: &[Twips]) -> Vec<Twips> {
    if weights.is_empty() {
        return Vec::new();
    }
    let total = i128::from(total.0.max(0));
    let sum: i128 = weights.iter().map(|weight| i128::from(weight.0)).sum();
    let denominator = if sum == 0 { weights.len() as i128 } else { sum };
    let mut missing = total;
    let mut shares: Vec<_> = weights
        .iter()
        .map(|weight| {
            let weight = if sum == 0 { 1 } else { i128::from(weight.0) };
            let rounded = (total * weight + denominator / 2) / denominator;
            missing -= rounded;
            Twips(rounded as i64)
        })
        .collect();
    if missing == 0 {
        return shares;
    }
    let nonzero = shares.iter().filter(|width| **width > Twips::ZERO).count();
    let count = if nonzero == 0 {
        weights
            .iter()
            .filter(|weight| sum == 0 || **weight > Twips::ZERO)
            .count()
    } else {
        nonzero
    } as i128;
    let each = missing / count;
    let mut remainder = missing % count;
    for (width, weight) in shares.iter_mut().zip(weights) {
        if *width == Twips::ZERO && (nonzero > 0 || (sum > 0 && *weight == Twips::ZERO)) {
            continue;
        }
        let step = remainder.signum();
        *width += Twips((each + step) as i64);
        remainder -= step;
    }
    shares
}
