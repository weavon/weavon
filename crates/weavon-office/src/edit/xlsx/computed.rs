//! Read editable cells and verify recalculated values in the output package.

use super::{
    Area, Book, CellTarget, CellValue, EditOptions, EditResult, Grid, Parts, Session, Shown,
    calculation::Calculation, cell_at, check_cells, resolve, set_cells, sheet, show,
};
use crate::edit::{EditError, EditOutcome};
use crate::xlsx::read_without_tables;
use weavon_core::Limits;
use weavon_core::locator::{Cell, Part};

/// A value at an exact worksheet address.
pub struct Entry {
    /// The cell within the sheet.
    pub position: Cell,
    /// Literal content or the formula itself.
    pub content: CellValue,
    /// Stored result of a formula, never used as an operand.
    pub cached: Option<String>,
}

/// The cells in a worksheet, in row order.
pub struct Sheet {
    /// The name used by references in formulas.
    pub name: String,
    /// Noncontiguous worksheet records.
    pub cells: Vec<Entry>,
}

impl Sheet {
    /// Native locator part of one cell.
    pub fn address(&self, cell: Cell) -> Result<Part, EditError> {
        Area::cell(cell).part(&self.name)
    }
}

fn refused() -> EditError {
    edit_err!(Unsupported, "Cannot recalculate all workbook formulas")
}

/// Read the exact contents and cached results of a workbook.
pub fn sheets(input: &[u8], limits: &Limits) -> Result<Vec<Sheet>, EditError> {
    read(input, limits)
}

fn read(input: &[u8], limits: &Limits) -> EditResult<Vec<Sheet>> {
    let mut parts = Parts::open(input, limits)?;
    let book = Book::open(&mut parts)?;
    let strings = book.strings(&mut parts)?;
    let mut result = Vec::new();
    let mut count = 0;
    for worksheet in book.sheets.iter().filter(|s| s.worksheet) {
        let part = parts.xml(&worksheet.path)?;
        let tree = &part.tree;
        let mut cells = Vec::new();
        for row in Grid::read(tree)?.rows {
            for cell in row.cells {
                count += 1;
                if count > limits.max_table_cells {
                    return Err(edit_err!(Limit, "Too many workbook cells"));
                }
                let position = cell_at(cell.col, row.number).ok_or_else(refused)?;
                let mut cached = None;
                let content = match show(tree, Some(cell.node), &strings)? {
                    Shown::Text(s) => CellValue::Text(s),
                    Shown::Number(s) => CellValue::Number(
                        s.parse()
                            .ok()
                            .filter(|n: &f64| n.is_finite())
                            .ok_or_else(refused)?,
                    ),
                    Shown::Bool(b) => CellValue::Bool(b),
                    Shown::Empty => CellValue::Empty,
                    Shown::Error(error) => CellValue::Text(error),
                    Shown::Formula(f) => {
                        cached = Some(sheet::cached_value(tree, Some(cell.node), &strings)?.text());
                        CellValue::Formula(f)
                    }
                };
                cells.push(Entry {
                    position,
                    content,
                    cached,
                });
            }
        }
        result.push(Sheet {
            name: worksheet.name.clone(),
            cells,
        });
    }
    Ok(result)
}

/// Apply one addressed edit with the host calculator and verify stored results.
///
/// # Errors
///
/// Refuses an invalid target, an incomplete calculation or a changed result.
pub fn edit_cell(
    input: &[u8],
    target: &CellTarget,
    value: CellValue,
    options: &EditOptions,
    calculation: &mut Calculation<'_>,
) -> Result<EditOutcome, EditError> {
    let mut session = Session::open(input, options, None)?;
    let book = Book::open(&mut session.parts)?;
    let (sheet, area) = resolve(&session, &book, target)?;
    if area.from() != area.to() {
        return Err(edit_err!(InvalidLocator, "Select one cell"));
    }
    let plan = calculation.prepare(&mut session, &book, sheet, &[(area.from(), &value)], input)?;
    let written = set_cells(&mut session, &book, sheet, area, &[vec![value]])?;
    if let Some(plan) = &plan {
        plan.apply(&mut session.parts, &book, false)?;
    }
    let result = session.finish(read_without_tables, input, &|output, limits| {
        check_cells(output, limits, std::slice::from_ref(&written))?;
        if let Some(plan) = &plan {
            let mut parts = Parts::open(output, limits)?;
            let book = Book::open(&mut parts)?;
            plan.apply(&mut parts, &book, true)?;
        }
        Ok(())
    })?;
    if let Some(plan) = plan {
        calculation.reports.push(plan.report());
    }
    Ok(result)
}
