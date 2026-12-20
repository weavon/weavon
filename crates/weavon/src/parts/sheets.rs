//! The cells of a spreadsheet, by rules 19 to 22 of ADR 0002.

use std::collections::{HashMap, HashSet};

use weavon_ast::{Block, Cell as TableCell, ColSpec, Row, Table, TableBody, TableHead};
use weavon_core::error::app_err_fmt;
use weavon_core::locator::{Cell, CellRange, ColNo, Part, RowNo, SheetName};
use weavon_core::shared::words_to_inlines;
use weavon_core::{Context, Result};

#[cfg(feature = "format-office")]
use super::is_ods_format;
use super::{PartError, PartText, shown};

/// The length limit of a part, which is the limit of a stored index.
pub const MAX_PART_BYTES: usize = 4096;

const MAX_NAME_BYTES: usize = MAX_PART_BYTES - "/XFD1048576:XFD1048576".len();
const MAX_SUFFIX_BYTES: usize = 32;

type Placed = (Cell, String);

/// A sheet with the cells that show text, in row order.
pub struct Sheet {
    name: SheetName,
    cells: Vec<Placed>,
}

/// Reads each sheet of the XLSX or ODS file `bytes`.
///
/// # Errors
///
/// The file is not valid, or it exceeds a limit of `context`.
pub fn read(format: &str, bytes: &[u8], context: &Context) -> Result<Vec<Sheet>> {
    sheets(cells(format, bytes, context)?)
}

#[cfg(feature = "format-office")]
fn cells(format: &str, bytes: &[u8], context: &Context) -> Result<Vec<(String, Vec<Placed>)>> {
    if is_ods_format(format) {
        weavon_odt::sheet_cells(bytes, context)
    } else {
        weavon_office::sheet_cells(bytes, context)
    }
}

#[cfg(not(feature = "format-office"))]
fn cells(format: &str, _: &[u8], _: &Context) -> Result<Vec<(String, Vec<Placed>)>> {
    Err(weavon_core::Error::UnknownReader(format.into()))
}

fn sheets(found: Vec<(String, Vec<Placed>)>) -> Result<Vec<Sheet>> {
    let mut used = HashSet::new();
    let mut next_numbers = HashMap::new();
    let keeps_name: Vec<bool> = found
        .iter()
        .map(|(name, _)| is_address_name(name) && used.insert(name.clone()))
        .collect();
    (1..)
        .zip(found.into_iter().zip(keeps_name))
        .map(|(number, ((name, cells), keeps_name))| {
            let name = if keeps_name {
                name
            } else {
                free_name(&name, number, &mut used, &mut next_numbers)
            };
            let name =
                SheetName::new(name).map_err(|error| app_err_fmt(format_args!("{error}")))?;
            Ok(Sheet { name, cells })
        })
        .collect()
}

/// A program other than Excel can store a name with a character that an
/// address cannot hold.
fn is_address_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(is_address_char)
        && name.chars().map(address_len).sum::<usize>() <= MAX_NAME_BYTES
}

fn is_address_char(c: char) -> bool {
    !c.is_control() && !r"\/?*[]:".contains(c)
}

fn address_len(c: char) -> usize {
    if matches!(c, '#' | '%') {
        "%23".len()
    } else {
        c.len_utf8()
    }
}

fn free_name(
    name: &str,
    number: usize,
    used: &mut HashSet<String>,
    next_numbers: &mut HashMap<String, usize>,
) -> String {
    let mut bytes = 0;
    let mut base: String = name
        .chars()
        .map(|c| if is_address_char(c) { c } else { '_' })
        .take_while(|&c| {
            bytes += address_len(c);
            bytes <= MAX_NAME_BYTES - MAX_SUFFIX_BYTES
        })
        .collect();
    if base.is_empty() {
        base = weavon_ast::join_text!("Sheet", number);
    }
    if used.insert(base.clone()) {
        return base;
    }
    let next = next_numbers.entry(base.clone()).or_default();
    *next = number.max(*next);
    loop {
        let name = weavon_ast::join_text!(base.as_str(), " (", *next, ")");
        *next += 1;
        if used.insert(name.clone()) {
            return name;
        }
    }
}

/// Returns the name of each sheet with text and its rows, with at most
/// `max_texts` texts. A large sheet gives more rows in one text.
pub fn row_texts(sheets: &[Sheet], max_texts: usize) -> Vec<PartText> {
    let rows = |sheet: &Sheet| by_row(&sheet.cells).count();
    let step = sheets
        .iter()
        .map(rows)
        .sum::<usize>()
        .div_ceil(max_texts / 2)
        .max(1);
    let mut texts = Vec::new();
    for sheet in sheets {
        texts.extend(heading(sheet));
        let rows: Vec<&[Placed]> = by_row(&sheet.cells).collect();
        for rows in rows.chunks(step) {
            let lines: Vec<String> = rows
                .iter()
                .map(|row| {
                    let texts: Vec<&str> = row.iter().map(|(_, text)| text.as_str()).collect();
                    texts.join("\t")
                })
                .collect();
            let cells = rows.iter().copied().flatten();
            texts.extend(part_text(sheet, cells, false, lines.join("\n")));
        }
    }
    texts
}

