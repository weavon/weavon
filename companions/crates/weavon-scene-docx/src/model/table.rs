//! Tables: rows of cells that can cover some rows and columns.

use super::Block;
use super::props::{Align, Border};
use super::style::StyleId;
use crate::units::{Color, SignedTwips, Twips};

/// The largest number of columns that Word opens.
pub const MAX_COLUMNS: usize = 63;

/// A table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// The table style.
    pub style: Option<StyleId>,
    /// The direct format.
    pub props: TableProps,
    /// The columns.
    pub grid: Grid,
    /// The rows, from the top.
    pub rows: Vec<Row>,
    /// The first column has the format of a header column.
    pub header_column: bool,
    /// The text for a person who cannot see the table.
    pub description: Option<String>,
}

/// The columns of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grid {
    /// Columns of equal width that fill the text width.
    Equal(u16),
    /// Columns of their own widths.
    Widths(Vec<Twips>),
}

impl Default for Grid {
    fn default() -> Self {
        Self::Equal(0)
    }
}

impl Grid {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Equal(count) => usize::from(*count),
            Self::Widths(widths) => widths.len(),
        }
    }
}

/// A row of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    /// A header row, which repeats on each page (`w:tblHeader`).
    pub header: bool,
    /// The row stays on one page (`w:cantSplit`).
    pub keep_whole: bool,
    /// The height.
    pub height: RowHeight,
    /// The cells that start in this row. A slot that a cell of a row above
    /// covers has no cell here, as in HTML.
    pub cells: Vec<Cell>,
}

/// The height of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowHeight {
    /// The height of the content.
    #[default]
    Auto,
    /// At least a length.
    AtLeast(Twips),
    /// Exactly a length.
    Exact(Twips),
}

/// A cell of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// The number of columns. 0 counts as 1.
    pub columns: u16,
    /// The number of rows. 0 counts as 1.
    pub rows: u16,
    /// The format.
    pub props: CellProps,
    /// The content.
    pub blocks: Vec<Block>,
}

impl Cell {
    /// A cell that covers one slot.
    pub fn new(blocks: Vec<Block>) -> Self {
        Self {
            columns: 1,
            rows: 1,
            props: CellProps::default(),
            blocks,
        }
    }
}

/// The format of a table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableProps {
    /// The place between the margins.
    pub align: Option<Align>,
    /// The distance from the margin to the table.
    pub indent: Option<SignedTwips>,
    /// The borders.
    pub borders: TableBorders,
    /// The space between the edge of a cell and its content.
    pub cell_margins: Option<Insets>,
}

/// The borders of a table or a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableBorders {
    /// Above.
    pub top: Option<Border>,
    /// At the left side.
    pub left: Option<Border>,
    /// Below.
    pub bottom: Option<Border>,
    /// At the right side.
    pub right: Option<Border>,
    /// Between two rows.
    pub inside_h: Option<Border>,
    /// Between two columns.
    pub inside_v: Option<Border>,
}

impl TableBorders {
    /// The same border on each side and between the cells.
    pub const fn all(border: Border) -> Self {
        Self {
            top: Some(border),
            left: Some(border),
            bottom: Some(border),
            right: Some(border),
            inside_h: Some(border),
            inside_v: Some(border),
        }
    }
}

/// The space inside the four edges of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    /// Above the content.
    pub top: Twips,
    /// At the left side.
    pub left: Twips,
    /// Below the content.
    pub bottom: Twips,
    /// At the right side.
    pub right: Twips,
}

/// The format of a cell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellProps {
    /// The borders.
    pub borders: TableBorders,
    /// The background.
    pub shading: Option<Color>,
    /// The margins, where they are not those of the table.
    pub margins: Option<Insets>,
    /// The place of the content between the top and the bottom.
    pub vertical_align: Option<VerticalAlign>,
}

/// The place of the content of a cell or a page between the top and the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAlign {
    /// At the top.
    #[default]
    Top,
    /// In the centre.
    Center,
    /// At the bottom.
    Bottom,
}

