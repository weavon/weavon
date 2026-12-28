//! The locators of `docs/adr/0002-locators.md`.
//!
//! A locator is `PATH#PART`. It names one part of a document, for example
//! a page, a block, the section of a numbered heading, or a cell range.
//! [`Loc`] reads a command argument by rule 5 of the record. An argument
//! with a `#` is a [`Locator`], and an argument with no `#` is a plain path.
//!
//! ```
//! use weavon_core::locator::{FormatFamily, Loc, Locator};
//!
//! let locator: Locator = "report.pdf#page=12&zoom=50".parse()?;
//! assert_eq!(locator.to_string(), "report.pdf#p12");
//! assert!(locator.part().check_family(FormatFamily::FixedPages).is_ok());
//! assert!(locator.part().check_family(FormatFamily::Flow).is_err());
//!
//! let plain: Loc = "note%230.pdf".parse()?;
//! assert!(matches!(&plain, Loc::Path(path) if path.as_str() == "note%230.pdf"));
//! # Ok::<(), weavon_core::locator::LocatorError>(())
//! ```

use std::fmt::{self, Write as _};
use std::num::{NonZeroU16, NonZeroU32};
use std::str::FromStr;

/// A command argument that names a place in the input. It is the `loc` of
/// a diagnostic in `docs/adr/0011-errors.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Loc {
    /// A plain path.
    Path(PlainPath),
    /// A locator.
    Locator(Locator),
}

/// A command argument with no `#`. Weavon never decodes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlainPath(String);

impl PlainPath {
    /// Returns the plain path `path`, or `None` when it holds a `#`.
    pub fn new(path: impl Into<String>) -> Option<Self> {
        let path = path.into();
        (!path.contains('#')).then_some(PlainPath(path))
    }

    /// Returns the path.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Splits an encoded locator once or combines a literal path with a selector.
///
/// # Errors
///
/// A locator and a separate selector cannot name the same input.
pub fn parse_locator(path: &str, at: Option<&str>) -> Result<(String, Option<Part>), LocatorError> {
    if path.contains('#') {
        if at.is_some() {
            return Err(LocatorError::HashCount { count: 2 });
        }
        let Locator { path, part } = path.parse()?;
        return Ok((path, Some(part)));
    }
    let Some(at) = at else {
        return Ok((path.to_owned(), None));
    };
    if at.contains('#') {
        return Err(LocatorError::HashCount { count: 2 });
    }
    if at.chars().any(is_locator_control) {
        return Err(LocatorError::ControlCharacter);
    }
    let Locator { path, part } = Locator::new(path, parse_part(at)?)?;
    Ok((path, Some(part)))
}

impl FromStr for Loc {
    type Err = LocatorError;

    /// Reads an argument with a `#` as a locator, and an argument with no
    /// `#` as a plain path.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match PlainPath::new(text) {
            Some(path) => Ok(Loc::Path(path)),
            None => text.parse().map(Loc::Locator),
        }
    }
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Loc::Path(path) => f.write_str(path.as_str()),
            Loc::Locator(locator) => locator.fmt(f),
        }
    }
}

/// A locator `PATH#PART`.
///
/// The path is decoded. `%23` in the text is `#` in the path, and `%25` is
/// `%`. [`Display`](fmt::Display) prints the canonical form, with each `#`
/// and `%` of a name escaped and `page=N` as `pN`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Locator {
    path: String,
    part: Part,
}

impl Locator {
    /// Makes a locator from a decoded path and a part.
    ///
    /// # Errors
    ///
    /// The path is empty or holds a control character.
    pub fn new(path: impl Into<String>, part: Part) -> Result<Self, LocatorError> {
        let path = path.into();
        if path.is_empty() {
            return Err(LocatorError::EmptyPath);
        }
        if path.chars().any(is_locator_control) {
            return Err(LocatorError::ControlCharacter);
        }
        Ok(Locator { path, part })
    }

    /// Returns the decoded path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the part.
    pub fn part(&self) -> &Part {
        &self.part
    }
}

impl FromStr for Locator {
    type Err = LocatorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.chars().any(is_locator_control) {
            return Err(LocatorError::ControlCharacter);
        }
        let mut pieces = text.split('#');
        let (Some(path), Some(part), None) = (pieces.next(), pieces.next(), pieces.next()) else {
            return Err(LocatorError::HashCount {
                count: text.matches('#').count(),
            });
        };
        if path.is_empty() {
            return Err(LocatorError::EmptyPath);
        }
        Ok(Locator {
            path: unescape_name(path),
            part: parse_part(part)?,
        })
    }
}

impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", EscapedName(&self.path), self.part)
    }
}

/// The part of a locator, after the `#`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Part {
    /// `pN`, page `N` of a format with fixed pages.
    Page {
        /// The position of the page in the file.
        page: PageNo,
    },
    /// `pN/bM`, block `M` on page `N`.
    Block {
        /// The position of the page in the file.
        page: PageNo,
        /// The block on the page.
        block: BlockNo,
    },
    /// `bM`, block `M` of the whole document of a flow format.
    DocBlock {
        /// The top-level block, in reading order.
        block: BlockNo,
    },
    /// `hNUMBER`, the section of the heading or the clause with a number.
    Heading {
        /// The number that the heading shows.
        clause: Clause,
    },
    /// `SHEET/CELL:CELL`, a cell range on a sheet.
    Range {
        /// The range.
        range: CellRange,
    },
}

/// The format families of rules 9, 10 and 22 of the locator record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FormatFamily {
    /// A format with fixed pages, which is PDF, and PPTX with one page for
    /// each slide.
    FixedPages,
    /// A format with no fixed pages that is not a spreadsheet, for example
    /// Markdown, HTML, DOCX, ODT, EPUB, CSV and JSON Lines.
    Flow,
    /// A spreadsheet, which is XLSX or ODS.
    Spreadsheet,
}

impl Part {
    /// Checks that the part is valid on a format of `family`.
    ///
    /// # Errors
    ///
    /// The family has no part of this form, for example a page of a DOCX
    /// file or a block of a spreadsheet. The error names the form to use.
    pub fn check_family(&self, family: FormatFamily) -> Result<(), LocatorError> {
        use FormatFamily::{FixedPages, Flow, Spreadsheet};
        match (self, family) {
            (Part::Page { .. } | Part::Block { .. }, FixedPages)
            | (Part::DocBlock { .. }, Flow)
            | (Part::Heading { .. }, FixedPages | Flow)
            | (Part::Range { .. }, Spreadsheet) => Ok(()),
            (Part::Page { .. } | Part::Block { .. }, _) => Err(LocatorError::NoPages(family)),
            (Part::DocBlock { .. }, _) => Err(LocatorError::NoDocBlocks(family)),
            (Part::Heading { .. }, _) => Err(LocatorError::NoHeadings),
            (Part::Range { .. }, _) => Err(LocatorError::NoCells),
        }
    }
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Part::Page { page } => write!(f, "p{page}"),
            Part::Block { page, block } => write!(f, "p{page}/b{block}"),
            Part::DocBlock { block } => write!(f, "b{block}"),
            Part::Heading { clause } => write!(f, "h{clause}"),
            Part::Range { range } => range.fmt(f),
        }
    }
}

/// A page position, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageNo(NonZeroU32);

impl PageNo {
    /// Returns the page position `number`, or `None` for 0.
    pub const fn new(number: u32) -> Option<Self> {
        match NonZeroU32::new(number) {
            Some(number) => Some(PageNo(number)),
            None => None,
        }
    }

    /// Returns the number.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for PageNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A block number, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockNo(NonZeroU32);

impl BlockNo {
    /// Returns the block number `number`, or `None` for 0.
    pub const fn new(number: u32) -> Option<Self> {
        match NonZeroU32::new(number) {
            Some(number) => Some(BlockNo(number)),
            None => None,
        }
    }

    /// Returns the number.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for BlockNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A column of a sheet, from 1 (`A`) to 16384 (`XFD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColNo(NonZeroU16);

impl ColNo {
    /// The last column, `XFD`.
    pub const MAX: u16 = 16_384;

    /// Returns the column `number`, or `None` outside 1 to [`ColNo::MAX`].
    pub const fn new(number: u16) -> Option<Self> {
        match NonZeroU16::new(number) {
            Some(column) if number <= Self::MAX => Some(ColNo(column)),
            _ => None,
        }
    }

    /// Returns the number.
    pub const fn get(self) -> u16 {
        self.0.get()
    }
}

impl fmt::Display for ColNo {
    /// Writes the column letters, for example `XFD` for 16384.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut rest = u32::from(self.get());
        let mut letters = Vec::with_capacity(3);
        while rest > 0 {
            rest -= 1;
            letters.push(char::from(b'A' + (rest % 26) as u8));
            rest /= 26;
        }
        letters
            .iter()
            .rev()
            .try_for_each(|&letter| f.write_char(letter))
    }
}

/// A row of a sheet, from 1 to 1048576.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowNo(NonZeroU32);

impl RowNo {
    /// The last row.
    pub const MAX: u32 = 1_048_576;