/// Returns the name of each sheet with text and its cells as one text.
///
/// # Errors
///
/// [`PartError::TooLarge`] for a sheet with more than `max_empty` empty cells
/// between its texts.
pub fn table_texts(
    sheets: &[Sheet],
    max_empty: usize,
) -> std::result::Result<Vec<PartText>, PartError> {
    let mut texts = Vec::new();
    for sheet in sheets {
        texts.extend(heading(sheet));
        texts.extend(table(sheet, &sheet.cells, max_empty)?);
    }
    Ok(texts)
}

/// Returns the cells of `range` as lines with tabs between the cells.
///
/// # Errors
///
/// [`PartError::Address`] for a sheet that the document does not have or a
/// range with no text, and [`PartError::TooLarge`] for a range with more than
/// `max_empty` empty cells between its texts.
pub fn select(
    path: &str,
    sheets: &[Sheet],
    range: &CellRange,
    max_empty: usize,
) -> std::result::Result<PartText, PartError> {
    let wanted = range.sheet();
    let Some(sheet) = sheets.iter().find(|sheet| sheet.name == *wanted) else {
        let names: Vec<&str> = sheets.iter().map(|sheet| sheet.name.as_str()).collect();
        return Err(PartError::Address(format!(
            "{} has no sheet {}. Its sheets are {}.",
            shown(path),
            wanted.as_str(),
            names.join(", ")
        )));
    };
    let cells: Vec<Placed> = sheet
        .cells
        .iter()
        .filter(|(cell, _)| holds(range, *cell))
        .cloned()
        .collect();
    if let Some(table) = table(sheet, &cells, max_empty)? {
        return Ok(table);
    }
    Err(PartError::Address(match sheet.used() {
        Some(used) => {
            format!("{range} holds no text. The cells with text are in {used}.")
        }
        None => format!(
            "{range} holds no text. The sheet {} has no text.",
            wanted.as_str()
        ),
    }))
}

impl Sheet {
    /// Returns the range of the cells with text.
    pub fn used(&self) -> Option<CellRange> {
        bounds(self, self.cells.iter())
    }

    /// Returns the sheet as a header and a table, as the XLSX reader does.
    ///
    /// # Errors
    ///
    /// The table has more empty cells than `empty_left`, which the function
    /// lowers.
    pub fn blocks(&self, empty_left: &mut usize) -> Result<Vec<Block>> {
        let name = words_to_inlines(self.name.as_str());
        let mut blocks = vec![Block::header(2, Default::default(), name)];
        let Some(used) = self.used() else {
            return Ok(blocks);
        };
        let columns = used.from().col.get()..=used.to().col.get();
        let height = (used.to().row.get() - used.from().row.get()) as usize + 1;
        let empty = height.saturating_mul(columns.len()) - self.cells.len();
        *empty_left = empty_left.checked_sub(empty).ok_or_else(|| {
            app_err_fmt(format_args!("{used} has more empty cells than the limit"))
        })?;
        let mut cells = self.cells.iter().peekable();
        let mut rows = (used.from().row.get()..=used.to().row.get()).map(|row| Row {
            cells: columns
                .clone()
                .map(|col| {
                    let here = |(cell, _): &&Placed| (cell.row.get(), cell.col.get()) == (row, col);
                    let text = cells.next_if(here).map(|(_, text)| words_to_inlines(text));
                    TableCell {
                        content: vec![Block::Plain(text.unwrap_or_default())],
                        ..TableCell::default()
                    }
                })
                .collect(),
            ..Row::default()
        });
        blocks.push(Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); columns.len()],
            head: TableHead {
                rows: rows.next().into_iter().collect(),
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                body: rows.collect(),
                ..TableBody::default()
            }],
            ..Table::default()
        })));
        Ok(blocks)
    }
}

/// Returns `true` when the two ranges have a cell in common.
pub fn overlap(a: &CellRange, b: &CellRange) -> bool {
    a.sheet() == b.sheet()
        && a.from().row <= b.to().row
        && b.from().row <= a.to().row
        && a.from().col <= b.to().col
        && b.from().col <= a.to().col
}

fn holds(range: &CellRange, cell: Cell) -> bool {
    (range.from().row..=range.to().row).contains(&cell.row)
        && (range.from().col..=range.to().col).contains(&cell.col)
}

fn by_row(cells: &[Placed]) -> impl Iterator<Item = &[Placed]> {
    cells.chunk_by(|(a, _), (b, _)| a.row == b.row)
}

fn bounds<'a>(sheet: &Sheet, cells: impl Iterator<Item = &'a Placed>) -> Option<CellRange> {
    let (from, to) = cells
        .map(|&(cell, _)| (cell, cell))
        .reduce(|(from, to), (cell, _)| {
            let corner = |pick_col: fn(ColNo, ColNo) -> ColNo,
                          pick_row: fn(RowNo, RowNo) -> RowNo,
                          at: Cell| Cell {
                col: pick_col(at.col, cell.col),
                row: pick_row(at.row, cell.row),
            };
            (
                corner(Ord::min, Ord::min, from),
                corner(Ord::max, Ord::max, to),
            )
        })?;
    CellRange::new(sheet.name.clone(), from, to).ok()
}

