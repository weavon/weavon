use weavon_archive::xml::Splice;
use weavon_core::Diagnostic;
use weavon_core::locator::{ColNo, RowNo};

use super::sheet::{Area, cell_at, item_text, parse_cell};
use crate::edit::markup;
use crate::edit::opc::{ContentTypes, Rels};
use crate::edit::session::{Parts, Session};
use crate::edit::tree::{Tree, Vocab, XmlPart};
use crate::edit::types::EditResult;
use crate::gather::Gather as _;
use crate::texts::Quoted;
use crate::xlsx::calc::{
    CalcBook, CalcCell, CalcValue, XLSX_FORMULA_UNCACHED_CODE, format_a1, format_calc_number,
    parse_error_code, shift_shared_formula,
};

const MAX_EDIT_UNCACHED_WARNINGS: usize = 32;

/// The children of `workbook` that come after `calcPr`, in schema order.
const AFTER_CALC: &[&str] = &[
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

pub(super) struct Book {
    pub(super) workbook: XmlPart,
    pub(super) rels: Rels,
    pub(super) sheets: Vec<SheetRef>,
}

#[derive(Debug, Clone)]
pub(super) struct SheetRef {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) worksheet: bool,
}

impl Book {
    pub(super) fn open(parts: &mut Parts<'_>) -> EditResult<Self> {
        let root = Rels::load(parts, "")?;
        let path = root
            .first("officeDocument")
            .map_or_else(|| "xl/workbook.xml".to_owned(), |(_, path)| path);
        let workbook = parts.xml(&path)?;
        let rels = Rels::load(parts, &path)?;
        let tree = &workbook.tree;
        if !tree.is(0, Vocab::Spreadsheet, "workbook") {
            return Err(edit_err!(
                Parse,
                "The part {} is not a SpreadsheetML workbook",
                path
            ));
        }
        let mut sheets = Vec::new();
        if let Some(list) = tree.child(0, Vocab::Spreadsheet, "sheets") {
            for node in tree.children(list) {
                if !tree.is(node, Vocab::Spreadsheet, "sheet") {
                    continue;
                }
                let bad = || edit_err!(Parse, "A sheet entry of {} is not valid", path);
                let rel = tree
                    .rel_id(node)
                    .and_then(|id| rels.get(id))
                    .ok_or_else(bad)?;
                sheets.push(SheetRef {
                    name: tree.attr(node, "name").ok_or_else(bad)?.to_owned(),
                    path: rels.target(rel).ok_or_else(bad)?,
                    worksheet: rel.is("worksheet"),
                });
            }
        }
        Ok(Book {
            workbook,
            rels,
            sheets,
        })
    }

    pub(super) fn sheet(
        &self,
        session: &Session<'_>,
        name: &str,
        ambiguity_area: Option<Area>,
    ) -> EditResult<&SheetRef> {
        let found = match self.sheets.iter().find(|sheet| sheet.name == name) {
            Some(sheet) => sheet,
            None => {
                let lower = name.to_lowercase();
                let mut matches = self
                    .sheets
                    .iter()
                    .filter(|sheet| sheet.name.to_lowercase() == lower);
                match (matches.next(), matches.next()) {
                    (Some(sheet), None) => sheet,
                    (Some(_), Some(_)) => {
                        let mut error = edit_err!(
                            AmbiguousLocator,
                            "More than one sheet has the name {} in other case",
                            Quoted(name)
                        );
                        let area = ambiguity_area.or_else(|| {
                            Area::new(cell_at(1, 1)?, cell_at(ColNo::MAX, RowNo::MAX)?)
                        });
                        for sheet in self
                            .sheets
                            .iter()
                            .filter(|sheet| sheet.name.to_lowercase() == lower)
                        {
                            if let Some(locator) =
                                area.and_then(|area| session.locate(area.part(&sheet.name)).ok())
                            {
                                error = error.with_secondary(
                                    locator,
                                    say!("The sheet {}", Quoted(&sheet.name)),
                                );
                            }
                        }
                        return Err(error);
                    }
                    (None, _) => {
                        let names: Vec<&str> =
                            self.sheets.iter().map(|sheet| sheet.name.as_str()).gather();
                        return Err(edit_err!(
                            NotFound,
                            "The workbook has no sheet {}. Its sheets are {}",
                            Quoted(name),
                            format_args!("{names:?}")
                        ));
                    }
                }
            }
        };
        if !found.worksheet {
            return Err(edit_err!(
                Unsupported,
                "The sheet {} is not a worksheet",
                Quoted(&found.name)
            ));
        }
        Ok(found)
    }

