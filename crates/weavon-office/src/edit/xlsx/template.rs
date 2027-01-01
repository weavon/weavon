use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_core::Limits;
use weavon_core::locator::Cell;

use super::book::{Book, SheetRef};
use super::sheet::{
    Grid, MAX_TEXT_CHARS, Shown, cell_at, check_cell_text, formula_text, number_text, show,
};
use crate::edit::fill::{self, Tally};
use crate::edit::session::Parts;
use crate::edit::types::{Budget, CellValue, EditResult};
use crate::texts::Quoted;

pub(super) type FillPlan = Vec<(SheetRef, Vec<(Cell, CellValue)>)>;

const MAX_TEXT_BYTES: usize = MAX_TEXT_CHARS * char::MAX.len_utf8();

#[cold]
#[inline(never)]
pub(super) fn plan(
    parts: &mut Parts<'_>,
    book: &Book,
    tally: &mut Tally<'_, CellValue>,
    limits: &Limits,
) -> EditResult<FillPlan> {
    let mut budget = Budget::new(limits);
    let mut cells = 0_usize;
    let mut strings: Option<Vec<String>> = None;
    let mut plans = Vec::new();
    for sheet in book.sheets.iter().filter(|sheet| sheet.worksheet) {
        let part = parts.xml(&sheet.path)?;
        let tree = &part.tree;
        let grid = Grid::read(tree)?;
        let mut writes = Vec::new();
        for row in &grid.rows {
            for found in &row.cells {
                let kind = tree.attr(found.node, "t");
                if !matches!(kind, Some("s" | "inlineStr" | "str")) {
                    continue;
                }
                if kind == Some("s") && strings.is_none() {
                    strings = Some(book.strings(parts)?);
                }
                let shown = show(
                    tree,
                    Some(found.node),
                    strings.as_deref().unwrap_or_default(),
                )?;
                let Shown::Text(text) = shown else {
                    continue;
                };
                let cell = cell_at(found.col, row.number)
                    .ok_or_else(|| edit_err!(Parse, "A cell is off the sheet"))?;
                if let Some(value) = filled(&text, tally, &mut budget)? {
                    cells += 1;
                    if cells > limits.max_table_cells {
                        return Err(edit_err!(
                            Limit,
                            "The fill writes more than {} cells",
                            limits.max_table_cells
                        ));
                    }
                    writes.push((cell, value));
                }
            }
        }
        if !writes.is_empty() {
            plans.push((sheet.clone(), writes));
        }
    }
    Ok(plans)
}

#[cold]
#[inline(never)]
fn filled(
    text: &str,
    tally: &mut Tally<'_, CellValue>,
    budget: &mut Budget,
) -> EditResult<Option<CellValue>> {
    let found = fill::placeholders(text);
    if let [one] = found.as_slice()
        && one.range == (0..text.len())
    {
        let value = tally.take(one.key);
        match value {
            Some(CellValue::Text(text)) => {
                check_cell_text(text)?;
                budget.take(text.len())?;
            }
            Some(CellValue::Formula(formula)) => {
                formula_text(formula)?;
                budget.take(formula.len())?;
            }
            _ => {}
        }
        return Ok(value.cloned());
    }
    let mut texts: BTreeMap<&str, Cow<'_, str>> = BTreeMap::new();
    for placeholder in &found {
        let Some(value) = tally.take(placeholder.key) else {
            continue;
        };
        if texts.contains_key(placeholder.key) {
            continue;
        }
        let text = match value {
            CellValue::Empty => Cow::Borrowed(""),
            CellValue::Text(text) => Cow::Borrowed(text.as_str()),
            CellValue::Number(number) => Cow::Owned(number_text(*number)?),
            CellValue::Bool(true) => Cow::Borrowed("TRUE"),
            CellValue::Bool(false) => Cow::Borrowed("FALSE"),
            CellValue::Formula(_) => {
                return Err(edit_err!(
                    InvalidValue,
                    "The value of {} is a formula, and a formula cannot fill part of a cell",
                    Quoted(placeholder.key)
                ));
            }
        };
        texts.insert(placeholder.key, text);
    }
    if texts.is_empty() {
        return Ok(None);
    }
    let max_len = budget.left().min(MAX_TEXT_BYTES);
    let new = fill::substitute(text, &|key| texts.get(key).map(AsRef::as_ref), max_len)
        .ok_or_else(|| {
            if max_len == MAX_TEXT_BYTES {
                edit_err!(
                    InvalidValue,
                    "The text has more than {} characters",
                    MAX_TEXT_CHARS
                )
            } else {
                budget.exceeded()
            }
        })?;
    budget.take(new.len())?;
    Ok(Some(CellValue::Text(new)))
}
