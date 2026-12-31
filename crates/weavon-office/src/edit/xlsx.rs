use std::collections::BTreeMap;
use std::num::NonZeroU32;

use weavon_archive::xml::Splice;
use weavon_core::locator::{Cell, FormatFamily, Locator, Part, RowNo};

use super::fill::Tally;
use super::session::{Parts, Session};
use super::tree::XmlPart;
use super::types::{CellValue, EditError, EditOptions, EditOutcome, EditResult, FillMode};
use crate::gather::Gather as _;
use crate::xlsx::read_without_tables;

mod book;
pub mod calculation;
mod cell_text;
pub(crate) mod chart;
mod rows;
mod sheet;
mod template;

use book::{Book, SheetRef};
use calculation::Calculation;
use rows::RowEdit;
use sheet::{Area, Grid, Locks, Shown, cell_at, show};

type Writes<'a> = BTreeMap<&'a str, Vec<(Cell, &'a CellValue)>>;

/// The cells that [`XlsxEdit::SetCells`] writes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CellTarget {
    /// A locator part `SHEET/CELL:CELL`. The sheet is the sheet with that
    /// exact name, or else the one sheet whose name differs only in case.
    Part(Part),
    /// A defined name of the workbook, such as a name for
    /// `'Q1 Sales'!$B$2:$D$9`. The name must name one cell range of one
    /// sheet. Case of ASCII letters does not count.
    Name(String),
}

/// One edit of an XLSX file.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum XlsxEdit {
    /// Write distinct single-cell ranges across worksheets in one calculation.
    PatchCells(Vec<(Part, CellValue)>),
    /// Writes `values` into the cells of `target`, one inner vector for
    /// each row. The values must have the shape of the range. A cell keeps
    /// its style. A text goes into the cell as an inline string, so the
    /// shared strings of the workbook do not change.
    SetCells {
        /// The cells.
        target: CellTarget,
        /// The values, row by row.
        values: Vec<Vec<CellValue>>,
    },
    /// Replaces `find` with `replace` in the text cells of `target`. A
    /// match can cross the runs of a rich text, and the new text takes the
    /// properties of the run where the match starts. With `all` false,
    /// `find` must occur exactly once in the range. A changed shared string
    /// becomes a new shared string of the cell, so other cells that show the
    /// string keep their text. A formula cell keeps its formula.
    ReplaceText {
        /// The cells.
        target: CellTarget,
        /// The text to find.
        find: String,
        /// The new text.
        replace: String,
        /// Replaces each match.
        all: bool,
    },
    /// Inserts `count` empty rows before row `at` of the sheet `sheet`.
    InsertRows {
        /// The sheet name.
        sheet: String,
        /// The first new row.
        at: RowNo,
        /// The number of rows.
        count: NonZeroU32,
    },
    /// Deletes `count` rows from row `at` of the sheet `sheet`.
    DeleteRows {
        /// The sheet name.
        sheet: String,
        /// The first deleted row.
        at: RowNo,
        /// The number of rows.
        count: NonZeroU32,
    },
}

/// Applies `edit` to the XLSX file `bytes`.
///
/// The edit changes only the parts that it must change, and copies each
/// other archive entry byte for byte. A cell edit in a workbook with
/// formulas makes a spreadsheet program compute the formulas when it opens
/// the file, and removes the stored result of each formula. A formula that
/// the edit writes or removes also removes the calculation chain. A row
/// insert moves each reference of a cell formula to a moved row, and makes a
/// spreadsheet program compute the formulas when it opens the file. A row
/// edit refuses other content that names cells by row, such as a shared
/// formula, a defined name, a table or a chart, and a row delete refuses
/// each formula.
///
/// # Errors
///
/// Returns an [`EditError`] with a stable code, for example
/// `E_NOT_FOUND` for a sheet that does not exist, or `E_UNSUPPORTED_EDIT`
/// for a cell of an array formula.
pub fn edit_xlsx(
    bytes: &[u8],
    edit: &XlsxEdit,
    options: &EditOptions,
) -> Result<EditOutcome, EditError> {
    edit_xlsx_calculated(bytes, edit, options, &mut Calculation::default())
}

/// Applies cell edits with the calculator supplied by the host.
///
/// # Errors
///
/// Returns an error without an output package when verification or a required calculation fails.
pub fn edit_xlsx_calculated(
    bytes: &[u8],
    edit: &XlsxEdit,
    options: &EditOptions,
    calculation: &mut Calculation<'_>,
) -> Result<EditOutcome, EditError> {
    apply(bytes, edit, options, calculation).map_err(|error| error.in_source(options.source_id()))
}