    pub(super) fn defined(
        &self,
        session: &Session<'_>,
        name: &str,
    ) -> EditResult<(&SheetRef, Area)> {
        let tree = &self.workbook.tree;
        let names: Vec<(bool, String)> = tree
            .find(Vocab::Spreadsheet, "definedName")
            .filter(|&node| {
                tree.attr(node, "name")
                    .is_some_and(|known| known.eq_ignore_ascii_case(name))
            })
            .filter_map(|node| {
                let text = tree.el(node)?.text().to_string();
                Some((tree.attr(node, "localSheetId").is_none(), text))
            })
            .gather();
        let global: Vec<&String> = names
            .iter()
            .filter(|(global, _)| *global)
            .map(|(_, text)| text)
            .gather();
        let candidates = if global.is_empty() {
            names.iter().map(|(_, text)| text).gather()
        } else {
            global
        };
        let chosen = match candidates.as_slice() {
            [one] => *one,
            [] => {
                return Err(edit_err!(
                    NotFound,
                    "The workbook has no defined name {}",
                    Quoted(name)
                ));
            }
            _ => {
                let mut error = edit_err!(
                    AmbiguousLocator,
                    "More than one sheet defines the name {}",
                    Quoted(name)
                );
                for text in candidates {
                    if let Some(locator) = parse_reference(text)
                        .and_then(|(sheet, area)| session.locate(area.part(&sheet)).ok())
                    {
                        error = error.with_secondary(
                            locator,
                            say!("The name {} is {}", Quoted(name), Quoted(text)),
                        );
                    }
                }
                return Err(error);
            }
        };
        let (sheet, area) = parse_reference(chosen).ok_or_else(|| {
            edit_err!(
                Unsupported,
                "The defined name {} is {}, not one cell range of one sheet",
                Quoted(name),
                Quoted(chosen)
            )
        })?;
        Ok((self.sheet(session, &sheet, Some(area))?, area))
    }