    /// Returns the row `number`, or `None` outside 1 to [`RowNo::MAX`].
    pub const fn new(number: u32) -> Option<Self> {
        match NonZeroU32::new(number) {
            Some(row) if number <= Self::MAX => Some(RowNo(row)),
            _ => None,
        }
    }

    /// Returns the number.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for RowNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One cell, for example `B4`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    /// The column.
    pub col: ColNo,
    /// The row.
    pub row: RowNo,
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.col, self.row)
    }
}

/// The name of a sheet. It has at least one character, and no control
/// character and no `\ / ? * [ ] :`. It can hold `#` and `%`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SheetName(String);

impl SheetName {
    /// Returns the sheet name `name`, as the spreadsheet stores it.
    ///
    /// # Errors
    ///
    /// The name is empty, or holds a character that a sheet name cannot
    /// hold.
    pub fn new(name: impl Into<String>) -> Result<Self, LocatorError> {
        let name = name.into();
        if name.is_empty() {
            return Err(LocatorError::EmptySheet);
        }
        if name.chars().any(is_locator_control) {
            return Err(LocatorError::ControlCharacter);
        }
        if let Some(c) = name.chars().find(|c| r"\/?*[]:".contains(*c)) {
            return Err(LocatorError::SheetCharacter(c));
        }
        Ok(SheetName(name))
    }

    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The number of a heading or a clause, for example `4.2`. It has at least
/// one part, and each part counts from 1.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Clause(Vec<NonZeroU32>);

impl Clause {
    /// Returns the clause with the parts `parts`, or `None` when there is no
    /// part.
    pub fn new(parts: Vec<NonZeroU32>) -> Option<Self> {
        (!parts.is_empty()).then_some(Clause(parts))
    }

    /// Returns the parts, for example `[4, 2]` for `4.2`.
    pub fn parts(&self) -> &[NonZeroU32] {
        &self.0
    }
}

impl fmt::Display for Clause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, part) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_char('.')?;
            }
            part.fmt(f)?;
        }
        Ok(())
    }
}

/// A cell range on a sheet. The first cell is the top-left cell, and the
/// second cell is the bottom-right cell.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CellRange {
    sheet: SheetName,
    from: Cell,
    to: Cell,
}

impl CellRange {
    /// Returns the range from `from` to `to` on `sheet`.
    ///
    /// # Errors
    ///
    /// `from` is not the top-left cell of the range.
    pub fn new(sheet: SheetName, from: Cell, to: Cell) -> Result<Self, LocatorError> {
        if from.col > to.col || from.row > to.row {
            return Err(LocatorError::ReversedRange);
        }
        Ok(CellRange { sheet, from, to })
    }

    /// Returns the sheet.
    pub fn sheet(&self) -> &SheetName {
        &self.sheet
    }

    /// Returns the top-left cell.
    pub fn from(&self) -> Cell {
        self.from
    }

    /// Returns the bottom-right cell.
    pub fn to(&self) -> Cell {
        self.to
    }
}

impl fmt::Display for CellRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}:{}",
            EscapedName(&self.sheet.0),
            self.from,
            self.to
        )
    }
}