/// Replaces each `{{key}}` placeholder in the text cells of each worksheet
/// of the XLSX file `bytes` with the value of `key`. A cell whose whole
/// text is one placeholder gets the value with its type, so a number stays a
/// number. Other placeholders get the value as text. A filled cell keeps its
/// style, and a sheet with no placeholder keeps its bytes.
///
/// # Errors
///
/// Returns an [`EditError`]. In [`FillMode::Strict`], a placeholder with no
/// value gives `E_UNFILLED_PLACEHOLDER`. A formula value for a placeholder
/// in a longer text gives `E_INVALID_VALUE`.
pub fn fill_xlsx(
    bytes: &[u8],
    values: &BTreeMap<String, CellValue>,
    mode: FillMode,
    options: &EditOptions,
) -> Result<EditOutcome, EditError> {
    fill(bytes, values, mode, options).map_err(|error| error.in_source(options.source_id()))
}

/// Resolve exact cell content in sheet and row order, including formula text.
///
/// # Errors
///
/// Refuses a missing selection or one outside the cell budget.
pub fn cell_spans(
    bytes: &[u8],
    selection: Option<&CellTarget>,
    options: &EditOptions,
) -> Result<Vec<(Part, CellValue)>, EditError> {
    let mut session = Session::open(bytes, options, None)?;
    let book = Book::open(&mut session.parts)?;
    let selected = selection
        .map(|target| resolve(&session, &book, target))
        .transpose()?;
    let strings = book.strings(&mut session.parts)?;
    let mut result = Vec::new();
    let mut budget = options.limits().max_archive_size;
    for sheet in book.sheets.iter().filter(|s| s.worksheet) {
        if selected.is_some_and(|(other, _)| sheet.path != other.path) {
            continue;
        }
        let part = session.parts.xml(&sheet.path)?;
        let tree = &part.tree;
        let grid = Grid::read(tree)?;
        let mut formulas = calculation::shared_formulas(tree, &grid, &mut budget)?;
        for row in grid.rows {
            for cell in row.cells {
                let at = cell_at(cell.col, row.number)
                    .ok_or_else(|| edit_err!(Parse, "Invalid cell"))?;
                if selected.is_some_and(|(_, area)| !area.contains(at)) {
                    continue;
                }
                if result.len() >= options.limits().max_table_cells {
                    return Err(edit_err!(Limit, "Too many cells"));
                }
                let value = match show(tree, Some(cell.node), &strings)? {
                    Shown::Text(text) => CellValue::Text(text),
                    Shown::Formula(expr) => {
                        CellValue::Formula(formulas.remove(&at).unwrap_or(expr))
                    }
                    Shown::Bool(b) => CellValue::Bool(b),
                    Shown::Number(n) => CellValue::Number(
                        n.parse().map_err(|_| edit_err!(Parse, "Invalid number"))?,
                    ),
                    Shown::Empty => CellValue::Empty,
                    Shown::Error(error) => CellValue::Text(error),
                };
                result.push((Area::cell(at).part(&sheet.name)?, value));
            }
        }
    }
    if result.is_empty() {
        return Err(edit_err!(NotFound, "No such cell"));
    }
    Ok(result)
}