    pub(super) fn has_formulas(&self, parts: &mut Parts<'_>) -> EditResult<bool> {
        for sheet in self.sheets.iter().filter(|sheet| sheet.worksheet) {
            let part = parts.xml(&sheet.path)?;
            let tree = &part.tree;
            if tree.find(Vocab::Spreadsheet, "f").next().is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn strings_path(&self, parts: &Parts<'_>) -> Option<String> {
        self.rels
            .first("sharedStrings")
            .map(|(_, path)| path)
            .filter(|path| parts.has(path))
    }

    pub(super) fn strings(&self, parts: &mut Parts<'_>) -> EditResult<Vec<String>> {
        let Some(path) = self.strings_path(parts) else {
            return Ok(Vec::new());
        };
        let part = parts.xml(&path)?;
        let tree = &part.tree;
        Ok(tree
            .children(0)
            .filter(|&item| tree.is(item, Vocab::Spreadsheet, "si"))
            .map(|item| item_text(tree, item))
            .gather())
    }
}

fn parse_reference(text: &str) -> Option<(String, Area)> {
    let text = text.trim();
    let (sheet, area) = match text.strip_prefix('\'') {
        Some(quoted) => {
            let mut name = String::new();
            let mut rest = quoted;
            loop {
                let at = rest.find('\'')?;
                name.push_str(rest.get(..at)?);
                rest = rest.get(at + 1..)?;
                match rest.strip_prefix('\'') {
                    Some(after) => {
                        name.push('\'');
                        rest = after;
                    }
                    None => break,
                }
            }
            (name, rest.strip_prefix('!')?)
        }
        None => {
            let (sheet, area) = text.split_once('!')?;
            (sheet.to_owned(), area)
        }
    };
    if sheet.is_empty() || sheet.contains([':', '\\', '/', '?', '*', '[', ']']) {
        return None;
    }
    Some((sheet, Area::parse(area)?))
}

/// Recalculates supported formula cells across the workbook after a cell edit.
/// Unsupported formulas (such as array formulas or unknown functions) lose
/// their stale cached `<v>` and record a `W_XLSX_FORMULA_UNCACHED` warning.
#[cold]
#[inline(never)]
pub(super) fn values_changed(
    session: &mut Session<'_>,
    book: &Book,
    formulas_changed: bool,
) -> EditResult<()> {
    let worksheets: Vec<&SheetRef> = book
        .sheets
        .iter()
        .filter(|sheet| sheet.worksheet && session.parts.has(&sheet.path))
        .gather();
    let mut parts: Vec<(&SheetRef, XmlPart)> = Vec::with_capacity(worksheets.len());
    let mut any_formulas = false;
    let mut needs_strings = false;
    for sheet in worksheets {
        let part = session.parts.xml(&sheet.path)?;
        any_formulas |= part.tree.find(Vocab::Spreadsheet, "f").next().is_some();
        needs_strings = needs_strings
            || part
                .tree
                .find(Vocab::Spreadsheet, "c")
                .any(|c| part.tree.attr(c, "t") == Some("s"));
        parts.push((sheet, part));
    }
    if !any_formulas {
        return recalculate(session, book, formulas_changed);
    }
    let strings = if needs_strings {
        book.strings(&mut session.parts)?
    } else {
        Vec::new()
    };
    let sheet_names: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).gather();
    let mut calc = CalcBook::new(sheet_names);
    let mut sheet_arrays: Vec<Vec<Area>> = Vec::with_capacity(parts.len());

    for (sheet, part) in &parts {
        let sheet_idx = book
            .sheets
            .iter()
            .position(|s| s.path == sheet.path)
            .unwrap_or(0);
        sheet_arrays.push(load_sheet_into_calc(
            &mut calc, sheet_idx, &part.tree, &strings,
        ));
    }

    let mut extra_warnings = 0usize;
    for ((sheet, part), arrays) in parts.into_iter().zip(sheet_arrays) {
        let sheet_idx = book
            .sheets
            .iter()
            .position(|s| s.path == sheet.path)
            .unwrap_or(0);
        let splices = apply_recalc_to_sheet(
            &mut calc,
            sheet_idx,
            &sheet.name,
            &part.tree,
            &arrays,
            &mut session.warnings,
            &mut extra_warnings,
        );
        if !splices.is_empty() {
            session.parts.splice(&part, splices)?;
        }
    }
    if extra_warnings > 0 {
        session.warnings.push(Diagnostic::warning(
            XLSX_FORMULA_UNCACHED_CODE,
            weavon_data::concat3(
                &weavon_data::usize_str(extra_warnings),
                " additional formula cells could not be recalculated; ",
                "cached results cleared",
            ),
        ));
    }
    recalculate(session, book, formulas_changed)
}

#[cold]
#[inline(never)]
fn load_sheet_into_calc(
    calc: &mut CalcBook,
    sheet_idx: usize,
    tree: &Tree,
    strings: &[String],
) -> Vec<Area> {
    let arrays: Vec<Area> = tree
        .find(Vocab::Spreadsheet, "f")
        .filter(|&formula| tree.attr(formula, "t") == Some("array"))
        .filter_map(|formula| tree.attr(formula, "ref").and_then(Area::parse))
        .gather();
    let shared = collect_tree_shared_masters(tree);
    for cell in tree.find(Vocab::Spreadsheet, "c") {
        let Some(at) = tree.attr(cell, "r").and_then(parse_cell) else {
            continue;
        };
        let pos = (at.row.get() as usize, at.col.get() as usize);
        let value = tree_cell_calc_value(tree, cell, strings);
        let (formula, unsupported_formula) = match tree.child(cell, Vocab::Spreadsheet, "f") {
            Some(f_node) => {
                let kind = tree.attr(f_node, "t").unwrap_or("normal");
                let text = tree
                    .el(f_node)
                    .map(|el| el.text().to_string())
                    .unwrap_or_default();
                if matches!(kind, "array" | "dataTable") {
                    (None, true)
                } else if !text.is_empty() {
                    (Some(text), false)
                } else if kind == "shared"
                    && let Some(si) = tree.attr(f_node, "si").and_then(weavon_data::parse_u32)
                    && let Some((_, (br, bc), base)) = shared.iter().rfind(|(id, _, _)| *id == si)
                    && let Some(shifted) = shift_shared_formula(
                        base,
                        pos.0 as isize - *br as isize,
                        pos.1 as isize - *bc as isize,
                    )
                {
                    (Some(shifted), false)
                } else {
                    (None, true)
                }
            }
            None => (None, arrays.iter().any(|area| area.contains(at))),
        };
        calc.insert(
            sheet_idx,
            pos.0,
            pos.1,
            CalcCell::new(formula, unsupported_formula, value),
        );
    }
    arrays
}

#[cold]
#[inline(never)]
fn apply_recalc_to_sheet(
    calc: &mut CalcBook,
    sheet_idx: usize,
    sheet_name: &str,
    tree: &Tree,
    arrays: &[Area],
    warnings: &mut Vec<Diagnostic>,
    extra_warnings: &mut usize,
) -> Vec<Splice> {
    let mut splices = Vec::new();
    for cell in tree.find(Vocab::Spreadsheet, "c") {
        let Some(at) = tree.attr(cell, "r").and_then(parse_cell) else {
            continue;
        };
        let has_formula = tree.child(cell, Vocab::Spreadsheet, "f").is_some();
        let in_array = arrays.iter().any(|area| area.contains(at));
        if !has_formula && !in_array {
            continue;
        }
        let (row, col) = (at.row.get() as usize, at.col.get() as usize);
        if has_formula
            && !in_array
            && let Some(evaluated) = calc.evaluate_cell(sheet_idx, row, col)
        {
            if let Some(splice) = splice_formula_value(tree, cell, &evaluated) {
                splices.push(splice);
            }
            continue;
        }
        if let Some(v_node) = tree.child(cell, Vocab::Spreadsheet, "v") {
            splices.push(markup::remove(tree, v_node));
        }
        if has_formula {
            let coord = format_a1(row, col);
            let raw = tree
                .child(cell, Vocab::Spreadsheet, "f")
                .and_then(|f| tree.el(f))
                .map(|el| el.text().to_string())
                .unwrap_or_default();
            let label = raw.strip_prefix('=').unwrap_or(&raw);
            let msg = if label.is_empty() {
                weavon_data::concat_slices(&[
                    "Worksheet '",
                    sheet_name,
                    "' cell ",
                    &coord,
                    " has a formula that could not be recalculated; cached result cleared",
                ])
            } else {
                weavon_data::concat_slices(&[
                    "Worksheet '",
                    sheet_name,
                    "' cell ",
                    &coord,
                    " formula '=",
                    label,
                    "' could not be recalculated; cached result cleared",
                ])
            };
            if warnings.len() < MAX_EDIT_UNCACHED_WARNINGS {
                warnings.push(Diagnostic::warning(XLSX_FORMULA_UNCACHED_CODE, msg));
            } else {
                *extra_warnings += 1;
            }
        }
    }
    splices
}

fn collect_tree_shared_masters(tree: &Tree) -> Vec<(u32, (usize, usize), String)> {
    let mut masters = Vec::new();
    for cell in tree.find(Vocab::Spreadsheet, "c") {
        let Some(at) = tree.attr(cell, "r").and_then(parse_cell) else {
            continue;
        };
        let Some(f_node) = tree.child(cell, Vocab::Spreadsheet, "f") else {
            continue;
        };
        if tree.attr(f_node, "t") != Some("shared") {
            continue;
        }
        let Some(si) = tree.attr(f_node, "si").and_then(weavon_data::parse_u32) else {
            continue;
        };
        let text = tree
            .el(f_node)
            .map(|el| el.text().to_string())
            .unwrap_or_default();
        if !text.is_empty() {
            masters.push((si, (at.row.get() as usize, at.col.get() as usize), text));
        }
    }
    masters
}

fn tree_cell_calc_value(tree: &Tree, cell: usize, strings: &[String]) -> CalcValue {
    let kind = tree.attr(cell, "t").unwrap_or("n");
    if kind == "inlineStr" {
        let text = tree
            .child(cell, Vocab::Spreadsheet, "is")
            .map(|item| item_text(tree, item))
            .unwrap_or_default();
        return if text.is_empty() {
            CalcValue::Empty
        } else {
            CalcValue::Text(text)
        };
    }
    let Some(v_text) = tree
        .child(cell, Vocab::Spreadsheet, "v")
        .and_then(|v| tree.el(v))
        .map(|el| el.text().to_string())
    else {
        return CalcValue::Empty;
    };
    match kind {
        "s" => weavon_data::parse_usize(v_text.trim())
            .and_then(|idx| strings.get(idx))
            .map_or(CalcValue::Empty, |s| CalcValue::Text(s.clone())),
        "b" => CalcValue::Bool(matches!(v_text.trim(), "1" | "true" | "TRUE")),
        "e" => CalcValue::Error(parse_error_code(v_text.trim()).unwrap_or("#VALUE!")),
        "str" | "d" => CalcValue::Text(v_text),
        _ => v_text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map_or(CalcValue::Text(v_text), CalcValue::Number),
    }
}

#[cold]
#[inline(never)]
fn splice_formula_value(tree: &Tree, cell: usize, evaluated: &CalcValue) -> Option<Splice> {
    let (new_t, new_v): (Option<&'static str>, String) = match evaluated {
        CalcValue::Empty => (None, "0".to_owned()),
        CalcValue::Number(n) => (None, format_calc_number(*n)),
        CalcValue::Bool(b) => (Some("b"), if *b { "1" } else { "0" }.to_owned()),
        CalcValue::Text(s) => (Some("str"), s.clone()),
        CalcValue::Error(e) => (Some("e"), (*e).to_owned()),
    };
    let old_t = tree.attr(cell, "t");
    let old_v = tree
        .child(cell, Vocab::Spreadsheet, "v")
        .and_then(|v| tree.el(v))
        .map(|el| el.text().to_string());
    if old_t == new_t && old_v.as_deref() == Some(new_v.as_str()) {
        return None;
    }
    let mut out = markup::open_tag_without(tree, cell, &["t"]);
    if let Some(t) = new_t {
        out.extend_from_slice(b" t=\"");
        out.extend_from_slice(t.as_bytes());
        out.push(b'"');
    }
    out.push(b'>');
    let v_name = tree.sibling_name(cell, "v");
    let escaped = markup::text(&new_v);
    let v_elem = weavon_data::concat_slices(&["<", &v_name, ">", &escaped, "</", &v_name, ">"]);
    let mut wrote_v = false;
    for child in tree.children(cell) {
        if tree.is(child, Vocab::Spreadsheet, "v") {
            if !wrote_v {
                out.extend_from_slice(v_elem.as_bytes());
                wrote_v = true;
            }
        } else {
            out.extend_from_slice(tree.slice(tree.outer(child)));
            if tree.is(child, Vocab::Spreadsheet, "f")
                && !wrote_v
                && tree.child(cell, Vocab::Spreadsheet, "v").is_none()
            {
                out.extend_from_slice(v_elem.as_bytes());
                wrote_v = true;
            }
        }
    }
    if !wrote_v {
        out.extend_from_slice(v_elem.as_bytes());
    }
    let c_name = tree.sibling_name(cell, "c");
    out.extend_from_slice(b"</");
    out.extend_from_slice(c_name.as_bytes());
    out.push(b'>');
    Some(Splice {
        range: tree.outer(cell),
        bytes: out,
    })
}

/// An edit makes the cached values of formulas stale, and
/// `fullCalcOnLoad` makes a spreadsheet program compute each formula when it
/// opens the workbook. The calculation chain lists the formula cells, so a
/// formula that the edit writes or removes, `formulas_changed`, also makes
/// the chain stale.
pub(super) fn recalculate(
    session: &mut Session<'_>,
    book: &Book,
    formulas_changed: bool,
) -> EditResult<()> {
    let chain = book.rels.first("calcChain");
    if !formulas_changed && chain.is_none() && !book.has_formulas(&mut session.parts)? {
        return Ok(());
    }
    if let Some((rel, path)) = chain.filter(|_| formulas_changed) {
        let types = ContentTypes::load(&mut session.parts)?;
        if session.parts.has(&path) {
            session.parts.remove(&path)?;
        }
        if let Some(splice) = types.remove(&path) {
            session.parts.splice(&types.part, vec![splice])?;
        }
        book.rels.edit(&mut session.parts, |tree| {
            vec![markup::remove(tree, rel.node)]
        })?;
    }
    let tree = &book.workbook.tree;
    let splice = match tree.child(0, Vocab::Spreadsheet, "calcPr") {
        Some(calc) => markup::set_attr(tree, calc, "fullCalcOnLoad", "1"),
        None => {
            let name = tree.sibling_name(0, "calcPr");
            let element = markup::element(&name, &[("fullCalcOnLoad", "1")]);
            match tree.children(0).find(|&child| {
                tree.vocab(child) == Vocab::Spreadsheet && AFTER_CALC.contains(&tree.local(child))
            }) {
                Some(next) => {
                    let at = tree.outer(next).start;
                    markup::insert(at, element)
                }
                None => markup::append_child(tree, 0, &element),
            }
        }
    };
    session.parts.splice(&book.workbook, vec![splice])
}
