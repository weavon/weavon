use weavon_archive::xml::Splice;
use weavon_ast::SortCold as _;
use weavon_core::Diagnostic;
use weavon_core::locator::{ColNo, RowNo};

use super::Written;
use super::sheet::{Area, Grid, cell_at, item_text, parse_cell};
use crate::edit::markup;
use crate::edit::opc::{ContentTypes, Rels};
use crate::edit::session::{Parts, Session};
use crate::edit::tree::{Tree, Vocab, XmlPart};
use crate::edit::types::EditResult;
use crate::gather::Gather as _;
use crate::texts::{Quoted, list_has};
use crate::xlsx::calc::{
    CalcBook, CalcCell, CalcValue, CellKey, DefinedNameDef, DepRect, XLSX_FORMULA_UNCACHED_CODE,
    cell_key, expand_defined_names, format_a1, format_calc_number, parse_error_code,
    shift_shared_formula, uncached_warning,
};

const MAX_EDIT_UNCACHED_WARNINGS: usize = 32;

/// The children of `workbook` that come after `calcPr`, in schema order.
fn is_after_calc(local: &str) -> bool {
    list_has(
        xml!(
            "oleSize|customWorkbookViews|pivotCaches|smartTagPr|smartTagTypes|webPublishing|fileRecoveryPr|webPublishObjects|extLst"
        ),
        local,
    )
}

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
    #[cold]
    #[inline(never)]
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

    #[cold]
    #[inline(never)]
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

    #[cold]
    #[inline(never)]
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

#[cold]
#[inline(never)]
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

struct FormulaNode {
    key: CellKey,
    deps: Vec<DepRect>,
    opaque: bool,
    covers: Option<DepRect>,
}

struct RecalcContext {
    calc: CalcBook,
    strings: Vec<String>,
    sheet_names: Vec<String>,
    defined_names: Vec<DefinedNameDef>,
    formula_nodes: Vec<FormulaNode>,
}

struct DirtySet<'a> {
    keys: &'a [CellKey],
    ranges: &'a [DepRect],
    warnings: &'a mut Vec<Diagnostic>,
    extra_warnings: usize,
}

fn node_text(tree: &Tree, node: usize) -> String {
    tree.el(node)
        .map(|el| el.text().to_string())
        .unwrap_or_default()
}

struct SheetWork<'a> {
    idx: usize,
    sheet: &'a SheetRef,
    part: XmlPart,
    grid: Grid,
    ranges: Vec<Area>,
}

fn area_to_rect(sheet: usize, area: Area) -> DepRect {
    DepRect::new(
        sheet,
        area.from().row.get() as usize,
        area.from().col.get() as usize,
        area.to().row.get() as usize,
        area.to().col.get() as usize,
    )
}

#[cold]
#[inline(never)]
fn read_workbook_defined_names(tree: &Tree) -> Vec<DefinedNameDef> {
    let mut defs = Vec::new();
    for node in tree.find(Vocab::Spreadsheet, "definedName") {
        let Some(name) = tree.attr(node, "name").filter(|n| !n.is_empty()) else {
            continue;
        };
        let local_sheet_id = tree
            .attr(node, "localSheetId")
            .and_then(|s| weavon_data::parse_usize(s.trim()));
        defs.push(DefinedNameDef {
            name: name.to_owned(),
            local_sheet_id,
            target: node_text(tree, node).trim().to_owned(),
        });
    }
    defs
}