/// Why a text is not a locator, or why a part is not valid on a format.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LocatorError {
    /// The locator holds a control character, U+0000 to U+001F or U+007F.
    ControlCharacter,
    /// The locator holds no `#`, or more than one.
    HashCount {
        /// The number of `#`.
        count: usize,
    },
    /// The path before the `#` is empty.
    EmptyPath,
    /// The part after the `#` is empty.
    EmptyPart,
    /// The part has none of the forms of the grammar.
    UnknownForm,
    /// The part starts with `P`, `B` or `H` and a digit.
    UpperCaseForm,
    /// A number has a digit that is not an ASCII digit.
    NonAsciiDigit,
    /// A number starts with `0`.
    LeadingZero,
    /// A number is larger than 4294967295.
    NumberTooLarge,
    /// The page number is 0.
    PageZero,
    /// The block number is 0.
    BlockZero,
    /// `page=N` has `/` after it.
    PageParameterWithBlock,
    /// A parameter after `&` of `page=N` is empty or holds a character
    /// that `pdf-param-char` of the locator grammar does not allow.
    PageParameter,
    /// The clause number holds a character that is not a digit or a dot.
    ClauseCharacter,
    /// The clause number has no number between two dots, or before its
    /// first dot.
    ClauseEmptyPart,
    /// The clause number ends with a dot.
    ClauseTrailingDot,
    /// A part of the clause number is 0.
    ClausePartZero,
    /// The range uses `!` between the sheet and the cells.
    RangeUsesBang {
        /// The same range with `/`, when that range is valid.
        corrected: Option<Part>,
    },
    /// The sheet name is empty.
    EmptySheet,
    /// The sheet name holds a character that a sheet name cannot hold.
    SheetCharacter(char),
    /// A cell has no column or no row, or a different form.
    CellForm,
    /// A cell has a `$`.
    CellDollar,
    /// A column has a lower-case letter.
    LowerCaseColumn,
    /// A column is after `XFD`.
    ColumnTooLarge,
    /// A row number is 0.
    RowZero,
    /// A row number is larger than 1048576.
    RowTooLarge,
    /// The first cell of a range is not its top-left cell.
    ReversedRange,
    /// A page form on a format of a family with no fixed pages.
    NoPages(FormatFamily),
    /// `bM` on a format of a family that is not a flow format.
    NoDocBlocks(FormatFamily),
    /// `hNUMBER` on a spreadsheet.
    NoHeadings,
    /// A cell range on a format that is not a spreadsheet.
    NoCells,
}

impl fmt::Display for LocatorError {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use FormatFamily::Spreadsheet;
        match self {
            LocatorError::ControlCharacter => {
                fmt_cold!(f, "A locator holds no control character")
            }
            LocatorError::HashCount { count: 0 } => {
                fmt_cold!(f, "A locator holds one `#` between the path and the part")
            }
            LocatorError::HashCount { .. } => fmt_cold!(
                f,
                "A locator holds exactly one `#`. Write `#` in a name as `%23`"
            ),
            LocatorError::EmptyPath => fmt_cold!(f, "A locator has a path before the `#`"),
            LocatorError::EmptyPart => fmt_cold!(f, "Not a valid part. The part is empty"),
            LocatorError::UnknownForm => fmt_cold!(
                f,
                "Not a valid part. Use `pN`, `pN/bM`, `bM`, `hNUMBER`, `SHEET/CELL` or `SHEET/CELL:CELL`"
            ),
            LocatorError::UpperCaseForm => fmt_cold!(
                f,
                "Not a valid part. The forms `pN`, `bM` and `hNUMBER` use lower case"
            ),
            LocatorError::NonAsciiDigit => fmt_cold!(f, "A number has ASCII digits only"),
            LocatorError::LeadingZero => fmt_cold!(f, "A number has no leading zero"),
            LocatorError::NumberTooLarge => fmt_cold!(f, "A number is at most 4294967295"),
            LocatorError::PageZero => fmt_cold!(f, "Page numbers count from 1"),
            LocatorError::BlockZero => fmt_cold!(f, "Block numbers count from 1"),
            LocatorError::PageParameterWithBlock => {
                fmt_cold!(f, "`page=N` does not take `/bM`")
            }
            LocatorError::PageParameter => fmt_cold!(
                f,
                "Not a valid part. A parameter after `&` has letters, digits and `%=,.-` only"
            ),
            LocatorError::ClauseCharacter => fmt_cold!(
                f,
                "Not a valid part. A clause number has digits and dots only"
            ),
            LocatorError::ClauseEmptyPart => {
                fmt_cold!(f, "A clause number has a number before and after each dot")
            }
            LocatorError::ClauseTrailingDot => {
                fmt_cold!(f, "A clause number does not end with a dot")
            }
            LocatorError::ClausePartZero => {
                fmt_cold!(f, "Each part of a clause number starts at 1")
            }
            LocatorError::RangeUsesBang { corrected: None } => {
                fmt_cold!(f, "Not a valid part. A range uses `/`, not `!`")
            }
            LocatorError::RangeUsesBang {
                corrected: Some(part),
            } => fmt_say!(
                f,
                "Not a valid part. A range uses `/`, not `!`. Write `{}`",
                display: part
            ),
            LocatorError::EmptySheet => {
                fmt_cold!(f, "A sheet name has at least one character")
            }
            LocatorError::SheetCharacter(c) => {
                fmt_say!(f, "A sheet name holds no `{}`", display: c)
            }
            LocatorError::CellForm => {
                fmt_cold!(f, "A cell has a column and a row, for example `B4`")
            }
            LocatorError::CellDollar => fmt_cold!(f, "A cell has no `$`"),
            LocatorError::LowerCaseColumn => fmt_cold!(f, "Column letters are upper case"),
            LocatorError::ColumnTooLarge => fmt_cold!(f, "The last column is `XFD`"),
            LocatorError::RowZero => fmt_cold!(f, "Row numbers count from 1"),
            LocatorError::RowTooLarge => fmt_cold!(f, "The last row is 1048576"),
            LocatorError::ReversedRange => fmt_cold!(f, "The first cell is the top-left cell"),
            LocatorError::NoPages(Spreadsheet) => {
                fmt_cold!(f, "A spreadsheet has no fixed pages. Use `SHEET/CELL:CELL`")
            }
            LocatorError::NoPages(_) => {
                fmt_cold!(f, "This format has no fixed pages. Use `bM` or `hNUMBER`")
            }
            LocatorError::NoDocBlocks(Spreadsheet) => {
                fmt_cold!(f, "A spreadsheet has no `bM`. Use `SHEET/CELL:CELL`")
            }
            LocatorError::NoDocBlocks(_) => {
                fmt_cold!(f, "This format has fixed pages. Use `pN/bM`")
            }
            LocatorError::NoHeadings => {
                fmt_cold!(f, "A spreadsheet has no headings. Use `SHEET/CELL:CELL`")
            }
            LocatorError::NoCells => {
                fmt_cold!(f, "A cell range is valid only on a spreadsheet")
            }
        }
    }
}

