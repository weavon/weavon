use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;

const LAST_COLUMN: u32 = 16_384;
const LAST_ROW: u32 = 1_048_576;

/// A place in a file, written `PATH#PART`.
///
/// The file prefix preserves escapes so it matches the revision source ID.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Locator {
    path: String,
    part: Part,
}

/// The part of a locator, after the `#`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Part {
    /// `pN`, a page.
    Page(NonZeroU32),
    /// `pN/bM`, a block of a page.
    PageBlock(NonZeroU32, NonZeroU32),
    /// `bM`, a block of a document with no fixed pages.
    Block(NonZeroU32),
    /// `hNUMBER`, a numbered heading.
    Heading(Vec<NonZeroU32>),
    /// `SHEET/CELL`, one cell of a spreadsheet.
    Cell(SheetName, Cell),
    /// `SHEET/CELL:CELL`, a range of a spreadsheet.
    Range(SheetName, Cell, Cell),
}

/// The name of a sheet. It is not empty and has none of `\ / ? * [ ] :`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SheetName(String);

/// One cell from `A1` to `XFD1048576`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    column: u32,
    row: u32,
}

/// A text that is not a valid locator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LocatorError {
    /// The locator has a control character.
    ControlCharacter,
    /// The locator does not have exactly one `#`.
    HashCount,
    /// The path is empty.
    EmptyPath,
    /// The part has none of the known forms.
    UnknownPart,
    /// The sheet name is empty or has a character that a sheet cannot have.
    SheetName,
    /// The cell is not from `A1` to `XFD1048576`.
    Cell,
    /// The first cell of the range is not its top-left cell.
    ReversedRange,
    /// The locator names a range or a part that is not a cell.
    NotASingleCell,
}

impl fmt::Display for LocatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LocatorError::ControlCharacter => "A locator has no control character",
            LocatorError::HashCount => "A locator has exactly one `#`",
            LocatorError::EmptyPath => "A locator has a path before the `#`",
            LocatorError::UnknownPart => {
                "A part is `pN`, `pN/bM`, `bM`, `hNUMBER`, `SHEET/CELL` or `SHEET/CELL:CELL`"
            }
            LocatorError::SheetName => r"A sheet name is not empty and has none of `\ / ? * [ ] :`",
            LocatorError::Cell => "A cell is from `A1` to `XFD1048576`",
            LocatorError::ReversedRange => "The first cell of a range is its top-left cell",
            LocatorError::NotASingleCell => "The locator does not name exactly one cell",
        })
    }
}

impl std::error::Error for LocatorError {}

impl Locator {
    /// Returns the file prefix exactly as it appears before `#`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the part.
    pub const fn part(&self) -> &Part {
        &self.part
    }
}

impl FromStr for Locator {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.contains(is_control) {
            return Err(LocatorError::ControlCharacter);
        }
        let (path, part) = text.split_once('#').ok_or(LocatorError::HashCount)?;
        if part.contains('#') {
            return Err(LocatorError::HashCount);
        }
        if path.is_empty() {
            return Err(LocatorError::EmptyPath);
        }
        Ok(Locator {
            path: path.to_owned(),
            part: part.parse()?,
        })
    }
}

impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.path, self.part)
    }
}

impl FromStr for Part {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if let Some(part) = numbered_part(text) {
            return Ok(part);
        }
        let (sheet, cells) = text.split_once('/').ok_or(LocatorError::UnknownPart)?;
        let sheet = sheet.parse()?;
        let Some((first, last)) = cells.split_once(':') else {
            return Ok(Part::Cell(sheet, cells.parse()?));
        };
        let (first, last): (Cell, Cell) = (first.parse()?, last.parse()?);
        if first.column > last.column || first.row > last.row {
            return Err(LocatorError::ReversedRange);
        }
        Ok(Part::Range(sheet, first, last))
    }
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Part::Page(page) => write!(f, "p{page}"),
            Part::PageBlock(page, block) => write!(f, "p{page}/b{block}"),
            Part::Block(block) => write!(f, "b{block}"),
            Part::Heading(numbers) => {
                f.write_str("h")?;
                for (index, number) in numbers.iter().enumerate() {
                    write!(f, "{}{number}", if index > 0 { "." } else { "" })?;
                }
                Ok(())
            }
            Part::Cell(sheet, cell) => write!(f, "{sheet}/{cell}"),
            Part::Range(sheet, first, last) => write!(f, "{sheet}/{first}:{last}"),
        }
    }
}

impl FromStr for SheetName {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() || text.contains(|c| is_control(c) || r"\/?*[]:".contains(c)) {
            return Err(LocatorError::SheetName);
        }
        Ok(SheetName(unescape(text)))
    }
}

impl fmt::Display for SheetName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&escape(&self.0))
    }
}

