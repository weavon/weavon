use std::collections::HashSet;
use std::path::Path;

use weavon::Result;
use weavon::locator::{Cell, CellRange, ColNo, LocatorError, Part, RowNo, SheetName};
use weavon_index::{BlockKind, BlockLocator, IndexLimits, TextBlock};

const MAX_NAME_BYTES: usize = BlockLocator::MAX_BYTES - "/XFD1048576:XFD1048576".len();
const MAX_SUFFIX_BYTES: usize = 32;

type Placed = (Cell, String);

pub(super) struct Sheet {
    name: SheetName,
    cells: Vec<Placed>,
}

pub(super) fn is_ods(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ods"))
}

pub(super) fn sheets(found: Vec<(String, Vec<Placed>)>) -> Result<Vec<Sheet>> {
    let mut used = HashSet::new();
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
                free_name(&name, number, &mut used)
            };
            let name = SheetName::new(name).map_err(locator_error)?;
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

fn free_name(name: &str, number: usize, used: &mut HashSet<String>) -> String {
    let mut bytes = 0;
    let mut name: String = name
        .chars()
        .map(|c| if is_address_char(c) { c } else { '_' })
        .take_while(|&c| {
            bytes += address_len(c);
            bytes <= MAX_NAME_BYTES - MAX_SUFFIX_BYTES
        })
        .collect();
    if name.is_empty() {
        name = weavon::ast::join_text!("Sheet", number);
    }
    while !used.insert(name.clone()) {
        name = weavon::ast::join_text!(name.as_str(), " (", number, ")");
    }
    name
}

fn locator_error(error: LocatorError) -> weavon::Error {
    crate::app_err_fmt(format_args!("{error}"))
}

pub(super) fn row_blocks(sheets: &[Sheet]) -> Vec<TextBlock> {
    let max_rows = IndexLimits::default().max_blocks as usize / 2;
    let rows = |sheet: &Sheet| by_row(&sheet.cells).count();
    let step = sheets
        .iter()
        .map(rows)
        .sum::<usize>()
        .div_ceil(max_rows)
        .max(1);
    let mut blocks = Vec::new();
    for sheet in sheets {
        blocks.extend(heading(sheet));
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
            blocks.extend(block(sheet, cells, BlockKind::Body, lines.join("\n")));
        }
    }
    blocks
}

pub(super) fn table_blocks(sheets: &[Sheet], max_empty: usize) -> Result<Vec<TextBlock>> {
    let mut blocks = Vec::new();
    for sheet in sheets {
        blocks.extend(heading(sheet));
        blocks.extend(table(sheet, &sheet.cells, max_empty)?);
    }
    Ok(blocks)
}

pub(super) fn select(
    path: &str,
    sheets: &[Sheet],
    range: &CellRange,
    max_empty: usize,
) -> Result<Vec<TextBlock>> {
    let wanted = range.sheet();
    let Some(sheet) = sheets.iter().find(|sheet| sheet.name == *wanted) else {
        let names: Vec<&str> = sheets.iter().map(|sheet| sheet.name.as_str()).collect();
        return Err(crate::opt_err_fmt(format_args!(
            "weavon read: {path} has no sheet {}. Its sheets are {}.",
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
        return Ok(vec![table]);
    }
    Err(match bounds(sheet, sheet.cells.iter()) {
        Some(used) => crate::opt_err_fmt(format_args!(
            "weavon read: {range} holds no text. The cells with text are in {used}."
        )),
        None => crate::opt_err_fmt(format_args!(
            "weavon read: {range} holds no text. The sheet {} has no text.",
            wanted.as_str()
        )),
    })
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

fn block<'a>(
    sheet: &Sheet,
    cells: impl Iterator<Item = &'a Placed>,
    kind: BlockKind,
    text: String,
) -> Option<TextBlock> {
    let range = bounds(sheet, cells)?;
    Some(TextBlock {
        kind,
        locator: BlockLocator::from_part(&Part::Range { range }),
        text,
        source_span: None,
    })
}

fn heading(sheet: &Sheet) -> Option<TextBlock> {
    let name = sheet.name.as_str().to_owned();
    block(sheet, sheet.cells.iter(), BlockKind::Heading, name)
}

fn table(sheet: &Sheet, cells: &[Placed], max_empty: usize) -> Result<Option<TextBlock>> {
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
        return Err(crate::app_err_fmt(format_args!(
            "weavon read: {range} has {empty} empty cells between its texts, and the limit is {max_empty}. Read a smaller range."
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
    Ok(block(sheet, cells.iter(), BlockKind::Body, text))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let locators: Vec<String> = row_blocks(&sheets(found).unwrap())
            .iter()
            .filter(|block| block.kind == BlockKind::Body)
            .map(|block| block.locator.as_str().to_owned())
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
    fn a_workbook_with_many_rows_gets_blocks_of_more_rows() {
        let rows = RowNo::MAX;
        let sheets = sheets(vec![("S".to_owned(), column(1..=rows))]).unwrap();
        let blocks = row_blocks(&sheets);
        assert!(blocks.len() <= IndexLimits::default().max_blocks as usize);
        assert_eq!(blocks[1].locator.as_str(), "S/A1:A3");
        assert_eq!(blocks[1].text, "1\n2\n3");
        assert_eq!(
            blocks.last().unwrap().locator.as_str(),
            "S/A1048576:A1048576"
        );
    }
}
