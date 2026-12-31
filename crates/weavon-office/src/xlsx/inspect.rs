use std::cmp::Ordering;

use super::calc::{format_a1, shift_shared_formula};
use super::cells::{CellFormula, CellKind, FormulaKind, SheetCell, read_sheet};
use super::worksheet::{lookup_shared_string, parse_excel_bool};
use super::{
    Book, CellPos, SheetRef, SheetValue, TextForm, is_shortest_decimal, read_double, sort_keep_last,
};
use crate::CrateResult as Result;
use weavon_core::Context;

/// Structured state of one `.xlsx` cell separating its formula, typed literal
/// value, and stored cached result.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct XlsxCellState {
    /// Formula expression with a leading `=` (for example `"=SUM(B1:B2)"`), if present.
    pub formula: Option<String>,
    /// Typed literal value for a non-formula cell, or [`SheetValue::Empty`] for a formula cell.
    pub value: SheetValue,
    /// Stored cached result (`<v>`) for a formula cell, if present.
    pub cached: Option<SheetValue>,
    /// `true` when the cell is a formula cell with no stored cached result.
    pub uncached: bool,
}

/// One cell difference between two `.xlsx` workbooks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct XlsxCellDiff {
    /// Worksheet name.
    pub sheet: String,
    /// A1 coordinate (for example `"C1"`).
    pub cell: String,
    /// Cell state in the old workbook, or `None` when empty or absent.
    pub old: Option<XlsxCellState>,
    /// Cell state in the new workbook, or `None` when empty or absent.
    pub new: Option<XlsxCellState>,
}

impl XlsxCellDiff {
    /// Returns the old formula expression, if any.
    pub fn old_formula(&self) -> Option<&str> {
        self.old.as_ref().and_then(|s| s.formula.as_deref())
    }

    /// Returns the new formula expression, if any.
    pub fn new_formula(&self) -> Option<&str> {
        self.new.as_ref().and_then(|s| s.formula.as_deref())
    }

    /// Returns `true` when the formula expression changed, was added, or was removed.
    pub fn formula_changed(&self) -> bool {
        self.old_formula() != self.new_formula()
    }

    /// Returns `true` when the typed literal value changed.
    pub fn value_changed(&self) -> bool {
        let old = self.old.as_ref().map_or(&SheetValue::Empty, |s| &s.value);
        let new = self.new.as_ref().map_or(&SheetValue::Empty, |s| &s.value);
        old != new
    }

    /// Returns `true` when the stored cached result of a formula cell changed.
    pub fn cached_changed(&self) -> bool {
        let old = self.old.as_ref().and_then(|s| s.cached.as_ref());
        let new = self.new.as_ref().and_then(|s| s.cached.as_ref());
        old != new
    }

    /// Returns `true` when the uncached flag changed.
    pub fn uncached_changed(&self) -> bool {
        let old = self.old.as_ref().is_some_and(|s| s.uncached);
        let new = self.new.as_ref().is_some_and(|s| s.uncached);
        old != new
    }

    /// Returns `true` when this diff carries formula, cached-result, uncached,
    /// or value-type information that plain cell text comparison alone can hide.
    pub fn has_formula_or_type_change(&self) -> bool {
        self.formula_changed()
            || self.cached_changed()
            || self.uncached_changed()
            || self.old_formula().is_some()
            || self.new_formula().is_some()
            || self.value_type_changed()
    }

    fn value_type_changed(&self) -> bool {
        let old = self.old.as_ref().map_or(&SheetValue::Empty, |s| &s.value);
        let new = self.new.as_ref().map_or(&SheetValue::Empty, |s| &s.value);
        std::mem::discriminant(old) != std::mem::discriminant(new)
    }
}

/// Compares two `.xlsx` workbooks cell by cell, comparing formula expressions,
/// typed values, and cached formula results separately.
///
/// # Errors
///
/// Returns an error if either workbook is not a valid XLSX archive or exceeds
/// the limits or deadline of `context`.
#[cold]
#[inline(never)]
pub fn diff_xlsx(
    old_bytes: &[u8],
    new_bytes: &[u8],
    context: &Context,
) -> weavon_core::Result<Vec<XlsxCellDiff>> {
    diff_xlsx_inner(old_bytes, new_bytes, context).map_err(Into::into)
}

