//! Tables and table styles.

use super::{Anchor, FillSource, LineSource, RunSource, Sides, StyleRef, TextBody, TextDirection};
use crate::geometry::Emu;

/// The content of a table (`a:tbl`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// The width of each column (`a:gridCol/@w`).
    pub columns: Vec<Emu>,
    /// The rows (`a:tr`).
    pub rows: Vec<TableRow>,
    /// The identifier of the table style (`a:tableStyleId`).
    pub style: Option<String>,
    /// The parts of the style that apply (`a:tblPr`).
    pub parts: TableParts,
}

/// The parts of a table style that a table uses (`a:tblPr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableParts {
    /// The first row is a header (`firstRow`).
    pub first_row: bool,
    /// The last row is a total (`lastRow`).
    pub last_row: bool,
    /// The first column is a header (`firstCol`).
    pub first_column: bool,
    /// The last column is a total (`lastCol`).
    pub last_column: bool,
    /// Each second row has a different format (`bandRow`).
    pub band_rows: bool,
    /// Each second column has a different format (`bandCol`).
    pub band_columns: bool,
}

/// A row of a table (`a:tr`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableRow {
    /// The smallest height (`h`).
    pub height: Emu,
    /// The cells, with the cells that a merged cell covers (`a:tc`).
    pub cells: Vec<TableCell>,
}

/// A cell of a table (`a:tc`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableCell {
    /// The number of columns (`gridSpan`), or `None` for one.
    pub grid_span: Option<u32>,
    /// The number of rows (`rowSpan`), or `None` for one.
    pub row_span: Option<u32>,
    /// A cell to the left covers the cell (`hMerge`).
    pub h_merge: bool,
    /// A cell above covers the cell (`vMerge`).
    pub v_merge: bool,
    /// The text (`a:txBody`).
    pub text: TextBody,
    /// The fill of `a:tcPr`.
    pub fill: Option<FillSource>,
    /// The lines of `a:tcPr`.
    pub lines: Sides<Option<LineSource>>,
    /// The inner margins (`marL`, `marT`, `marR` and `marB`).
    pub insets: Sides<Option<Emu>>,
    /// The vertical place of the text (`anchor`).
    pub anchor: Option<Anchor>,
    /// The direction of the lines of text (`vert`).
    pub direction: Option<TextDirection>,
}

/// A table style (`a:tblStyle`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableStyle {
    /// The identifier (`styleId`).
    pub id: String,
    /// All cells (`a:wholeTbl`).
    pub whole: TablePartStyle,
    /// The odd columns (`a:band1V`).
    pub band1_columns: TablePartStyle,
    /// The even columns (`a:band2V`).
    pub band2_columns: TablePartStyle,
    /// The odd rows (`a:band1H`).
    pub band1_rows: TablePartStyle,
    /// The even rows (`a:band2H`).
    pub band2_rows: TablePartStyle,
    /// The header row (`a:firstRow`).
    pub first_row: TablePartStyle,
    /// The total row (`a:lastRow`).
    pub last_row: TablePartStyle,
    /// The header column (`a:firstCol`).
    pub first_column: TablePartStyle,
    /// The total column (`a:lastCol`).
    pub last_column: TablePartStyle,
}

/// The format of one part of a table style.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TablePartStyle {
    /// The format of the text (`a:tcTxStyle`).
    pub text: RunSource,
    /// The fill (`a:fill`).
    pub fill: Option<FillSource>,
    /// The fill of the theme (`a:fillRef`).
    pub fill_ref: Option<StyleRef>,
    /// The lines at the edges of the part.
    pub lines: Sides<Option<LineSource>>,
    /// The lines between two rows of the part (`a:insideH`).
    pub inside_h: Option<LineSource>,
    /// The lines between two columns of the part (`a:insideV`).
    pub inside_v: Option<LineSource>,
}
