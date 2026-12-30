//! Cells and ranges of a sheet.

use std::fmt;
use std::str::FromStr;

/// The last row of a sheet, from 0.
pub const LAST_ROW: u32 = 1_048_575;
/// The last column of a sheet, `XFD`, from 0.
pub const LAST_COLUMN: u32 = 16_383;

/// The place of a cell. The order is by row, then by column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPos {
    row: u32,
    column: u32,
}

impl CellPos {
    /// Returns the place at a row and a column, from 0, or `None` when the
    /// sheet has no such cell.
    pub fn new(row: u32, column: u32) -> Option<Self> {
        (row <= LAST_ROW && column <= LAST_COLUMN).then_some(Self { row, column })
    }

    /// Returns the row, from 0.
    pub const fn row(self) -> u32 {
        self.row
    }

    /// Returns the column, from 0.
    pub const fn column(self) -> u32 {
        self.column
    }
}

impl fmt::Display for CellPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut letters = Vec::new();
        let mut rest = self.column + 1;
        while rest > 0 {
            letters.push(char::from(b'A' + ((rest - 1) % 26) as u8));
            rest = (rest - 1) / 26;
        }
        letters.iter().rev().try_for_each(|c| write!(f, "{c}"))?;
        write!(f, "{}", self.row + 1)
    }
}

/// The text is not a cell from `A1` to `XFD1048576`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCell;

impl fmt::Display for InvalidCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A cell is a reference from A1 to XFD1048576")
    }
}

impl std::error::Error for InvalidCell {}

impl FromStr for CellPos {
    type Err = InvalidCell;

    /// Reads `B7`. The dollar signs of `$B$7` are ignored.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match Axis::parse(text) {
            Some(Axis::Cell(pos)) => Ok(pos),
            _ => Err(InvalidCell),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Cell(CellPos),
    Column(u32),
    Row(u32),
}

impl Axis {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix('$').unwrap_or(text);
        let split = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (letters, rest) = rest.split_at(split);
        if letters.is_empty() {
            return row_index(rest).map(Self::Row);
        }
        let column = column_index(letters)?;
        if rest.is_empty() {
            return Some(Self::Column(column));
        }
        let row = row_index(rest.strip_prefix('$').unwrap_or(rest))?;
        CellPos::new(row, column).map(Self::Cell)
    }
}

fn column_index(letters: &str) -> Option<u32> {
    if letters.len() > 3 {
        return None;
    }
    let column = letters.bytes().fold(0, |column, byte| {
        column * 26 + u32::from(byte.to_ascii_uppercase() - b'A') + 1
    });
    (column - 1 <= LAST_COLUMN).then_some(column - 1)
}

fn row_index(digits: &str) -> Option<u32> {
    if digits.starts_with('0') || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let row = digits.parse::<u32>().ok()?.checked_sub(1)?;
    (row <= LAST_ROW).then_some(row)
}

/// A cell on a named sheet. It shows as `SHEET/CELL`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellAddress {
    /// The name of the sheet.
    pub sheet: String,
    /// The place on the sheet.
    pub pos: CellPos,
}

impl CellAddress {
    /// Returns the address of a cell on `sheet`.
    pub fn new(sheet: impl Into<String>, pos: CellPos) -> Self {
        Self {
            sheet: sheet.into(),
            pos,
        }
    }
}

impl fmt::Display for CellAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.sheet, self.pos)
    }
}

/// One cell or one range that a formula names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reference {
    /// The sheet that the formula names, or `None` for its own sheet.
    pub sheet: Option<String>,
    /// The top left cell.
    pub first: CellPos,
    /// The bottom right cell.
    pub last: CellPos,
}

impl Reference {
    /// Returns the cell when the reference holds only one.
    pub fn single_cell(&self) -> Option<CellPos> {
        (self.first == self.last).then_some(self.first)
    }

    pub(crate) fn between(a: Axis, b: Axis) -> Option<(CellPos, CellPos)> {
        let ((top, left), (bottom, right)) = match (a, b) {
            (Axis::Cell(a), Axis::Cell(b)) => ((a.row, a.column), (b.row, b.column)),
            (Axis::Column(a), Axis::Column(b)) => ((0, a), (LAST_ROW, b)),
            (Axis::Row(a), Axis::Row(b)) => ((a, 0), (b, LAST_COLUMN)),
            _ => return None,
        };
        Some((
            CellPos::new(top.min(bottom), left.min(right))?,
            CellPos::new(top.max(bottom), left.max(right))?,
        ))
    }
}
