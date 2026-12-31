//! Counts what `preflight` refuses in a set of workbooks.
//!
//! Reads tab-separated lines from the standard input. `\t`, `\n`, `\r` and `\\`
//! in a field are escapes.
//!
//! - `F WORKBOOK SHEET CELL TYPE FORMULA` is a formula. `TYPE` is the type of
//!   its stored value, which is `n`, `s`, `b`, `e`, or `-` for no value.
//! - `T WORKBOOK SHEET CELL` is a cell that holds text.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::{self, BufRead};

use weavon_xlsx_adapter::{
    Cell, CellContent, CellValue, ErrorValue, FormulaState, Refusal, RefusalReason, Sheet,
    UnevaluatedCause, Workbook, classify,
};

type Sheets = BTreeMap<String, Sheet>;

fn main() -> Result<(), Box<dyn Error>> {
    let mut workbooks: BTreeMap<String, Sheets> = BTreeMap::new();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let fields: Vec<_> = line.split('\t').map(unescape).collect();
        let (workbook, sheet, pos, cell) = match fields.as_slice() {
            [tag, workbook, sheet, cell, kind, formula] if tag == "F" => {
                let state = stored_state(kind)?;
                (
                    workbook,
                    sheet,
                    cell,
                    CellContent::formula(formula, state).into(),
                )
            }
            [tag, workbook, sheet, cell] if tag == "T" => {
                (workbook, sheet, cell, Cell::from(CellValue::from("text")))
            }
            _ => return Err(format!("This line is not valid: {line}").into()),
        };
        let sheets = workbooks.entry(workbook.clone()).or_default();
        let sheet = sheets
            .entry(sheet.clone())
            .or_insert_with(|| Sheet::new(sheet.as_str()));
        sheet.cells.entry(pos.parse()?).or_insert(cell);
    }

    let mut formulas = 0;
    let mut with_known_functions = 0;
    let mut without_refusals = 0;
    let mut causes: BTreeMap<&str, (usize, BTreeSet<&str>, String)> = BTreeMap::new();
    for (name, sheets) in &workbooks {
        let mut workbook = Workbook::default();
        for sheet in sheets.values() {
            workbook.push(sheet.clone())?;
        }
        let all: Vec<_> = sheets.values().flat_map(formulas_of).collect();
        formulas += all.len();
        with_known_functions += usize::from(!all.iter().any(|formula| {
            classify(formula)
                .causes
                .iter()
                .any(|cause| matches!(cause, UnevaluatedCause::UnsupportedFunction { .. }))
        }));
        let refusals = workbook.preflight();
        without_refusals += usize::from(refusals.is_empty());
        for refusal in &refusals {
            let entry = causes.entry(cause_name(refusal)).or_default();
            entry.0 += 1;
            entry.1.insert(name);
            if entry.2.is_empty() {
                entry.2 = refusal.to_string();
            }
        }
    }

    println!("workbooks {}", workbooks.len());
    println!("formulas {formulas}");
    println!("workbooks with only known functions {with_known_functions}");
    println!("workbooks with no refusal {without_refusals}");
    for (cause, (count, workbooks, example)) in causes {
        println!("{cause}: {count} formulas in {} workbooks", workbooks.len());
        println!("  {example}");
    }
    Ok(())
}

fn stored_state(kind: &str) -> Result<FormulaState, String> {
    Ok(FormulaState::Cached(match kind {
        "-" => return Ok(FormulaState::StaleUncomputed),
        "n" | "b" => CellValue::from(true),
        "s" => CellValue::from("text"),
        "e" => CellValue::from(ErrorValue::NA),
        _ => return Err(format!("This type is not valid: {kind}")),
    }))
}

fn formulas_of(sheet: &Sheet) -> impl Iterator<Item = &str> {
    sheet.cells.values().filter_map(|cell| match &cell.content {
        Some(CellContent::Formula { expr, .. }) => Some(expr.as_str()),
        _ => None,
    })
}

fn cause_name(refusal: &Refusal) -> &'static str {
    match &refusal.reason {
        RefusalReason::DependsOn { .. } if classify(&refusal.formula).precedents.open => {
            "can read a refused cell through an open reference"
        }
        RefusalReason::DependsOn { .. } => "depends on a refused cell",
        RefusalReason::Unevaluated(cause) => match cause {
            UnevaluatedCause::UnsupportedFunction { .. } => "unsupported function",
            UnevaluatedCause::StructuredReference { .. } => "structured reference",
            UnevaluatedCause::R1c1Indirect => "R1C1 INDIRECT",
            UnevaluatedCause::SheetQualifiedError { .. } => "deleted range",
            UnevaluatedCause::UnaryPlusOnText { .. } => "unary + on text",
            UnevaluatedCause::ExternalWorkbookLink => "external workbook",
            UnevaluatedCause::Malformed { .. } => "malformed",
            UnevaluatedCause::VolatileUnresolved => "volatile function",
            _ => "other cause",
        },
        _ => "other reason",
    }
}

fn unescape(field: &str) -> String {
    let mut text = String::new();
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        text.push(match c {
            '\\' => match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(other) => other,
                None => '\\',
            },
            c => c,
        });
    }
    text
}