#[cold]
#[inline(never)]
fn diff_xlsx_inner(
    old_bytes: &[u8],
    new_bytes: &[u8],
    context: &Context,
) -> Result<Vec<XlsxCellDiff>> {
    let old_sheets = inspect_workbook(old_bytes, context)?;
    let new_sheets = inspect_workbook(new_bytes, context)?;

    let mut sheet_order: Vec<&str> = Vec::new();
    for (name, _) in old_sheets.iter().chain(&new_sheets) {
        if !sheet_order.contains(&name.as_str()) {
            sheet_order.push(name.as_str());
        }
    }

    let mut diffs = Vec::new();
    for sheet in sheet_order {
        let left = old_sheets
            .iter()
            .find(|(n, _)| n == sheet)
            .map_or(&[][..], |(_, c)| c.as_slice());
        let right = new_sheets
            .iter()
            .find(|(n, _)| n == sheet)
            .map_or(&[][..], |(_, c)| c.as_slice());
        let (mut i, mut j) = (0usize, 0usize);
        while i < left.len() || j < right.len() {
            let (pos, old_state, new_state) = match (left.get(i), right.get(j)) {
                (Some((lp, ls)), Some((rp, rs))) => match lp.cmp(rp) {
                    Ordering::Equal => {
                        i += 1;
                        j += 1;
                        (*lp, Some(ls), Some(rs))
                    }
                    Ordering::Less => {
                        i += 1;
                        (*lp, Some(ls), None)
                    }
                    Ordering::Greater => {
                        j += 1;
                        (*rp, None, Some(rs))
                    }
                },
                (Some((lp, ls)), None) => {
                    i += 1;
                    (*lp, Some(ls), None)
                }
                (None, Some((rp, rs))) => {
                    j += 1;
                    (*rp, None, Some(rs))
                }
                (None, None) => break,
            };
            if old_state != new_state {
                diffs.push(XlsxCellDiff {
                    sheet: sheet.to_owned(),
                    cell: format_a1(pos.0, pos.1),
                    old: old_state.cloned(),
                    new: new_state.cloned(),
                });
            }
        }
    }
    Ok(diffs)
}

type SheetSnapshot = (String, Vec<(CellPos, XlsxCellState)>);
pub(super) type SharedMasters = Vec<(u32, CellPos, String)>;

#[cold]
#[inline(never)]
fn inspect_workbook(bytes: &[u8], context: &Context) -> Result<Vec<SheetSnapshot>> {
    let mut book = Book::open(bytes, context)?;
    book.load(false, TextForm::default())?;
    let mut snapshots = Vec::new();
    for SheetRef { name, rel_id, .. } in std::mem::take(&mut book.sheets) {
        context.check_deadline()?;
        let path = book.sheet_path(rel_id.as_deref())?;
        let part = book.package.read(&path)?;
        let (_, found) = read_sheet(&book, &part, false)?;
        let mut entries = Vec::new();
        if let Some(mut cells) = found {
            sort_keep_last(&mut cells, |cell| cell.place);
            let shared_masters = collect_shared_masters(&cells);
            for cell in &cells {
                let state = cell_state(&book, cell, &shared_masters);
                if state.formula.is_some()
                    || state.value != SheetValue::Empty
                    || state.cached.is_some()
                {
                    entries.push((cell.place, state));
                }
            }
        }
        snapshots.push((name, entries));
    }
    Ok(snapshots)
}

