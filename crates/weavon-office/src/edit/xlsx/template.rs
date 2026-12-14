use std::collections::BTreeMap;

use weavon_core::locator::Cell;

use super::book::{Book, SheetRef};
use super::sheet::{Grid, Shown, cell_at, number_text, show};
use crate::edit::fill::{self, Tally};
use crate::edit::session::Parts;
use crate::edit::types::{CellValue, EditResult, invalid_value, parse_error};

pub(super) type FillPlan = Vec<(SheetRef, Vec<(Cell, CellValue)>)>;

pub(super) fn plan(
    parts: &mut Parts<'_>,
    book: &Book,
    tally: &mut Tally<'_, CellValue>,
) -> EditResult<FillPlan> {
    let mut strings: Option<Vec<String>> = None;
    let mut plans = Vec::new();
    for sheet in book.sheets.iter().filter(|sheet| sheet.worksheet) {
        let part = parts.xml(&sheet.path)?;
        let tree = part.tree();
        let grid = Grid::read(&tree)?;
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
                    &tree,
                    Some(found.node),
                    strings.as_deref().unwrap_or_default(),
                )?;
                let Shown::Text(text) = shown else {
                    continue;
                };
                let cell = cell_at(found.col, row.number)
                    .ok_or_else(|| parse_error("A cell is off the sheet"))?;
                if let Some(value) = filled(&text, tally)? {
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

fn filled(text: &str, tally: &mut Tally<'_, CellValue>) -> EditResult<Option<CellValue>> {
    let found = fill::placeholders(text);
    if let [one] = found.as_slice()
        && one.range == (0..text.len())
    {
        return Ok(tally.take(one.key).cloned());
    }
    let mut texts = BTreeMap::new();
    for placeholder in &found {
        let Some(value) = tally.take(placeholder.key) else {
            continue;
        };
        let text = match value {
            CellValue::Empty => String::new(),
            CellValue::Text(text) => text.clone(),
            CellValue::Number(number) => number_text(*number)?,
            CellValue::Bool(true) => "TRUE".to_owned(),
            CellValue::Bool(false) => "FALSE".to_owned(),
            CellValue::Formula(_) => {
                return Err(invalid_value(format!(
                    "The value of {:?} is a formula, and a formula cannot fill part of a cell",
                    placeholder.key
                )));
            }
        };
        texts.insert(placeholder.key, text);
    }
    if texts.is_empty() {
        return Ok(None);
    }
    let new = fill::substitute(text, &|key| texts.get(key).cloned());
    Ok(Some(CellValue::Text(new)))
}