impl std::error::Error for LocatorError {}

fn is_locator_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}')
}

fn unescape_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once('%') {
        out.push_str(head);
        if let Some(tail) = tail.strip_prefix("23") {
            out.push('#');
            rest = tail;
        } else if let Some(tail) = tail.strip_prefix("25") {
            out.push('%');
            rest = tail;
        } else {
            out.push('%');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

struct EscapedName<'a>(&'a str);

impl fmt::Display for EscapedName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|c| match c {
            '#' => f.write_str("%23"),
            '%' => f.write_str("%25"),
            c => f.write_char(c),
        })
    }
}

#[derive(Clone, Copy)]
enum NumberKind {
    Page,
    Block,
    ClausePart,
    Row,
}

impl NumberKind {
    fn zero(self) -> LocatorError {
        match self {
            NumberKind::Page => LocatorError::PageZero,
            NumberKind::Block => LocatorError::BlockZero,
            NumberKind::ClausePart => LocatorError::ClausePartZero,
            NumberKind::Row => LocatorError::RowZero,
        }
    }

    fn not_a_number(self) -> LocatorError {
        match self {
            NumberKind::Page | NumberKind::Block => LocatorError::UnknownForm,
            NumberKind::ClausePart => LocatorError::ClauseCharacter,
            NumberKind::Row => LocatorError::CellForm,
        }
    }

    fn too_large(self) -> LocatorError {
        match self {
            NumberKind::Row => LocatorError::RowTooLarge,
            _ => LocatorError::NumberTooLarge,
        }
    }
}

fn parse_number(text: &str, kind: NumberKind) -> Result<NonZeroU32, LocatorError> {
    if let Some(c) = text.chars().find(|c| !c.is_ascii_digit()) {
        return Err(if c.is_numeric() {
            LocatorError::NonAsciiDigit
        } else {
            kind.not_a_number()
        });
    }
    match text.as_bytes() {
        [] => Err(kind.not_a_number()),
        [b'0'] => Err(kind.zero()),
        [b'0', ..] => Err(LocatorError::LeadingZero),
        _ => text
            .parse::<u32>()
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or_else(|| kind.too_large()),
    }
}

fn parse_part(text: &str) -> Result<Part, LocatorError> {
    if text.is_empty() {
        return Err(LocatorError::EmptyPart);
    }
    if text.contains(':') {
        return parse_range(text).map(|range| Part::Range { range });
    }
    if let Some(rest) = text.strip_prefix("page=") {
        return parse_page_parameter(rest);
    }
    let mut chars = text.chars();
    if let (Some('P' | 'B' | 'H'), Some(second)) = (chars.next(), chars.next())
        && second.is_ascii_digit()
    {
        return Err(LocatorError::UpperCaseForm);
    }
    if let Some((page, block)) = text.split_once('/') {
        let (Some(page), Some(block)) = (page.strip_prefix('p'), block.strip_prefix('b')) else {
            return parse_cell_part(text);
        };
        return Ok(Part::Block {
            page: PageNo(parse_number(page, NumberKind::Page)?),
            block: BlockNo(parse_number(block, NumberKind::Block)?),
        });
    }
    if let Some(page) = text.strip_prefix('p') {
        return Ok(Part::Page {
            page: PageNo(parse_number(page, NumberKind::Page)?),
        });
    }
    if let Some(block) = text.strip_prefix('b') {
        return Ok(Part::DocBlock {
            block: BlockNo(parse_number(block, NumberKind::Block)?),
        });
    }
    match text.strip_prefix('h') {
        Some(clause) if !clause.is_empty() => Ok(Part::Heading {
            clause: parse_clause(clause)?,
        }),
        _ => Err(LocatorError::UnknownForm),
    }
}