#[inline(never)]
fn finish_cells(
    session: Session<'_>,
    bytes: &[u8],
    written: &[Written],
    plan: Option<calculation::Plan>,
    calculation: &mut Calculation<'_>,
) -> EditResult<EditOutcome> {
    let output = session.finish(read_without_tables, bytes, &|output, limits| {
        check_cells(output, limits, written)?;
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
    Ok(output)
}

#[inline(never)]
fn apply_replace_text(
    mut session: Session<'_>,
    book: &Book,
    bytes: &[u8],
    target: &CellTarget,
    change: cell_text::TextChange<'_>,
    calculation: &mut Calculation<'_>,
) -> EditResult<EditOutcome> {
    let (sheet, area) = resolve(&session, book, target)?;
    let sheet = sheet.clone();
    let located = session.locate(area.part(&sheet.name))?;
    let mut plan = None;
    let written = cell_text::apply(
        &mut session,
        book,
        &sheet,
        area,
        change,
        |session, writes| {
            let refs: Vec<(Cell, &CellValue)> =
                writes.iter().map(|(cell, value)| (*cell, value)).gather();
            plan = calculation.prepare(
                session,
                book,
                &Writes::from([(sheet.name.as_str(), refs)]),
                bytes,
            )?;
            Ok(())
        },
    )
    .map_err(|error| error.at(located))?;
    if let Some(plan) = &plan {
        plan.apply(&mut session.parts, book, false)?;
        book::recalculate(&mut session, book, false)?;
    } else {
        book::values_changed(&mut session, book, false)?;
    }
    finish_cells(session, bytes, &[written], plan, calculation)
}

#[inline(never)]
fn apply(
    bytes: &[u8],
    edit: &XlsxEdit,
    options: &EditOptions,
    calculation: &mut Calculation<'_>,
) -> EditResult<EditOutcome> {
    let target = match edit {
        XlsxEdit::SetCells {
            target: CellTarget::Part(part),
            ..
        } => Some(part),
        _ => None,
    };
    let mut session = Session::open(bytes, options, target)?;
    let book = Book::open(&mut session.parts)?;
    let (sheet, row_edit) = match edit {
        XlsxEdit::PatchCells(cells) => {
            let writes = patch_writes(&session, &book, cells)?;
            let (written, plan) = apply_writes(&mut session, &book, &writes, bytes, calculation)?;
            for sheet in &written {
                for change in &sheet.cells {
                    let locator = session.locate(Area::cell(change.cell).part(&sheet.name))?;
                    session.replaced(locator, &change.before.text(), &change.after.text());
                }
            }
            return finish_cells(session, bytes, &written, plan, calculation);
        }
        XlsxEdit::SetCells { target, values } => {
            let located = match target {
                CellTarget::Part(part) => session.locator(part.clone()).ok(),
                CellTarget::Name(_) => None,
            };
            let at = |error: EditError, located: &Option<Locator>| match located {
                Some(locator) => error.at(locator.clone()),
                None => error,
            };
            let (sheet, area) =
                resolve(&session, &book, target).map_err(|error| at(error, &located))?;
            let sheet = sheet.clone();
            let located = located.or_else(|| session.locate(area.part(&sheet.name)).ok());
            let (written, plan) = set_cells(
                &mut session,
                &book,
                &sheet,
                area,
                values,
                bytes,
                calculation,
            )
            .map_err(|error| at(error, &located))?;
            return finish_cells(session, bytes, &[written], plan, calculation);
        }
        XlsxEdit::ReplaceText {
            target,
            find,
            replace,
            all,
        } => {
            return apply_replace_text(
                session,
                &book,
                bytes,
                target,
                cell_text::TextChange {
                    find,
                    replace,
                    all: *all,
                },
                calculation,
            );
        }
        XlsxEdit::InsertRows { sheet, at, count } => (
            sheet,
            RowEdit::Insert {
                at: at.get(),
                count: count.get(),
            },
        ),
        XlsxEdit::DeleteRows { sheet, at, count } => (
            sheet,
            RowEdit::Delete {
                at: at.get(),
                count: count.get(),
            },
        ),
    };
    let sheet = book.sheet(&session, sheet, None)?.clone();
    if calculation.required && book.has_formulas(&mut session.parts)? {
        return Err(if calculation.service.is_none() {
            edit_err!(
                CalculationUnavailable,
                "Install press with weavon pack install press to recalculate formulas"
            )
        } else {
            edit_err!(
                Unsupported,
                "Row edits cannot recalculate formulas with --recalculate"
            )
        });
    }
    let rows = rows::apply(&mut session, &book, &sheet, row_edit)?;
    session.finish(read_without_tables, bytes, &|output, limits| {
        rows::check(output, limits, &rows)
    })
}

fn fill(
    bytes: &[u8],
    values: &BTreeMap<String, CellValue>,
    mode: FillMode,
    options: &EditOptions,
) -> EditResult<EditOutcome> {
    let mut session = Session::open(bytes, options, None)?;
    let book = Book::open(&mut session.parts)?;
    let mut tally = Tally::new(values);
    let plans = template::plan(&mut session.parts, &book, &mut tally, options.limits())?;
    session.fill = Some(tally.finish(mode)?);
    let mut written = Vec::new();
    for (sheet, writes) in plans {
        let refs: Vec<(Cell, &CellValue)> =
            writes.iter().map(|(cell, value)| (*cell, value)).gather();
        let (cells, part, edits) = plan_cells(&mut session, &book, &sheet, &refs)?;
        session.parts.splice(&part, edits)?;
        for change in &cells.cells {
            let locator = session.locate(Area::cell(change.cell).part(&sheet.name))?;
            session.replaced(locator, &change.before.text(), &change.after.text());
        }
        written.push(cells);
    }
    if !written.is_empty() {
        let formulas = written.iter().any(|cells| cells.formulas);
        book::values_changed(&mut session, &book, formulas)?;
    }
    session.finish(read_without_tables, bytes, &|output, limits| {
        check_cells(output, limits, &written)
    })
}

fn resolve<'b>(
    session: &Session<'_>,
    book: &'b Book,
    target: &CellTarget,
) -> EditResult<(&'b SheetRef, Area)> {
    match target {
        CellTarget::Part(part) => {
            part.check_family(FormatFamily::Spreadsheet)
                .map_err(|error| edit_err!(InvalidLocator, "{}", error))?;
            let Part::Range { range } = part else {
                return Err(edit_err!(
                    InvalidLocator,
                    "A cell edit takes a range `SHEET/CELL:CELL`, not `{}`",
                    part
                ));
            };
            let area = Area::of(range);
            Ok((
                book.sheet(session, range.sheet().as_str(), Some(area))?,
                area,
            ))
        }
        CellTarget::Name(name) => book.defined(session, name),
    }
}

fn set_cells(
    session: &mut Session<'_>,
    book: &Book,
    sheet: &SheetRef,
    area: Area,
    values: &[Vec<CellValue>],
    bytes: &[u8],
    calculation: &mut Calculation<'_>,
) -> EditResult<(Written, Option<calculation::Plan>)> {
    let (rows, cols) = (area.rows(), usize::from(area.cols()));
    if values.len() != usize::try_from(rows).unwrap_or(usize::MAX)
        || values.iter().any(|row| row.len() != cols)
    {
        return Err(edit_err!(
            InvalidValue,
            "The range {} has {} rows of {} cells, and the values do not have that shape",
            area,
            rows,
            cols
        ));
    }
    let limit = session.options.limits().max_table_cells;
    if values.len().saturating_mul(cols) > limit {
        return Err(edit_err!(
            Limit,
            "The edit writes more than {} cells",
            limit
        ));
    }
    let mut writes = Vec::new();
    for (row, number) in values.iter().zip(area.from().row.get()..) {
        for (value, col) in row.iter().zip(area.from().col.get()..) {
            let cell =
                cell_at(col, number).ok_or_else(|| edit_err!(Parse, "A cell is off the sheet"))?;
            writes.push((cell, value));
        }
    }
    let writes = Writes::from([(sheet.name.as_str(), writes)]);
    let (mut sheets, plan) = apply_writes(session, book, &writes, bytes, calculation)?;
    let written = sheets
        .pop()
        .ok_or_else(|| edit_err!(NotFound, "No such cell"))?;
    let grid_text = |pick: fn(&CellChange) -> &Shown| {
        let lines: Vec<String> = written
            .cells
            .chunks(cols)
            .map(|line| {
                line.iter()
                    .map(|change| pick(change).text())
                    .gather()
                    .join("\t")
            })
            .gather();
        lines.join("\n")
    };
    let locator = session.locate(area.part(&sheet.name))?;
    session.replaced(
        locator,
        &grid_text(|change| &change.before),
        &grid_text(|change| &change.after),
    );
    Ok((written, plan))
}

fn patch_writes<'a>(
    session: &Session<'_>,
    book: &'a Book,
    cells: &'a [(Part, CellValue)],
) -> EditResult<Writes<'a>> {
    let limit = session.options.limits().max_table_cells;
    if cells.len() > limit {
        return Err(edit_err!(
            Limit,
            "The edit writes more than {} cells",
            limit
        ));
    }
    let mut writes = Writes::new();
    let mut seen = std::collections::HashSet::with_capacity(cells.len());
    for (part, value) in cells {
        let Part::Range { range } = part else {
            return Err(edit_err!(InvalidLocator, "Expected one cell at {}", part));
        };
        let name = range.sheet().as_str();
        let name = match writes.get_key_value(name) {
            Some((&known, _)) => known,
            None => book
                .sheet(session, name, Some(Area::of(range)))?
                .name
                .as_str(),
        };
        let cell = range.from();
        if cell != range.to() || !seen.insert((name, cell)) {
            return Err(edit_err!(
                InvalidLocator,
                "Expected one distinct cell at {}",
                part
            ));
        }
        writes.entry(name).or_default().push((cell, value));
    }
    Ok(writes)
}

