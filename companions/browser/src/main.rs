#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use weavon_wasm::session::{Calculator, Request, Response, set_editor_calculator};
use weavon_xlsx_adapter::{self as model, CellAddress, CellContent, CellValue, Evaluation, Number};
use weavon_xlsx_calc_core::{
    ArrayKind, CellPos, DateSystem, Engine, ExcelError, Limits, Value, Workbook,
};

struct Local;

fn position(at: model::CellPos) -> CellPos {
    CellPos::new(at.row(), at.column())
}

impl Calculator for Local {
    fn calculate(&self, request: Request<'_>) -> Option<Response> {
        if !request.preflight.is_empty() {
            return None;
        }
        let mut workbook = Workbook::new();
        if request.date_1904 {
            workbook.set_date_system(DateSystem::Excel1904);
        }
        let mut members = BTreeMap::new();
        for array in request.arrays {
            let name = array.sheet.as_deref()?;
            for row in array.first.row()..=array.last.row() {
                for col in array.first.column()..=array.last.column() {
                    if members.len() >= request.max_cells
                        || members
                            .insert((name, model::CellPos::new(row, col)?), array)
                            .is_some()
                    {
                        return None;
                    }
                }
            }
        }
        let mut formulas = Vec::new();
        for sheet in request.workbook.sheets() {
            let id = workbook.add_sheet(sheet.name());
            for (&pos, cell) in &sheet.cells {
                let at = position(pos);
                let Some(content) = &cell.content else {
                    continue;
                };
                match content {
                    CellContent::Literal(value) => workbook.set_value(
                        id,
                        at,
                        match value {
                            CellValue::Number(n) => Value::Number(n.get()),
                            CellValue::Text(s) => Value::Text(s.clone()),
                            CellValue::Bool(b) => Value::Bool(*b),
                            CellValue::Error(e) => Value::Error(ExcelError::from_code(e.as_str())?),
                        },
                    ),
                    CellContent::Formula { expr, .. } => {
                        if let Some(array) = members.get(&(sheet.name(), pos)) {
                            if pos == array.first {
                                workbook
                                    .set_array_formula(
                                        id,
                                        at,
                                        position(array.last),
                                        expr,
                                        ArrayKind::Fixed,
                                    )
                                    .ok()?;
                            }
                        } else {
                            workbook.set_formula(id, at, expr);
                        }
                        formulas.push((id, at, CellAddress::new(sheet.name(), pos)));
                    }
                }
            }
        }
        let mut engine = Engine::with_limits(
            workbook,
            Limits {
                total_steps: request.max_steps,
                array_cells: request.max_cells as u64,
                text_bytes: 16 << 20,
                ..Limits::default()
            },
        );
        let mut evaluation = Evaluation::default();
        for (id, cell, address) in formulas {
            let value = match engine.value(id, cell).ok()? {
                Value::Number(n) => CellValue::Number(Number::new(n)?),
                Value::Bool(b) => CellValue::Bool(b),
                Value::Text(s) => CellValue::Text(s),
                Value::Error(e) => CellValue::Error(model::ErrorValue::parse(e.code())?),
                _ => return None,
            };
            evaluation.values.insert(address, value);
        }
        Some(Response {
            id: request.id,
            evaluation,
            steps: engine.steps_used(),
        })
    }
}

fn main() {
    set_editor_calculator(&Local);
}