fn part_text<'a>(
    sheet: &Sheet,
    cells: impl Iterator<Item = &'a Placed>,
    heading: bool,
    text: String,
) -> Option<PartText> {
    let range = bounds(sheet, cells)?;
    Some(PartText {
        part: Part::Range { range },
        heading,
        text,
    })
}

fn heading(sheet: &Sheet) -> Option<PartText> {
    let name = sheet.name.as_str().to_owned();
    part_text(sheet, sheet.cells.iter(), true, name)
}

fn table(
    sheet: &Sheet,
    cells: &[Placed],
    max_empty: usize,
) -> std::result::Result<Option<PartText>, PartError> {
    let Some(range) = bounds(sheet, cells.iter()) else {
        return Ok(None);
    };
    let (first, last) = (range.from().col.get(), range.to().col.get());
    let width = usize::from(last - first) + 1;
    let empty = by_row(cells)
        .count()
        .saturating_mul(width)
        .saturating_sub(cells.len());
    if empty > max_empty {
        return Err(PartError::TooLarge(format!(
            "{range} has {empty} empty cells between its texts, and the limit is {max_empty}. Read a smaller range."
        )));
    }
    let mut text = String::new();
    for row in by_row(cells) {
        let mut row = row.iter().peekable();
        for col in first..=last {
            if col > first {
                text.push('\t');
            }
            if let Some((_, cell)) = row.next_if(|(cell, _)| cell.col.get() == col) {
                text.push_str(cell);
            }
        }
        text.push('\n');
    }
    text.pop();
    Ok(part_text(sheet, cells.iter(), false, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_TEXTS: usize = 1_000_000;

    fn column(texts: impl Iterator<Item = u32>) -> Vec<Placed> {
        texts
            .map(|row| {
                let cell = Cell {
                    col: ColNo::new(1).unwrap(),
                    row: RowNo::new(row).unwrap(),
                };
                (cell, row.to_string())
            })
            .collect()
    }

    #[test]
    fn each_sheet_gets_its_own_name_that_parses() {
        let names = ["Q1/Q2", "a\u{9}b\u{85}", "", "Q1_Q2", "Plain", "Plain"];
        let found = names
            .map(|name| (name.to_owned(), column(1..=1)))
            .into_iter()
            .collect();
        let locators: Vec<String> = row_texts(&sheets(found).unwrap(), MAX_TEXTS)
            .iter()
            .filter(|block| !block.heading)
            .map(|block| block.part.to_string())
            .collect();
        assert_eq!(
            locators,
            [
                "Q1_Q2 (1)/A1:A1",
                "a_b_/A1:A1",
                "Sheet3/A1:A1",
                "Q1_Q2/A1:A1",
                "Plain/A1:A1",
                "Plain (6)/A1:A1"
            ]
        );
    }

    #[test]
    fn a_changed_name_that_many_sheets_have_stays_in_the_part_limit() {
        for mark in ["A", "é", "#"] {
            let long = mark.repeat((MAX_NAME_BYTES - MAX_SUFFIX_BYTES) / address_len_of(mark));
            let mut names: Vec<String> = (0..7)
                .map(|count| long.clone() + &" (10)".repeat(count))
                .filter(|name| is_address_name(name))
                .collect();
            names.resize_with(9, || "Plain".to_owned());
            names.extend([long.clone() + "/", long.clone() + "?", long + "*"]);
            let count = names.len();
            let cell = Cell {
                col: ColNo::new(ColNo::MAX).unwrap(),
                row: RowNo::new(RowNo::MAX).unwrap(),
            };
            let found = names
                .into_iter()
                .map(|name| (name, vec![(cell, "end".to_owned())]))
                .collect();
            let texts = row_texts(&sheets(found).unwrap(), MAX_TEXTS);
            let parts: HashSet<String> = texts.iter().map(|text| text.part.to_string()).collect();
            assert_eq!(parts.len(), count, "{mark}");
            let longest = parts.iter().map(String::len).max().unwrap();
            assert!(longest <= MAX_PART_BYTES, "{mark}: {longest}");
        }
    }

    fn address_len_of(text: &str) -> usize {
        text.chars().map(address_len).sum()
    }

    #[test]
    fn a_workbook_with_many_rows_gets_blocks_of_more_rows() {
        let rows = RowNo::MAX;
        let sheets = sheets(vec![("S".to_owned(), column(1..=rows))]).unwrap();
        let blocks = row_texts(&sheets, MAX_TEXTS);
        assert!(blocks.len() <= MAX_TEXTS);
        assert_eq!(blocks[1].part.to_string(), "S/A1:A3");
        assert_eq!(blocks[1].text, "1\n2\n3");
        assert_eq!(
            blocks.last().unwrap().part.to_string(),
            "S/A1048576:A1048576"
        );
    }
}