pub(super) fn collect_shared_masters(cells: &[SheetCell<'_>]) -> SharedMasters {
    let mut masters = Vec::new();
    for cell in cells {
        if let Some(formula) = &cell.formula
            && formula.kind == FormulaKind::Shared
            && !formula.text.is_empty()
            && let Some(si) = formula.shared_index
        {
            masters.push((si, cell.place, formula.text.clone().into_owned()));
        }
    }
    masters
}

pub(super) fn resolve_formula_text(
    cell: &SheetCell<'_>,
    formula: &CellFormula<'_>,
    shared_masters: &SharedMasters,
) -> Option<String> {
    if !formula.text.is_empty() {
        return Some(formula.text.clone().into_owned());
    }
    if formula.kind == FormulaKind::Shared
        && let Some(si) = formula.shared_index
        && let Some((_, (base_row, base_col), base_text)) =
            shared_masters.iter().rfind(|(id, _, _)| *id == si)
    {
        let dr = cell.place.0 as isize - *base_row as isize;
        let dc = cell.place.1 as isize - *base_col as isize;
        return shift_shared_formula(base_text, dr, dc);
    }
    None
}

fn cell_state(
    book: &Book<'_>,
    cell: &SheetCell<'_>,
    shared_masters: &SharedMasters,
) -> XlsxCellState {
    let decoded = decode_typed_value(book, cell);
    if let Some(formula) = &cell.formula {
        let raw = resolve_formula_text(cell, formula, shared_masters).unwrap_or_default();
        let trimmed = raw.strip_prefix('=').unwrap_or(&raw);
        let normalized = if trimmed.is_empty() {
            "=".to_owned()
        } else {
            weavon_data::concat2("=", trimmed)
        };
        let cached =
            if cell.has_value && (decoded != SheetValue::Empty || cell.kind == CellKind::Formula) {
                Some(decoded)
            } else {
                None
            };
        return XlsxCellState {
            formula: Some(normalized),
            value: SheetValue::Empty,
            uncached: cached.is_none(),
            cached,
        };
    }
    XlsxCellState {
        formula: None,
        value: decoded,
        cached: None,
        uncached: false,
    }
}

pub(super) fn decode_typed_value(book: &Book<'_>, cell: &SheetCell<'_>) -> SheetValue {
    let value = &*cell.value;
    match cell.kind {
        CellKind::Inline => match &cell.item {
            Some(item) => {
                let text = item.text();
                if text.is_empty() {
                    SheetValue::Empty
                } else {
                    SheetValue::String(text)
                }
            }
            None => SheetValue::Empty,
        },
        CellKind::Bool => match parse_excel_bool(value) {
            Some(flag) => SheetValue::Bool(flag),
            None if value.is_empty() => SheetValue::Empty,
            None => SheetValue::String(value.to_owned()),
        },
        CellKind::Shared => match lookup_shared_string(value, &book.strings) {
            Some(shared) if !shared.text.is_empty() => SheetValue::String(shared.text.clone()),
            _ => SheetValue::Empty,
        },
        CellKind::Formula | CellKind::Error => {
            if value.is_empty() {
                SheetValue::Empty
            } else {
                SheetValue::String(value.to_owned())
            }
        }
        CellKind::Number | CellKind::Other => {
            if value.is_empty() {
                SheetValue::Empty
            } else if is_shortest_decimal(value) || read_double(value).is_some() {
                SheetValue::Number(value.trim().to_owned())
            } else {
                SheetValue::String(value.to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{S, build_workbook};
    use super::*;

    fn sheet(rows: &str) -> Vec<u8> {
        build_workbook(&format!(
            r#"<worksheet xmlns="{S}"><sheetData>{rows}</sheetData></worksheet>"#
        ))
    }

    #[test]
    fn diff_xlsx_distinguishes_formula_cached_and_shared_follower_changes() {
        let old = sheet(concat!(
            r#"<row r="1"><c r="A1"><v>10</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>20</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>5</v></c><c r="B2"><f t="shared" si="0"/><v>10</v></c></row>"#,
        ));
        let new = sheet(concat!(
            r#"<row r="1"><c r="A1"><v>10</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>20</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>5</v></c><c r="B2"><v>10</v></c></row>"#,
        ));
        let diffs = diff_xlsx(&old, &new, &Context::pure()).unwrap();
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].sheet, "Sheet1");
        assert_eq!(diffs[0].cell, "B2");
        assert_eq!(diffs[0].old_formula(), Some("=A2*2"));
        assert_eq!(diffs[0].new_formula(), None);
        assert!(diffs[0].formula_changed());
        assert_eq!(
            diffs[0].new.as_ref().unwrap().value,
            SheetValue::Number("10".into())
        );
    }
}
