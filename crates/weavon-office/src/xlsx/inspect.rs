use std::cmp::Ordering;
use weavon_ast::SortCold as _;

use super::calc::{
    DefinedNameDef, cmp_ascii_ci, expand_defined_names, format_a1, shift_shared_formula,
};
use super::cells::{CellFormula, CellKind, FormulaKind, SheetCell, read_sheet};
use super::worksheet::{lookup_shared_string, parse_excel_bool};
use super::{
    Book, CellPos, SheetRef, SheetValue, TextForm, is_shortest_decimal, parse_ref_coordinate,
    read_double, sort_keep_last,
};
use crate::CrateResult as Result;
use crate::gather::Gather as _;
use weavon_core::Context;

/// Structured state of one `.xlsx` cell separating its formula, typed literal
/// value, and stored cached result.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct XlsxCellState {
    /// Formula expression with a leading `=` (for example `"=SUM(B1:B2)"`), if present.
    pub formula: Option<String>,
    /// Range extent (`ref="..."`) for an array or data-table formula, if present.
    pub formula_ref: Option<String>,
    /// Resolved workbook defined names referenced by the formula, sorted by name.
    pub defined_names: Vec<(String, String)>,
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

/// One workbook defined-name difference between two `.xlsx` workbooks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct XlsxDefinedNameDiff {
    /// Defined name identifier.
    pub name: String,
    /// Worksheet name when sheet-scoped, or `None` for workbook scope.
    pub sheet: Option<String>,
    /// Definition expression in the old workbook, if present.
    pub old: Option<String>,
    /// Definition expression in the new workbook, if present.
    pub new: Option<String>,
}

/// Full structured workbook diff comparing cell states and defined names.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct XlsxWorkbookDiff {
    /// Cell-level differences across all worksheets.
    pub cells: Vec<XlsxCellDiff>,
    /// Workbook and sheet-scoped defined-name definition differences.
    pub defined_names: Vec<XlsxDefinedNameDiff>,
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

    /// Returns the old array or data-table formula range extent, if any.
    pub fn old_formula_ref(&self) -> Option<&str> {
        self.old.as_ref().and_then(|s| s.formula_ref.as_deref())
    }

    /// Returns the new array or data-table formula range extent, if any.
    pub fn new_formula_ref(&self) -> Option<&str> {
        self.new.as_ref().and_then(|s| s.formula_ref.as_deref())
    }

    /// Returns the resolved defined-name bindings in the old workbook.
    pub fn old_defined_names(&self) -> &[(String, String)] {
        self.old
            .as_ref()
            .map_or(&[], |s| s.defined_names.as_slice())
    }

    /// Returns the resolved defined-name bindings in the new workbook.
    pub fn new_defined_names(&self) -> &[(String, String)] {
        self.new
            .as_ref()
            .map_or(&[], |s| s.defined_names.as_slice())
    }

    /// Returns `true` when the formula expression, range extent, or defined-name
    /// binding changed, was added, or was removed.
    pub fn formula_changed(&self) -> bool {
        self.old_formula() != self.new_formula()
            || self.old_formula_ref() != self.new_formula_ref()
            || self.old_defined_names() != self.new_defined_names()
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
    diff_xlsx_workbook(old_bytes, new_bytes, context).map(|diff| diff.cells)
}

/// Compares two `.xlsx` workbooks across cells, array and data-table scopes,
/// and workbook defined names.
///
/// # Errors
///
/// Returns an error if either workbook is not a valid XLSX archive or exceeds
/// the limits or deadline of `context`.
#[cold]
#[inline(never)]
pub fn diff_xlsx_workbook(
    old_bytes: &[u8],
    new_bytes: &[u8],
    context: &Context,
) -> weavon_core::Result<XlsxWorkbookDiff> {
    diff_xlsx_inner(old_bytes, new_bytes, context).map_err(Into::into)
}