fn parse_page_parameter(text: &str) -> Result<Part, LocatorError> {
    let mut parameters = text.split('&');
    let page = parameters.next().unwrap_or_default();
    if page.contains('/') {
        return Err(LocatorError::PageParameterWithBlock);
    }
    let page = PageNo(parse_number(page, NumberKind::Page)?);
    let valid = |c: char| c.is_ascii_alphanumeric() || "%=,.-".contains(c);
    if parameters.any(|parameter| parameter.is_empty() || !parameter.chars().all(valid)) {
        return Err(LocatorError::PageParameter);
    }
    Ok(Part::Page { page })
}

fn parse_clause(text: &str) -> Result<Clause, LocatorError> {
    if text.ends_with('.') {
        return Err(LocatorError::ClauseTrailingDot);
    }
    let mut parts = Vec::new();
    for part in text.split('.') {
        if part.is_empty() {
            return Err(LocatorError::ClauseEmptyPart);
        }
        parts.push(parse_number(part, NumberKind::ClausePart)?);
    }
    Ok(Clause(parts))
}

fn parse_range(text: &str) -> Result<CellRange, LocatorError> {
    if let Some((sheet, cells)) = text.rsplit_once('/') {
        return parse_range_parts(sheet, cells);
    }
    match text.rsplit_once('!') {
        Some((sheet, cells)) => Err(LocatorError::RangeUsesBang {
            corrected: parse_range_parts(sheet, cells)
                .ok()
                .map(|range| Part::Range { range }),
        }),
        None => Err(LocatorError::UnknownForm),
    }
}

/// Parses `SHEET/CELL`, the short form of the range `SHEET/CELL:CELL` of one
/// cell. A cell starts with an upper-case letter, so `p1/B2` is a cell and
/// `p1/b2` is a block.
fn parse_cell_part(text: &str) -> Result<Part, LocatorError> {
    match text.rsplit_once('/') {
        Some((sheet, cell)) if cell.starts_with(|c: char| c.is_ascii_uppercase() || c == '$') => {
            let cell = parse_cell(cell)?;
            let range = CellRange::new(SheetName::new(unescape_name(sheet))?, cell, cell)?;
            Ok(Part::Range { range })
        }
        _ => Err(LocatorError::UnknownForm),
    }
}

fn parse_range_parts(sheet: &str, cells: &str) -> Result<CellRange, LocatorError> {
    let sheet = SheetName::new(unescape_name(sheet))?;
    let Some((from, to)) = cells.split_once(':') else {
        return Err(LocatorError::UnknownForm);
    };
    CellRange::new(sheet, parse_cell(from)?, parse_cell(to)?)
}

fn parse_cell(text: &str) -> Result<Cell, LocatorError> {
    if text.contains('$') {
        return Err(LocatorError::CellDollar);
    }
    let split = text
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (letters, digits) = text.split_at(split);
    if letters.is_empty() || digits.is_empty() {
        return Err(LocatorError::CellForm);
    }
    if letters.bytes().any(|b| b.is_ascii_lowercase()) {
        return Err(LocatorError::LowerCaseColumn);
    }
    let col = column(letters).ok_or(LocatorError::ColumnTooLarge)?;
    let row = parse_number(digits, NumberKind::Row)?;
    let row = RowNo::new(row.get()).ok_or(LocatorError::RowTooLarge)?;
    Ok(Cell { col, row })
}

fn column(letters: &str) -> Option<ColNo> {
    if letters.len() > 3 {
        return None;
    }
    letters
        .bytes()
        .try_fold(0u16, |number, letter| {
            letter
                .is_ascii_uppercase()
                .then(|| number * 26 + u16::from(letter - b'A' + 1))
        })
        .and_then(ColNo::new)
}