fn apply_writes(
    session: &mut Session<'_>,
    book: &Book,
    writes: &Writes<'_>,
    bytes: &[u8],
    calculation: &mut Calculation<'_>,
) -> EditResult<(Vec<Written>, Option<calculation::Plan>)> {
    let mut written = Vec::with_capacity(writes.len());
    let mut pending = Vec::with_capacity(writes.len());
    for sheet in &book.sheets {
        if let Some(cells) = writes.get(sheet.name.as_str()) {
            let (changes, part, edits) = plan_cells(session, book, sheet, cells)?;
            pending.push((part, edits));
            written.push(changes);
        }
    }
    let plan = calculation.prepare(session, book, writes, bytes)?;
    for (part, edits) in pending {
        session.parts.splice(&part, edits)?;
    }
    if let Some(plan) = &plan {
        plan.apply(&mut session.parts, book, false)?;
    }
    book::recalculate(session, book, written.iter().any(|w| w.formulas))?;
    Ok((written, plan))
}

struct Written {
    name: String,
    path: String,
    cells: Vec<CellChange>,
    formulas: bool,
}

struct CellChange {
    cell: Cell,
    before: Shown,
    after: Shown,
}

fn plan_cells(
    session: &mut Session<'_>,
    book: &Book,
    sheet: &SheetRef,
    writes: &[(Cell, &CellValue)],
) -> EditResult<(Written, XmlPart, Vec<Splice>)> {
    let part = session.parts.xml(&sheet.path)?;
    let tree = &part.tree;
    let grid = Grid::read(tree)?;
    let locks = Locks::read(tree, &grid, table_headers(&mut session.parts, &sheet.path)?);
    let shared = writes.iter().any(|(cell, _)| {
        grid.cell(*cell)
            .is_some_and(|node| tree.attr(node, "t") == Some("s"))
    });
    let strings = if shared {
        book.strings(&mut session.parts)?
    } else {
        Vec::new()
    };
    let mut cells = Vec::with_capacity(writes.len());
    let mut formulas = false;
    for &(cell, value) in writes {
        let located = |error: EditError| match session.locate(Area::cell(cell).part(&sheet.name)) {
            Ok(loc) => error.at(loc),
            Err(error) => error,
        };
        locks.check(cell).map_err(located)?;
        let node = grid.cell(cell);
        let before = show(tree, node, &strings).map_err(located)?;
        if let CellValue::Text(text) = value {
            sheet::check_cell_text(text).map_err(located)?;
        }
        formulas |= matches!(before, Shown::Formula(_)) || matches!(value, CellValue::Formula(_));
        cells.push(CellChange {
            cell,
            before,
            after: Shown::of(value).map_err(located)?,
        });
    }
    let edits = sheet::plan(tree, &grid, writes)?;
    Ok((
        Written {
            name: sheet.name.clone(),
            path: sheet.path.clone(),
            cells,
            formulas,
        },
        part,
        edits,
    ))
}