#[cold]
#[inline(never)]
fn propagate_dirty(edited_keys: &[CellKey], nodes: &[FormulaNode]) -> (Vec<CellKey>, Vec<DepRect>) {
    let mut dirty = vec![false; nodes.len()];
    let mut keys = edited_keys.to_vec();
    let mut ranges = Vec::new();

    for (idx, node) in nodes.iter().enumerate() {
        if node.opaque || edited_keys.contains(&node.key) {
            dirty[idx] = true;
            keys.push(node.key);
            if let Some(rect) = node.covers {
                ranges.push(rect);
            }
        }
    }

    let (mut ki, mut ri) = (0usize, 0usize);
    while ki < keys.len() || ri < ranges.len() {
        let (ke, re) = (keys.len(), ranges.len());
        for (idx, node) in nodes.iter().enumerate() {
            if dirty[idx] {
                continue;
            }
            let hit = keys[ki..ke]
                .iter()
                .any(|&k| node.deps.iter().any(|d| d.contains_key(k)))
                || ranges[ri..re]
                    .iter()
                    .any(|&r| node.deps.iter().any(|d| d.overlaps(r)));
            if hit {
                dirty[idx] = true;
                keys.push(node.key);
                if let Some(rect) = node.covers {
                    ranges.push(rect);
                }
            }
        }
        ki = ke;
        ri = re;
    }

    let mut formula_keys = Vec::new();
    for (flag, node) in dirty.into_iter().zip(nodes) {
        if flag {
            formula_keys.push(node.key);
        }
    }
    formula_keys.sort_cold();
    formula_keys.dedup();
    (formula_keys, ranges)
}