#[cold]
#[inline(never)]
fn diff_xlsx_inner(
    old_bytes: &[u8],
    new_bytes: &[u8],
    context: &Context,
) -> Result<XlsxWorkbookDiff> {
    let mut old_book = inspect_workbook(old_bytes, context)?;
    let mut new_book = inspect_workbook(new_bytes, context)?;

    let mut sheet_order: Vec<String> = Vec::new();
    for (name, _) in old_book.sheets.iter().chain(&new_book.sheets) {
        if !sheet_order.contains(name) {
            sheet_order.push(name.clone());
        }
    }

    let mut cells = Vec::new();
    for sheet in sheet_order {
        let mut left_it = old_book
            .sheets
            .iter_mut()
            .find(|(n, _)| *n == sheet)
            .map(|(_, c)| std::mem::take(c))
            .unwrap_or_default()
            .into_iter();
        let mut right_it = new_book
            .sheets
            .iter_mut()
            .find(|(n, _)| *n == sheet)
            .map(|(_, c)| std::mem::take(c))
            .unwrap_or_default()
            .into_iter();
        let mut left = left_it.next();
        let mut right = right_it.next();
        while left.is_some() || right.is_some() {
            let ord = match (&left, &right) {
                (Some((lp, _)), Some((rp, _))) => lp.cmp(rp),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => break,
            };
            let (pos, old_state, new_state) = match ord {
                Ordering::Equal => {
                    let Some((lp, ls)) = left.take() else { break };
                    let Some((_, rs)) = right.take() else { break };
                    left = left_it.next();
                    right = right_it.next();
                    if ls == rs {
                        continue;
                    }
                    (lp, Some(ls), Some(rs))
                }
                Ordering::Less => {
                    let Some((lp, ls)) = left.take() else { break };
                    left = left_it.next();
                    (lp, Some(ls), None)
                }
                Ordering::Greater => {
                    let Some((rp, rs)) = right.take() else { break };
                    right = right_it.next();
                    (rp, None, Some(rs))
                }
            };
            cells.push(XlsxCellDiff {
                sheet: sheet.clone(),
                cell: format_a1(pos.0, pos.1),
                old: old_state,
                new: new_state,
            });
        }
    }

    let defined_names = diff_defined_names(&old_book.defined_names, &new_book.defined_names);
    Ok(XlsxWorkbookDiff {
        cells,
        defined_names,
    })
}

fn cmp_named(a: &NamedEntry, b: &NamedEntry) -> Ordering {
    a.sheet
        .cmp(&b.sheet)
        .then_with(|| cmp_ascii_ci(&a.name, &b.name))
}

#[cold]
#[inline(never)]
fn diff_defined_names(old: &[NamedEntry], new: &[NamedEntry]) -> Vec<XlsxDefinedNameDiff> {
    let mut diffs = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < old.len() || j < new.len() {
        let (entry, old_v, new_v) = match (old.get(i), new.get(j)) {
            (Some(l), Some(r)) => match cmp_named(l, r) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                    if l.target == r.target {
                        continue;
                    }
                    (r, Some(l.target.clone()), Some(r.target.clone()))
                }
                Ordering::Less => {
                    i += 1;
                    (l, Some(l.target.clone()), None)
                }
                Ordering::Greater => {
                    j += 1;
                    (r, None, Some(r.target.clone()))
                }
            },
            (Some(l), None) => {
                i += 1;
                (l, Some(l.target.clone()), None)
            }
            (None, Some(r)) => {
                j += 1;
                (r, None, Some(r.target.clone()))
            }
            (None, None) => break,
        };
        diffs.push(XlsxDefinedNameDiff {
            name: entry.name.clone(),
            sheet: entry.sheet.clone(),
            old: old_v,
            new: new_v,
        });
    }
    diffs
}

type SheetSnapshot = (String, Vec<(CellPos, XlsxCellState)>);
pub(super) type SharedMasters = Vec<(u32, CellPos, String)>;

struct NamedEntry {
    sheet: Option<String>,
    name: String,
    target: String,
}

struct BookSnapshot {
    sheets: Vec<SheetSnapshot>,
    defined_names: Vec<NamedEntry>,
}

struct RangeFormula {
    r1: usize,
    c1: usize,
    r2: usize,
    c2: usize,
    range_ref: String,
    formula: String,
    defined_names: Vec<(String, String)>,
}

pub(crate) fn parse_range_coords(text: &str) -> Option<(usize, usize, usize, usize)> {
    let text = text.trim();
    let (a, b) = text.split_once(':').unwrap_or((text, text));
    let (r1, c1) = parse_ref_coordinate(a)?;
    let (r2, c2) = parse_ref_coordinate(b)?;
    Some((r1.min(r2), c1.min(c2), r1.max(r2), c1.max(c2)))
}