fn table_headers(parts: &mut Parts<'_>, path: &str) -> EditResult<Vec<Area>> {
    let rels = super::opc::Rels::load(parts, path)?;
    let mut headers = Vec::new();
    for rel in rels.list.iter().filter(|rel| rel.is("table")) {
        let Some(target) = rels.target(rel) else {
            continue;
        };
        let table = parts.xml(&target)?;
        let tree = &table.tree;
        let header_rows = tree
            .attr(0, "headerRowCount")
            .map_or(Some(1), |count| weavon_data::parse_u32(count.trim()));
        if let (Some(area), Some(1..)) = (tree.attr(0, "ref").and_then(Area::parse), header_rows) {
            let top_right = Cell {
                col: area.to().col,
                row: area.from().row,
            };
            headers.extend(Area::new(area.from(), top_right));
        }
    }
    Ok(headers)
}

fn check_cells(output: &[u8], limits: &weavon_core::Limits, written: &[Written]) -> EditResult<()> {
    let mut parts = Parts::open(output, limits)?;
    let mut strings = None;
    for sheet in written {
        let part = parts.xml(&sheet.path)?;
        let tree = &part.tree;
        let grid = Grid::read(tree)?;
        for change in &sheet.cells {
            let node = grid.cell(change.cell);
            if strings.is_none() && node.is_some_and(|node| tree.attr(node, "t") == Some("s")) {
                let book = Book::open(&mut parts)?;
                strings = Some(book.strings(&mut parts)?);
            }
            if show(tree, node, strings.as_deref().unwrap_or_default())? != change.after {
                return Err(edit_err!(
                    VerifyFailed,
                    "The cell {} of {} does not show the written value",
                    change.cell,
                    sheet.path
                ));
            }
        }
    }
    Ok(())
}