impl FromStr for Cell {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let split = text
            .find(|c: char| !c.is_ascii_uppercase())
            .ok_or(LocatorError::Cell)?;
        let (letters, digits) = text.split_at(split);
        if !(1..=3).contains(&letters.len()) {
            return Err(LocatorError::Cell);
        }
        let column = letters
            .bytes()
            .fold(0, |column, b| column * 26 + u32::from(b - b'A') + 1);
        let row = positive(digits).ok_or(LocatorError::Cell)?.get();
        if column > LAST_COLUMN || row > LAST_ROW {
            return Err(LocatorError::Cell);
        }
        Ok(Cell { column, row })
    }
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut letters = Vec::new();
        let mut rest = self.column;
        while rest > 0 {
            letters.push(char::from(b'A' + ((rest - 1) % 26) as u8));
            rest = (rest - 1) / 26;
        }
        letters.iter().rev().try_for_each(|c| write!(f, "{c}"))?;
        write!(f, "{}", self.row)
    }
}

/// The locator of exactly one spreadsheet cell, written `PATH#SHEET/CELL`.
///
/// A range such as `B5:F900` or `B5:B5` is not a cell, so an edit that takes
/// this type cannot write to more than one cell.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SingleCellRef(Locator);

impl SingleCellRef {
    /// Returns the locator.
    pub const fn locator(&self) -> &Locator {
        &self.0
    }
}

impl TryFrom<Locator> for SingleCellRef {
    type Error = LocatorError;

    fn try_from(locator: Locator) -> Result<Self, Self::Error> {
        match locator.part {
            Part::Cell(..) => Ok(SingleCellRef(locator)),
            _ => Err(LocatorError::NotASingleCell),
        }
    }
}

impl FromStr for SingleCellRef {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse::<Locator>()?.try_into()
    }
}

fn numbered_part(text: &str) -> Option<Part> {
    if let Some(numbers) = text.strip_prefix('h') {
        let numbers: Option<Vec<_>> = numbers.split('.').map(positive).collect();
        return numbers.map(Part::Heading);
    }
    if let Some(block) = text.strip_prefix('b') {
        return positive(block).map(Part::Block);
    }
    let page = text.strip_prefix('p')?;
    match page.split_once("/b") {
        Some((page, block)) => Some(Part::PageBlock(positive(page)?, positive(block)?)),
        None => positive(page).map(Part::Page),
    }
}

fn positive(text: &str) -> Option<NonZeroU32> {
    let digits = text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0');
    digits.then(|| text.parse().ok()).flatten()
}

fn is_control(c: char) -> bool {
    c.is_ascii_control()
}

fn unescape(text: &str) -> String {
    text.replace("%23", "#").replace("%25", "%")
}

fn escape(text: &str) -> String {
    text.replace('%', "%25").replace('#', "%23")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_prints_the_text_that_it_reads() {
        for text in [
            "w9.pdf#p1",
            "w9.pdf#p1/b14",
            "msa.docx#b12",
            "rule.md#h3.2.1",
            "book.xlsx#Data/B5",
            "book.xlsx#Data/B5:F900",
            "book.xlsx#Q%23 100%25/XFD1048576",
            "a%2523.md#b1",
        ] {
            let printed = text.parse::<Locator>().map(|locator| locator.to_string());
            assert_eq!(printed.as_deref(), Ok(text));
        }
    }

    #[test]
    fn invalid_locators_have_a_cause() {
        for (text, error) in [
            ("w9.pdf", LocatorError::HashCount),
            ("a#b1#b2", LocatorError::HashCount),
            ("#b1", LocatorError::EmptyPath),
            ("a\n#b1", LocatorError::ControlCharacter),
            ("a#p0", LocatorError::UnknownPart),
            ("a#b01", LocatorError::UnknownPart),
            ("a#h1.", LocatorError::UnknownPart),
            ("a#b99999999999", LocatorError::UnknownPart),
            ("a#Sheet1!A1:B2", LocatorError::UnknownPart),
            ("a#/A1", LocatorError::SheetName),
            ("a#S*/A1", LocatorError::SheetName),
            ("a#S/a1", LocatorError::Cell),
            ("a#S/A0", LocatorError::Cell),
            ("a#S/XFE1", LocatorError::Cell),
            ("a#S/A1048577", LocatorError::Cell),
            ("a#S/A1:B2:C3", LocatorError::Cell),
            ("a#S/B2:A1", LocatorError::ReversedRange),
        ] {
            assert_eq!(text.parse::<Locator>(), Err(error), "{text}");
        }
    }

    #[test]
    fn a_single_cell_is_not_a_range_or_a_block() {
        assert!("sheet.xlsx#Data/B5".parse::<SingleCellRef>().is_ok());
        for text in [
            "sheet.xlsx#Data/B5:F900",
            "sheet.xlsx#Data/B5:B5",
            "notes.md#b5",
        ] {
            assert_eq!(
                text.parse::<SingleCellRef>(),
                Err(LocatorError::NotASingleCell)
            );
        }
    }
}