#[cold]
#[inline(never)]
fn read_defined_names(book: &Book<'_>) -> Vec<DefinedNameDef> {
    let mut defs = Vec::new();
    if let Some(list) = book.document.root.child(&book.ns, "definedNames") {
        for node in list.children_ns(&book.ns, "definedName") {
            let Some(name) = node.attr_unqualified("name").filter(|n| !n.is_empty()) else {
                continue;
            };
            let local_sheet_id = node
                .attr_unqualified("localSheetId")
                .and_then(|s| weavon_data::parse_usize(s.trim()));
            defs.push(DefinedNameDef {
                name: name.to_owned(),
                local_sheet_id,
                target: node.text().trim().to_owned(),
            });
        }
    }
    defs
}

fn resolve_defined_names(
    formula: &str,
    sheet_idx: usize,
    sheet_names: &[String],
    defs: &[DefinedNameDef],
) -> Vec<(String, String)> {
    expand_defined_names(formula, sheet_idx, sheet_names, defs, true).2
}

#[cold]
#[inline(never)]
fn data_table_formula(f: &CellFormula<'_>) -> String {
    let r1 = f.r1.as_deref().map_or("", str::trim);
    let r2 = f.r2.as_deref().map_or("", str::trim);
    let mut out = String::from("=TABLE(");
    if f.dt2d || f.dtr {
        out.push_str(r1);
        out.push(',');
        if f.dt2d {
            out.push_str(r2);
        }
    } else {
        out.push(',');
        out.push_str(r1);
    }
    out.push(')');
    let mut open = false;
    let mut tag = |out: &mut String, part: &str| {
        out.push(if open { ',' } else { '[' });
        open = true;
        out.push_str(part);
    };
    if f.dt2d && (r1.is_empty() || r2.is_empty() || f.dtr) {
        tag(&mut out, "dt2D");
        if f.dtr {
            tag(&mut out, "dtr");
        }
    } else if !f.dt2d {
        if f.dtr && (r1.is_empty() || !r2.is_empty()) {
            tag(&mut out, "dtr");
        }
        if !r2.is_empty() {
            tag(&mut out, "r2=");
            out.push_str(r2);
        }
    }
    if open {
        out.push(']');
    }
    out
}

fn normalize_formula_text(raw: &str) -> String {
    let trimmed = raw.strip_prefix('=').unwrap_or(raw);
    if trimmed.is_empty() {
        "=".to_owned()
    } else {
        weavon_data::concat2("=", trimmed)
    }
}

