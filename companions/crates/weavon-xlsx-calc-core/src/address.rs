use std::fmt;

/// The number of rows of a worksheet.
pub const MAX_ROWS: u32 = 1_048_576;
/// The number of columns of a worksheet.
pub const MAX_COLS: u32 = 16_384;

/// A worksheet of a [`Workbook`](crate::Workbook), in the order of the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SheetId(pub(crate) u32);

/// The position of a cell. Rows and columns count from 0, so `A1` is `(0, 0)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPos {
    /// The row.
    pub row: u32,
    /// The column.
    pub col: u32,
}

impl CellPos {
    /// Makes a position from a row and a column that count from 0.
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }

    /// Reads a reference such as `B7` or `$B$7`.
    pub fn parse(text: &str) -> Option<Self> {
        parse_cell(text).map(|(pos, _, _)| pos)
    }

    pub(crate) fn in_sheet(self) -> bool {
        self.row < MAX_ROWS && self.col < MAX_COLS
    }
}

impl fmt::Display for CellPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", column_name(self.col), u64::from(self.row) + 1)
    }
}

/// A rectangle of cells on one sheet, or on a run of sheets for a 3D reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) sheet: u32,
    pub(crate) last_sheet: u32,
    pub(crate) first: CellPos,
    pub(crate) last: CellPos,
}

impl Area {
    pub(crate) fn cell(sheet: u32, pos: CellPos) -> Self {
        Self::span(sheet, pos, pos)
    }

    /// The smallest rectangle on `sheet` that holds both corners.
    pub(crate) fn span(sheet: u32, a: CellPos, b: CellPos) -> Self {
        Self {
            sheet,
            last_sheet: sheet,
            first: CellPos::new(a.row.min(b.row), a.col.min(b.col)),
            last: CellPos::new(a.row.max(b.row), a.col.max(b.col)),
        }
    }

    pub(crate) fn rows(&self) -> u32 {
        self.last.row - self.first.row + 1
    }

    pub(crate) fn cols(&self) -> u32 {
        self.last.col - self.first.col + 1
    }

    pub(crate) fn is_cell(&self) -> bool {
        self.first == self.last && self.sheet == self.last_sheet
    }

    pub(crate) fn intersect(&self, other: &Self) -> Option<Self> {
        let first = CellPos::new(
            self.first.row.max(other.first.row),
            self.first.col.max(other.first.col),
        );
        let last = CellPos::new(
            self.last.row.min(other.last.row),
            self.last.col.min(other.last.col),
        );
        let same_sheet = self.sheet == other.sheet && self.last_sheet == other.last_sheet;
        (same_sheet && first.row <= last.row && first.col <= last.col).then_some(Self {
            first,
            last,
            ..*self
        })
    }
}

/// Returns the letters of a column, for example `AB` for 27.
pub(crate) fn column_name(col: u32) -> String {
    let mut letters = Vec::new();
    let mut rest = u64::from(col) + 1;
    while rest > 0 {
        let digit = (rest - 1) % 26;
        letters.push(char::from(b'A' + digit as u8));
        rest = (rest - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// Reads `$A` or `XFD`. Returns the column and whether it is absolute.
pub(crate) fn parse_column(text: &str) -> Option<(u32, bool)> {
    let letters = text.strip_prefix('$').unwrap_or(text);
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut col = 0;
    for byte in letters.bytes() {
        if !byte.is_ascii_alphabetic() {
            return None;
        }
        col = col * 26 + u32::from(byte.to_ascii_uppercase() - b'A') + 1;
    }
    (col <= MAX_COLS).then_some((col - 1, letters.len() < text.len()))
}

/// Reads `$7` or `7`. Returns the row and whether it is absolute.
pub(crate) fn parse_row(text: &str) -> Option<(u32, bool)> {
    let digits = text.strip_prefix('$').unwrap_or(text);
    let numeric = !digits.is_empty() && digits.len() <= 7;
    if !numeric || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let row: u32 = digits.parse().ok()?;
    (1..=MAX_ROWS)
        .contains(&row)
        .then(|| (row - 1, digits.len() < text.len()))
}

/// Reads `$B$7`. Returns the position and whether its row and column are absolute.
pub(crate) fn parse_cell(text: &str) -> Option<(CellPos, bool, bool)> {
    let split = text
        .bytes()
        .enumerate()
        .skip(1)
        .find(|(_, byte)| *byte == b'$' || byte.is_ascii_digit())?
        .0;
    let (col, col_absolute) = parse_column(text.get(..split)?)?;
    let (row, row_absolute) = parse_row(text.get(split..)?)?;
    Some((CellPos::new(row, col), row_absolute, col_absolute))
}