/// Recalculates affected formula cells across the workbook after a cell edit.
/// Unaffected worksheets and formulas stay untouched. Affected unsupported
/// formulas (such as array formulas, data tables, or unknown functions) lose
/// their stale cached `<v>` and record a `W_XLSX_FORMULA_UNCACHED` warning.
#[cold]
#[inline(never)]
pub(super) fn values_changed(
    session: &mut Session<'_>,
    book: &Book,
    written: &[Written],
    formulas_changed: bool,
) -> EditResult<()> {
    let mut parts: Vec<SheetWork<'_>> = Vec::new();
    let mut any_formulas = false;
    let mut needs_strings = false;
    for (idx, sheet) in book.sheets.iter().enumerate() {
        if !sheet.worksheet || !session.parts.has(&sheet.path) {
            continue;
        }
        let part = session.parts.xml(&sheet.path)?;
        let grid = Grid::read(&part.tree)?;
        any_formulas |= part.tree.find(Vocab::Spreadsheet, "f").next().is_some();
        needs_strings = needs_strings
            || part
                .tree
                .find(Vocab::Spreadsheet, "c")
                .any(|c| part.tree.attr(c, "t") == Some("s"));
        parts.push(SheetWork {
            idx,
            sheet,
            part,
            grid,
            ranges: Vec::new(),
        });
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
    let mut ctx = RecalcContext {
        calc: CalcBook::new(sheet_names.clone()),
        strings,
        sheet_names,
        defined_names: read_workbook_defined_names(&book.workbook.tree),
        formula_nodes: Vec::new(),
    };

    for item in &mut parts {
        item.ranges = load_sheet_into_calc(&mut ctx, item.idx, &item.part.tree, &item.grid);
    }

    let mut edited_keys = Vec::new();
    for w in written {
        if let Some(sheet_idx) = book.sheets.iter().position(|s| s.path == w.path) {
            for change in &w.cells {
                edited_keys.push(cell_key(
                    sheet_idx,
                    change.cell.row.get() as usize,
                    change.cell.col.get() as usize,
                ));
            }
        }
    }
    let (dirty_keys, dirty_ranges) = propagate_dirty(&edited_keys, &ctx.formula_nodes);

    let mut dirty = DirtySet {
        keys: &dirty_keys,
        ranges: &dirty_ranges,
        warnings: &mut session.warnings,
        extra_warnings: 0,
    };
    for item in parts {
        let splices = apply_recalc_to_sheet(
            &mut ctx.calc,
            item.idx,
            &item.sheet.name,
            &item.part.tree,
            &item.grid,
            &item.ranges,
            &mut dirty,
        );
        if !splices.is_empty() {
            session.parts.splice(&item.part, splices)?;
        }
    }
    let extra_warnings = dirty.extra_warnings;
    if extra_warnings > 0 {
        session.warnings.push(Diagnostic::warning(
            XLSX_FORMULA_UNCACHED_CODE,
            say!(
                "{} additional formula cells could not be recalculated; cached results cleared",
                extra_warnings
            ),
        ));
    }
    recalculate(session, book, formulas_changed)
}

#[cold]
#[inline(never)]
fn load_sheet_into_calc(
    ctx: &mut RecalcContext,
    sheet_idx: usize,
    tree: &Tree,
    grid: &Grid,
) -> Vec<Area> {
    let mut range_formulas: Vec<Area> = Vec::new();
    let mut shared: Vec<(u32, (usize, usize), String)> = Vec::new();
    for row in &grid.rows {
        for cell in &row.cells {
            let Some(f_node) = tree.child(cell.node, Vocab::Spreadsheet, "f") else {
                continue;
            };
            match tree.attr(f_node, "t") {
                Some("array" | "dataTable") => {
                    if let Some(area) = tree.attr(f_node, "ref").and_then(Area::parse) {
                        range_formulas.push(area);
                        ctx.calc
                            .add_unavailable_range(area_to_rect(sheet_idx, area));
                    }
                }
                Some("shared") => {
                    if let Some(si) = tree.attr(f_node, "si").and_then(weavon_data::parse_u32) {
                        let text = node_text(tree, f_node);
                        if !text.is_empty() {
                            shared.push((si, (row.number as usize, cell.col as usize), text));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    for row in &grid.rows {
        for cell in &row.cells {
            let pos = (row.number as usize, cell.col as usize);
            let key = cell_key(sheet_idx, pos.0, pos.1);
            let value = tree_cell_calc_value(tree, cell.node, &ctx.strings);
            let (formula, unsupported_formula) =
                match tree.child(cell.node, Vocab::Spreadsheet, "f") {
                    Some(f_node) => {
                        let kind = tree.attr(f_node, "t").unwrap_or("normal");
                        let text = node_text(tree, f_node);
                        let area = tree.attr(f_node, "ref").and_then(Area::parse);
                        let (formula, unsupported, deps, opaque, covers) = if kind == "dataTable" {
                            let mut deps = Vec::new();
                            let mut bad_input = false;
                            for attr_name in "r1|r2".split('|') {
                                if let Some(raw) = tree.attr(f_node, attr_name) {
                                    match parse_cell(raw) {
                                        Some(input) => deps.push(DepRect::cell(
                                            sheet_idx,
                                            input.row.get() as usize,
                                            input.col.get() as usize,
                                        )),
                                        None => bad_input = true,
                                    }
                                }
                            }
                            if let Some(a) = area {
                                let (r1, c1) =
                                    (a.from().row.get() as usize, a.from().col.get() as usize);
                                let (r2, c2) =
                                    (a.to().row.get() as usize, a.to().col.get() as usize);
                                if r1 > 1 {
                                    deps.push(DepRect::new(
                                        sheet_idx,
                                        r1 - 1,
                                        c1.saturating_sub(1).max(1),
                                        r1 - 1,
                                        c2,
                                    ));
                                }
                                if c1 > 1 {
                                    deps.push(DepRect::new(sheet_idx, r1, c1 - 1, r2, c1 - 1));
                                }
                            }
                            (
                                None,
                                true,
                                deps,
                                area.is_none() || bad_input,
                                area.map(|a| area_to_rect(sheet_idx, a)),
                            )
                        } else if kind == "array" {
                            let (deps, opaque, _) = expand_defined_names(
                                &text,
                                sheet_idx,
                                &ctx.sheet_names,
                                &ctx.defined_names,
                                false,
                            );
                            (
                                None,
                                true,
                                deps,
                                opaque || area.is_none(),
                                area.map(|a| area_to_rect(sheet_idx, a)),
                            )
                        } else {
                            let resolved = if !text.is_empty() {
                                Some(text)
                            } else if kind == "shared"
                                && let Some(si) =
                                    tree.attr(f_node, "si").and_then(weavon_data::parse_u32)
                                && let Some((_, (br, bc), base)) =
                                    shared.iter().rfind(|(id, _, _)| *id == si)
                            {
                                shift_shared_formula(
                                    base,
                                    pos.0 as isize - *br as isize,
                                    pos.1 as isize - *bc as isize,
                                )
                            } else {
                                None
                            };
                            match resolved {
                                Some(expr) => {
                                    let (deps, opaque, _) = expand_defined_names(
                                        &expr,
                                        sheet_idx,
                                        &ctx.sheet_names,
                                        &ctx.defined_names,
                                        false,
                                    );
                                    (Some(expr), false, deps, opaque, None)
                                }
                                None => (None, true, Vec::new(), true, None),
                            }
                        };
                        ctx.formula_nodes.push(FormulaNode {
                            key,
                            deps,
                            opaque,
                            covers,
                        });
                        (formula, unsupported)
                    }
                    None => (None, false),
                };
            ctx.calc.insert(
                sheet_idx,
                pos.0,
                pos.1,
                CalcCell::new(formula, unsupported_formula, value),
            );
        }
    }
    range_formulas
}

#[cold]
#[inline(never)]
fn apply_recalc_to_sheet(
    calc: &mut CalcBook,
    sheet_idx: usize,
    sheet_name: &str,
    tree: &Tree,
    grid: &Grid,
    range_formulas: &[Area],
    dirty: &mut DirtySet<'_>,
) -> Vec<Splice> {
    let mut splices = Vec::new();
    for row in &grid.rows {
        for cell in &row.cells {
            let Some(at) = cell_at(cell.col, row.number) else {
                continue;
            };
            let (r, c) = (row.number as usize, cell.col as usize);
            let key = cell_key(sheet_idx, r, c);
            if dirty.keys.binary_search(&key).is_err()
                && !dirty.ranges.iter().any(|rect| rect.contains_key(key))
            {
                continue;
            }
            let f_node = tree.child(cell.node, Vocab::Spreadsheet, "f");
            let in_range_formula = range_formulas.iter().any(|area| area.contains(at));
            if f_node.is_none() && !in_range_formula {
                continue;
            }
            if f_node.is_some()
                && !in_range_formula
                && let Some(evaluated) = calc.evaluate_cell(sheet_idx, r, c)
            {
                if let Some(splice) = splice_formula_value(tree, cell.node, &evaluated) {
                    splices.push(splice);
                }
                continue;
            }
            if let Some(v_node) = tree.child(cell.node, Vocab::Spreadsheet, "v") {
                splices.push(markup::remove(tree, v_node));
            }
            if let Some(f) = f_node {
                let mut coord = format_a1(r, c);
                if let Some(range_ref) = tree.attr(f, "ref").filter(|s| !s.is_empty()) {
                    coord = weavon_data::concat4(&coord, " (", range_ref, ")");
                }
                let raw = node_text(tree, f);
                let label = raw.strip_prefix('=').unwrap_or(&raw);
                let detail = if label.is_empty() {
                    xml!("has a formula that could not be recalculated; cached result cleared")
                } else {
                    xml!("could not be recalculated; cached result cleared")
                };
                if dirty.warnings.len() < MAX_EDIT_UNCACHED_WARNINGS {
                    dirty
                        .warnings
                        .push(uncached_warning(sheet_name, &coord, label, detail));
                } else {
                    dirty.extra_warnings += 1;
                }
            }
        }
    }
    splices
}

#[cold]
#[inline(never)]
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
    let v_child = tree.child(cell, Vocab::Spreadsheet, "v");
    let same_t = old_t.unwrap_or("n") == new_t.unwrap_or("n");
    if same_t
        && v_child
            .and_then(|v| tree.el(v))
            .is_some_and(|el| el.text() == new_v)
    {
        return None;
    }
    let escaped = markup::text(&new_v);
    if same_t
        && let Some(v) = v_child
        && let Some(inner) = tree.inner(v)
    {
        return Some(Splice {
            range: inner,
            bytes: escaped.into_bytes(),
        });
    }
    let mut out = markup::open_tag_without(tree, cell, "t");
    if let Some(t) = new_t {
        out.extend_from_slice(b" t=\"");
        out.extend_from_slice(t.as_bytes());
        out.push(b'"');
    }
    out.push(b'>');
    let v_elem = filled!("<{}>{}</{0}>", tree.sibling_name(cell, "v"), escaped);
    let mut wrote_v = false;
    for child in tree.children(cell) {
        if tree.is(child, Vocab::Spreadsheet, "v") {
            if !wrote_v {
                out.extend_from_slice(v_elem.as_bytes());
                wrote_v = true;
            }
        } else {
            out.extend_from_slice(tree.slice(tree.outer(child)));
            if tree.is(child, Vocab::Spreadsheet, "f") && !wrote_v && v_child.is_none() {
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
#[cold]
#[inline(never)]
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
                tree.vocab(child) == Vocab::Spreadsheet && is_after_calc(tree.local(child))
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