#[cold]
#[inline(never)]
fn inspect_workbook(bytes: &[u8], context: &Context) -> Result<BookSnapshot> {
    let mut book = Book::open(bytes, context)?;
    book.native = true;
    book.load(false, TextForm::default())?;
    let sheet_names: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).gather();
    let defs = read_defined_names(&book);
    let mut named_entries = Vec::with_capacity(defs.len());
    for d in &defs {
        named_entries.push(NamedEntry {
            sheet: d
                .local_sheet_id
                .and_then(|idx| sheet_names.get(idx).cloned()),
            name: d.name.clone(),
            target: d.target.clone(),
        });
    }
    named_entries.sort_cold_by(cmp_named);

    let mut snapshots = Vec::new();
    for (sheet_idx, SheetRef { name, rel_id, .. }) in
        std::mem::take(&mut book.sheets).into_iter().enumerate()
    {
        context.check_deadline()?;
        let path = book.sheet_path(rel_id.as_deref())?;
        let part = book.package.read(&path)?;
        let (_, found) = read_sheet(&book, &part, false)?;
        let mut entries = Vec::new();
        if let Some(mut cells) = found {
            sort_keep_last(&mut cells, |cell| cell.place);
            let shared_masters = collect_shared_masters(&cells);
            let mut range_formulas = Vec::new();
            for cell in &cells {
                let Some(f) = cell.formula.as_deref() else {
                    continue;
                };
                if !matches!(f.kind, FormulaKind::Array | FormulaKind::DataTable) {
                    continue;
                }
                let Some(range_ref) = f.range_ref.as_deref().map(str::trim) else {
                    continue;
                };
                let Some((r1, c1, r2, c2)) = parse_range_coords(range_ref) else {
                    continue;
                };
                let raw = f.text.as_ref();
                let formula = if f.kind == FormulaKind::DataTable {
                    data_table_formula(f)
                } else {
                    normalize_formula_text(raw)
                };
                range_formulas.push(RangeFormula {
                    r1,
                    c1,
                    r2,
                    c2,
                    range_ref: range_ref.to_owned(),
                    formula,
                    defined_names: resolve_defined_names(raw, sheet_idx, &sheet_names, &defs),
                });
            }
            for cell in &cells {
                let state = cell_state(
                    &book,
                    cell,
                    sheet_idx,
                    &sheet_names,
                    &shared_masters,
                    &range_formulas,
                    &defs,
                );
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
    Ok(BookSnapshot {
        sheets: snapshots,
        defined_names: named_entries,
    })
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

#[cold]
#[inline(never)]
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

#[cold]
#[inline(never)]
fn cell_state(
    book: &Book<'_>,
    cell: &SheetCell<'_>,
    sheet_idx: usize,
    sheet_names: &[String],
    shared_masters: &SharedMasters,
    range_formulas: &[RangeFormula],
    defs: &[DefinedNameDef],
) -> XlsxCellState {
    let decoded = decode_typed_value(book, cell);
    let cached_of = || {
        if cell.has_value && (decoded != SheetValue::Empty || cell.kind == CellKind::Formula) {
            Some(decoded.clone())
        } else {
            None
        }
    };
    if let Some(formula) = &cell.formula {
        let raw = resolve_formula_text(cell, formula, shared_masters).unwrap_or_default();
        let formula_ref = matches!(formula.kind, FormulaKind::Array | FormulaKind::DataTable)
            .then(|| {
                formula
                    .range_ref
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .flatten();
        let defined_names = resolve_defined_names(&raw, sheet_idx, sheet_names, defs);
        let cached = cached_of();
        let display = if formula.kind == FormulaKind::DataTable {
            data_table_formula(formula)
        } else {
            normalize_formula_text(&raw)
        };
        return XlsxCellState {
            formula: Some(display),
            formula_ref,
            defined_names,
            value: SheetValue::Empty,
            uncached: cached.is_none(),
            cached,
        };
    }
    if let Some(rf) = range_formulas.iter().find(|rf| {
        (rf.r1..=rf.r2).contains(&cell.place.0) && (rf.c1..=rf.c2).contains(&cell.place.1)
    }) {
        let cached = cached_of();
        return XlsxCellState {
            formula: Some(rf.formula.clone()),
            formula_ref: Some(rf.range_ref.clone()),
            defined_names: rf.defined_names.clone(),
            value: SheetValue::Empty,
            uncached: cached.is_none(),
            cached,
        };
    }
    XlsxCellState {
        formula: None,
        formula_ref: None,
        defined_names: Vec::new(),
        value: decoded,
        cached: None,
        uncached: false,
    }
}

#[cold]
#[inline(never)]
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
        CellKind::Error => {
            if value.is_empty() {
                SheetValue::Empty
            } else {
                SheetValue::Error(value.to_owned())
            }
        }
        CellKind::Formula => {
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

    fn workbook_with_names(rows: &str, defined_names: &str) -> Vec<u8> {
        let mut zip = weavon_archive::zip::ArchiveWriter::new();
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
        let types_ns = "http://schemas.openxmlformats.org/package/2006/content-types";
        let sml = "application/vnd.openxmlformats-officedocument.spreadsheetml";
        let _ = zip.write_deflated(
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{types_ns}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{sml}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{sml}.worksheet+xml"/></Types>"#
            )
            .as_bytes(),
        );
        let _ = zip.write_deflated(
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{pkg}"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            )
            .as_bytes(),
        );
        let _ = zip.write_deflated(
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<Relationships xmlns="{pkg}"><Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
            )
            .as_bytes(),
        );
        let _ = zip.write_deflated(
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{S}" xmlns:r="{rel}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets><definedNames>{defined_names}</definedNames></workbook>"#
            )
            .as_bytes(),
        );
        let _ = zip.write_deflated(
            "xl/worksheets/sheet1.xml",
            format!(r#"<worksheet xmlns="{S}"><sheetData>{rows}</sheetData></worksheet>"#)
                .as_bytes(),
        );
        zip.finish().unwrap()
    }

    #[test]
    fn diff_xlsx_distinguishes_error_values_from_matching_text() {
        let old_lit =
            sheet(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>#DIV/0!</t></is></c></row>"#);
        let new_lit = sheet(r#"<row r="1"><c r="A1" t="e"><v>#DIV/0!</v></c></row>"#);
        let lit_diffs = diff_xlsx(&old_lit, &new_lit, &Context::pure()).unwrap();
        assert_eq!(lit_diffs.len(), 1, "{lit_diffs:?}");
        assert!(lit_diffs[0].value_changed());
        assert!(lit_diffs[0].has_formula_or_type_change());

        let old_cached =
            sheet(r#"<row r="1"><c r="A1" t="str"><f>1/0</f><v>#DIV/0!</v></c></row>"#);
        let new_cached = sheet(r#"<row r="1"><c r="A1" t="e"><f>1/0</f><v>#DIV/0!</v></c></row>"#);
        let cached_diffs = diff_xlsx(&old_cached, &new_cached, &Context::pure()).unwrap();
        assert_eq!(cached_diffs.len(), 1, "{cached_diffs:?}");
        assert!(cached_diffs[0].cached_changed());
    }

    #[test]
    fn diff_xlsx_detects_array_range_shrink_and_defined_name_retarget() {
        let wide_array = sheet(concat!(
            r#"<row r="1"><c r="A1"><f t="array" ref="A1:A2">B1:B2*2</f><v>2</v></c><c r="B1"><v>1</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>2</v></c></row>"#,
        ));
        let narrow_array = sheet(concat!(
            r#"<row r="1"><c r="A1"><f t="array" ref="A1">B1:B2*2</f><v>2</v></c><c r="B1"><v>1</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>2</v></c></row>"#,
        ));
        let array_diffs = diff_xlsx(&wide_array, &narrow_array, &Context::pure()).unwrap();
        assert_eq!(array_diffs.len(), 2, "{array_diffs:?}");
        assert_eq!(array_diffs[0].cell, "A1");
        assert!(array_diffs[0].formula_changed());
        assert_eq!(array_diffs[1].cell, "A2");
        assert!(array_diffs[1].formula_changed());
        assert!(array_diffs[1].value_changed());
        assert!(array_diffs[1].cached_changed());

        let rows = concat!(
            r#"<row r="1"><c r="A1"><v>3</v></c><c r="B1"><f>Rate</f><v>3</v></c></row>"#,
            r#"<row r="2"><c r="A2"><v>3</v></c></row>"#,
        );
        let old_name =
            workbook_with_names(rows, r#"<definedName name="Rate">Data!$A$1</definedName>"#);
        let new_name =
            workbook_with_names(rows, r#"<definedName name="Rate">Data!$A$2</definedName>"#);
        let name_diffs = diff_xlsx(&old_name, &new_name, &Context::pure()).unwrap();
        assert_eq!(name_diffs.len(), 1, "{name_diffs:?}");
        assert_eq!(name_diffs[0].cell, "B1");
        assert!(name_diffs[0].formula_changed());

        let imp_a = sheet(r#"<row r="1"><c r="A1"><v>2</v></c><c><f>A1*2</f><v>4</v></c></row>"#);
        let imp_b = sheet(r#"<row r="1"><c r="A1"><v>2</v></c><c><f>A1*3</f><v>4</v></c></row>"#);
        let imp_diffs = diff_xlsx(&imp_a, &imp_b, &Context::pure()).unwrap();
        assert_eq!(imp_diffs.len(), 1, "{imp_diffs:?}");
        assert_eq!(imp_diffs[0].cell, "B1");
        assert!(imp_diffs[0].formula_changed());
    }

    #[test]
    fn diff_xlsx_detects_data_table_input_and_orientation_changes() {
        let make = |attrs: &str| {
            sheet(&format!(
                concat!(
                    r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>D1*2+E1*3</f><v>10</v></c><c r="D1"><v>2</v></c><c r="E1"><v>2</v></c></row>"#,
                    r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="dataTable" ref="B2:B3" {attrs}/><v>10</v></c></row>"#,
                    r#"<row r="3"><c r="A3"><v>2</v></c><c r="B3"><v>10</v></c></row>"#,
                ),
                attrs = attrs,
            ))
        };
        for (old_attrs, new_attrs) in [
            (r#"r1="D1""#, r#"r1="E1""#),
            (r#"dt2D="1" r1="D1" r2="E1""#, r#"dt2D="1" r1="E1" r2="D1""#),
            (r#"r1="D1""#, r#"r1="D1" dtr="1""#),
        ] {
            let diffs = diff_xlsx(&make(old_attrs), &make(new_attrs), &Context::pure()).unwrap();
            assert_eq!(diffs.len(), 2, "{old_attrs} vs {new_attrs}: {diffs:?}");
            assert_eq!(diffs[0].cell, "B2");
            assert!(diffs[0].formula_changed(), "{diffs:?}");
            assert_eq!(diffs[1].cell, "B3");
            assert!(diffs[1].formula_changed(), "{diffs:?}");
        }
    }

    #[test]
    fn parse_range_coords_handles_absolute_mixed_single_reversed_and_bounds() {
        assert_eq!(parse_range_coords("$B$2:$B$3"), Some((2, 2, 3, 2)));
        assert_eq!(parse_range_coords("B2:B$3"), Some((2, 2, 3, 2)));
        assert_eq!(parse_range_coords("$B$2"), Some((2, 2, 2, 2)));
        assert_eq!(parse_range_coords("$B$3:$B$2"), Some((2, 2, 3, 2)));
        assert_eq!(parse_range_coords("$C$4:$A$2"), Some((2, 1, 4, 3)));
        assert_eq!(
            parse_range_coords("$XFD$1048576"),
            Some((1_048_576, 16_384, 1_048_576, 16_384))
        );
        for invalid in [
            "$XFE$1",
            "$A$1048577",
            "$A$0",
            "$$B$2",
            "B$$2",
            "B2:B3:B4",
            "",
            "$B$2:",
        ] {
            assert_eq!(parse_range_coords(invalid), None, "{invalid}");
        }
        assert_eq!(super::super::coordinate("$B$2"), None);
        assert_eq!(super::super::coordinate("B$2"), None);
    }

    #[test]
    fn diff_xlsx_distinguishes_all_data_table_mode_and_missing_input_combinations() {
        let make = |ref_attr: &str, attrs: &str| {
            sheet(&format!(
                concat!(
                    r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>D1*2+E1*3</f><v>10</v></c><c r="D1"><v>2</v></c><c r="E1"><v>2</v></c></row>"#,
                    r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="dataTable" ref="{ref_attr}" {attrs}/><v>10</v></c></row>"#,
                    r#"<row r="3"><c r="A3"><v>2</v></c><c r="B3"><v>10</v></c></row>"#,
                ),
                ref_attr = ref_attr,
                attrs = attrs,
            ))
        };

        let mut forms: Vec<(String, Vec<u8>)> = Vec::new();
        for dt2d in [false, true] {
            for dtr in [false, true] {
                for r1 in ["", "D1"] {
                    for r2 in ["", "D1"] {
                        let mut attrs = String::new();
                        if dt2d {
                            attrs.push_str(r#" dt2D="1""#);
                        }
                        if dtr {
                            attrs.push_str(r#" dtr="1""#);
                        }
                        if !r1.is_empty() {
                            attrs.push_str(&format!(r#" r1="{r1}""#));
                        }
                        if !r2.is_empty() {
                            attrs.push_str(&format!(r#" r2="{r2}""#));
                        }
                        forms.push((attrs.trim().to_owned(), make("B2:B3", attrs.trim())));
                    }
                }
            }
        }
        for i in 0..forms.len() {
            for j in (i + 1)..forms.len() {
                let diffs = diff_xlsx(&forms[i].1, &forms[j].1, &Context::pure()).unwrap();
                assert_eq!(
                    diffs.len(),
                    2,
                    "collision between '{}' and '{}': {diffs:?}",
                    forms[i].0,
                    forms[j].0
                );
                assert!(diffs[0].formula_changed(), "{diffs:?}");
                assert!(diffs[1].formula_changed(), "{diffs:?}");
            }
        }

        assert!(
            diff_xlsx(
                &make("B2:B3", r#"r1="D1""#),
                &make("B2:B3", r#"r1="D1" dtr="false" dt2D="0""#),
                &Context::pure()
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            diff_xlsx(
                &make("B2:B3", r#"dt2D="1" r1="D1" r2="E1""#),
                &make("B2:B3", r#"dt2D="true" r1="D1" r2="E1" dtr="0""#),
                &Context::pure()
            )
            .unwrap()
            .is_empty()
        );

        let abs_diffs = diff_xlsx(
            &make("$B$2:$B$3", r#"r1="D1""#),
            &make("$B$2:$B$3", r#"dt2D="1" r2="D1""#),
            &Context::pure(),
        )
        .unwrap();
        assert_eq!(abs_diffs.len(), 2, "{abs_diffs:?}");
        assert_eq!(abs_diffs[0].cell, "B2");
        assert_eq!(abs_diffs[1].cell, "B3");
        assert!(abs_diffs[0].formula_changed());
        assert!(abs_diffs[1].formula_changed());
    }
}