/// What a row has at a column of the grid.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot<'a> {
    /// The first column.
    pub(crate) column: usize,
    /// The number of columns.
    pub(crate) columns: usize,
    pub(crate) fill: Fill<'a>,
}

/// The cell of a slot.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fill<'a> {
    /// A cell starts here.
    Cell { cell: &'a Cell, merged: bool },
    /// A cell of a row above covers the slot.
    Covered(&'a Cell),
    /// No cell covers the slot.
    Empty,
}

/// A cell that still covers the next rows.
#[derive(Clone, Copy)]
struct Open<'a> {
    columns: usize,
    rows_left: usize,
    cell: &'a Cell,
}

impl Table {
    /// The slots of each row, or the number of columns when Word cannot open a
    /// table with that many.
    ///
    /// A cell starts at the first free column. It ends before a slot that a cell
    /// above covers, and a cell that starts inside the grid ends with the grid.
    /// More cells than columns make the grid wider, so no cell is lost.
    pub(crate) fn layout(&self) -> Result<Vec<Vec<Slot<'_>>>, usize> {
        let declared = self.grid.len();
        if declared > MAX_COLUMNS {
            return Err(declared);
        }
        let mut width = declared;
        // The cell that covers each column from above, at its first column.
        let mut open: Vec<Option<Open<'_>>> = Vec::new();
        let mut rows = Vec::with_capacity(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            let rows_below = self.rows.len() - index - 1;
            let mut slots = Vec::new();
            let mut column = 0;
            for cell in &row.cells {
                column = covered(&mut open, column, &mut slots);
                let free = open
                    .iter()
                    .skip(column)
                    .position(Option::is_some)
                    .unwrap_or(usize::MAX);
                let in_grid = if declared == 0 {
                    usize::MAX
                } else {
                    declared.saturating_sub(column).max(1)
                };
                let columns = usize::from(cell.columns.max(1)).min(free).min(in_grid);
                if column + columns > MAX_COLUMNS {
                    return Err(column + columns);
                }
                let rows_left = usize::from(cell.rows.max(1) - 1).min(rows_below);
                let merged = rows_left > 0;
                slots.push(Slot {
                    column,
                    columns,
                    fill: Fill::Cell { cell, merged },
                });
                if merged {
                    if open.len() <= column {
                        open.resize(column + 1, None);
                    }
                    if let Some(at) = open.get_mut(column) {
                        *at = Some(Open {
                            columns,
                            rows_left,
                            cell,
                        });
                    }
                }
                column += columns;
            }
            while column < open.len() {
                column = covered(&mut open, column, &mut slots) + 1;
            }
            width = slots
                .last()
                .map_or(width, |slot| width.max(slot.column + slot.columns));
            rows.push(slots);
        }
        for slots in &mut rows {
            fill_gaps(slots, width);
        }
        Ok(rows)
    }
}

/// Adds the covered slots at `column`, and returns the first column that no
/// cell from above covers.
fn covered<'a>(
    open: &mut [Option<Open<'a>>],
    mut column: usize,
    slots: &mut Vec<Slot<'a>>,
) -> usize {
    while let Some(at) = open.get_mut(column)
        && let Some(cover) = *at
    {
        slots.push(Slot {
            column,
            columns: cover.columns,
            fill: Fill::Covered(cover.cell),
        });
        *at = (cover.rows_left > 1).then_some(Open {
            rows_left: cover.rows_left - 1,
            ..cover
        });
        column += cover.columns;
    }
    column
}

fn fill_gaps(slots: &mut Vec<Slot<'_>>, width: usize) {
    let mut filled = Vec::with_capacity(slots.len());
    let mut column = 0;
    for slot in slots.iter() {
        for free in column..slot.column {
            filled.push(empty(free));
        }
        filled.push(*slot);
        column = slot.column + slot.columns;
    }
    for free in column..width {
        filled.push(empty(free));
    }
    *slots = filled;
}

const fn empty<'a>(column: usize) -> Slot<'a> {
    Slot {
        column,
        columns: 1,
        fill: Fill::Empty,
    }
}
