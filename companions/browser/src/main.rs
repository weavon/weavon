#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use weavon_archive::opc::{Relationship, parse_relationships, rels_part_for, resolve_target};
use weavon_archive::xml::{XmlBudget, XmlDoc, XmlElement, XmlLimits, XmlOptions, decode_utf8};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_wasm::session::{Calculator, Request, Response, set_editor_calculator};
use weavon_xlsx_adapter::{
    self as model, BudgetExhausted, CellAddress, CellContent, CellValue, Evaluation, Number,
    UnevaluatedCause,
};
use weavon_xlsx_calc_core::{
    ArrayKind, CalcRefusal, CellPos, DateSystem, Engine, ExcelError, HiddenBy, Limits, SheetId,
    Value, Workbook,
};

const OFFICE_RELS_TRANS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const OFFICE_RELS_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const SPREADSHEET_TRANS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const SPREADSHEET_STRICT: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

struct Local;

fn position(at: model::CellPos) -> CellPos {
    CellPos::new(at.row(), at.column())
}

fn is_spreadsheet(el: &XmlElement, local: &str) -> bool {
    el.name.local == local
        && el
            .name
            .ns
            .as_deref()
            .is_some_and(|ns| matches!(ns, SPREADSHEET_TRANS | SPREADSHEET_STRICT))
}

fn rel_id(el: &XmlElement) -> Option<&str> {
    el.attr(OFFICE_RELS_TRANS, "id")
        .or_else(|| el.attr(OFFICE_RELS_STRICT, "id"))
}

fn read_xml(archive: &mut Archive<'_>, budget: &XmlBudget, path: &str) -> Option<Option<XmlDoc>> {
    let Some(bytes) = archive.read(path).ok()? else {
        return Some(None);
    };
    let text = decode_utf8(&bytes).ok()?;
    Some(Some(budget.parse(text, XmlOptions::default()).ok()?))
}

#[derive(Clone, Copy)]
struct FilteredRows {
    first_data: u32,
    last_data: u32,
}

impl FilteredRows {
    fn contains(self, row: u32) -> bool {
        row >= self.first_data && row <= self.last_data
    }
}

fn filter_column_has_criteria(column: &XmlElement) -> bool {
    column.elements().next().is_some()
}

fn parse_filtered_rows(area: &str, header_rows: u32, trailing_rows: u32) -> Option<FilteredRows> {
    let (from, to) = area.split_once(':').unwrap_or((area, area));
    let first = CellPos::parse(from.trim())?;
    let last = CellPos::parse(to.trim())?;
    let first_data = first.row.min(last.row).checked_add(header_rows)?;
    let last_data = first.row.max(last.row).checked_sub(trailing_rows)?;
    (first_data <= last_data).then_some(FilteredRows {
        first_data,
        last_data,
    })
}

fn active_auto_filter_rows(
    filter: &XmlElement,
    fallback_ref: Option<&str>,
    header_rows: u32,
    fallback_trailing_rows: u32,
) -> Option<FilteredRows> {
    if !filter
        .elements()
        .any(|el| is_spreadsheet(el, "filterColumn") && filter_column_has_criteria(el))
    {
        return None;
    }
    if let Some(area) = filter.attr_unqualified("ref") {
        parse_filtered_rows(area, header_rows, 0)
    } else {
        parse_filtered_rows(fallback_ref?, header_rows, fallback_trailing_rows)
    }
}

fn collect_sheet_filter_rows(
    archive: &mut Archive<'_>,
    budget: &XmlBudget,
    sheet_path: &str,
    worksheet: &XmlElement,
) -> Option<Vec<FilteredRows>> {
    let mut ranges = Vec::new();
    if let Some(filter) = worksheet
        .elements()
        .find(|el| is_spreadsheet(el, "autoFilter"))
        && let Some(rows) = active_auto_filter_rows(filter, None, 1, 0)
    {
        ranges.push(rows);
    }
    let Some(table_parts) = worksheet
        .elements()
        .find(|el| is_spreadsheet(el, "tableParts"))
    else {
        return Some(ranges);
    };
    let table_rel_ids: Vec<&str> = table_parts
        .elements()
        .filter(|el| is_spreadsheet(el, "tablePart"))
        .filter_map(rel_id)
        .collect();
    if table_rel_ids.is_empty() {
        return Some(ranges);
    }
    let Some(rels_doc) = read_xml(archive, budget, &rels_part_for(sheet_path))? else {
        return Some(ranges);
    };
    let mut rels: BTreeMap<String, Relationship> = BTreeMap::new();
    for rel in parse_relationships(&rels_doc) {
        rels.insert(rel.id.to_string(), rel);
    }
    for id in table_rel_ids {
        let Some(table_path) = rels
            .get(id)
            .filter(|rel| !rel.external && rel.kind.rsplit('/').next() == Some("table"))
            .and_then(|rel| resolve_target(sheet_path, &rel.target))
        else {
            continue;
        };
        let Some(table_doc) = read_xml(archive, budget, &table_path)? else {
            continue;
        };
        if !is_spreadsheet(&table_doc.root, "table") {
            continue;
        }
        let header_rows = match table_doc.root.attr_unqualified("headerRowCount") {
            Some(raw) => raw.trim().parse::<u32>().ok()?,
            None => 1,
        };
        let totals_rows = match table_doc.root.attr_unqualified("totalsRowCount") {
            Some(raw) => raw.trim().parse::<u32>().ok()?,
            None => 0,
        };
        if let Some(filter) = table_doc
            .root
            .elements()
            .find(|el| is_spreadsheet(el, "autoFilter"))
            && let Some(rows) = active_auto_filter_rows(
                filter,
                table_doc.root.attr_unqualified("ref"),
                header_rows,
                totals_rows,
            )
        {
            ranges.push(rows);
        }
    }
    Some(ranges)
}

fn load_package_metadata(
    package: &[u8],
    sheet_ids: &BTreeMap<String, SheetId>,
    workbook: &mut Workbook,
) -> Option<()> {
    let limits = ArchiveLimits {
        max_input: (package.len().max(16 << 20)) as u64,
        max_total: 64 << 20,
        max_entry: 16 << 20,
        ..ArchiveLimits::default()
    };
    let mut archive = Archive::open(package, limits).ok()?;
    let budget = XmlBudget::new(XmlLimits::default());
    let workbook_path = if let Some(rels_doc) = read_xml(&mut archive, &budget, "_rels/.rels")? {
        parse_relationships(&rels_doc)
            .into_iter()
            .find(|rel| !rel.external && rel.kind.rsplit('/').next() == Some("officeDocument"))
            .and_then(|rel| resolve_target("", &rel.target))
            .unwrap_or_else(|| "xl/workbook.xml".to_owned())
    } else {
        "xl/workbook.xml".to_owned()
    };
    let wb_doc = read_xml(&mut archive, &budget, &workbook_path)??;
    if !is_spreadsheet(&wb_doc.root, "workbook") {
        return None;
    }
    let mut rels: BTreeMap<String, Relationship> = BTreeMap::new();
    if let Some(rels_doc) = read_xml(&mut archive, &budget, &rels_part_for(&workbook_path))? {
        for rel in parse_relationships(&rels_doc) {
            rels.insert(rel.id.to_string(), rel);
        }
    }
    let mut xml_sheets: Vec<(Option<SheetId>, Option<String>)> = Vec::new();
    if let Some(sheets_el) = wb_doc
        .root
        .elements()
        .find(|el| is_spreadsheet(el, "sheets"))
    {
        for sheet_el in sheets_el
            .elements()
            .filter(|el| is_spreadsheet(el, "sheet"))
        {
            let name = sheet_el.attr_unqualified("name")?;
            let sheet_id = sheet_ids.get(&name.to_lowercase()).copied();
            let path = rel_id(sheet_el)
                .and_then(|id| rels.get(id))
                .filter(|rel| !rel.external && rel.kind.rsplit('/').next() == Some("worksheet"))
                .and_then(|rel| resolve_target(&workbook_path, &rel.target));
            xml_sheets.push((sheet_id, path));
        }
    }
    if let Some(names_el) = wb_doc
        .root
        .elements()
        .find(|el| is_spreadsheet(el, "definedNames"))
    {
        for name_el in names_el
            .elements()
            .filter(|el| is_spreadsheet(el, "definedName"))
        {
            let Some(name) = name_el
                .attr_unqualified("name")
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let scope = match name_el.attr_unqualified("localSheetId") {
                Some(raw) => {
                    let index: usize = raw.trim().parse().ok()?;
                    match xml_sheets.get(index).and_then(|(id, _)| *id) {
                        Some(id) => Some(id),
                        None => continue,
                    }
                }
                None => None,
            };
            let expr = name_el.text();
            let expr = expr.trim();
            if !expr.is_empty() {
                workbook.define_name(name, scope, expr);
            }
        }
    }
    for (sheet_id, path) in xml_sheets {
        let (Some(sheet_id), Some(path)) = (sheet_id, path) else {
            continue;
        };
        let Some(bytes) = archive.read(&path).ok()? else {
            continue;
        };
        if !bytes.windows(6).any(|window| window == b"hidden") {
            continue;
        }
        let text = decode_utf8(&bytes).ok()?;
        let sheet_doc = budget.parse(text, XmlOptions::default()).ok()?;
        if !is_spreadsheet(&sheet_doc.root, "worksheet") {
            continue;
        }
        let filter_rows = collect_sheet_filter_rows(&mut archive, &budget, &path, &sheet_doc.root)?;
        let Some(sheet_data) = sheet_doc
            .root
            .elements()
            .find(|el| is_spreadsheet(el, "sheetData"))
        else {
            continue;
        };
        let mut last_row = 0u32;
        for row_el in sheet_data.elements().filter(|el| is_spreadsheet(el, "row")) {
            let row_num = match row_el.attr_unqualified("r") {
                Some(r) => r.trim().parse::<u32>().ok()?,
                None => last_row.checked_add(1)?,
            };
            if row_num == 0 {
                return None;
            }
            last_row = row_num;
            if matches!(row_el.attr_unqualified("hidden"), Some("1" | "true")) {
                let row_zero = row_num - 1;
                let hidden_by = if filter_rows.iter().any(|range| range.contains(row_zero)) {
                    HiddenBy::Filter
                } else {
                    HiddenBy::User
                };
                workbook.hide_row(sheet_id, row_zero, hidden_by);
            }
        }
    }
    Some(())
}

fn map_refusal(refusal: &CalcRefusal) -> UnevaluatedCause {
    match refusal.root_cause() {
        CalcRefusal::Cycle => UnevaluatedCause::CycleDetected,
        CalcRefusal::UnsupportedFunction { name } => {
            UnevaluatedCause::UnsupportedFunction { name: name.clone() }
        }
        CalcRefusal::Volatile { .. } => UnevaluatedCause::VolatileUnresolved,
        CalcRefusal::StructuredReference { text } => {
            UnevaluatedCause::StructuredReference { text: text.clone() }
        }
        CalcRefusal::SheetQualifiedError => UnevaluatedCause::SheetQualifiedError {
            text: "#REF!".to_owned(),
        },
        CalcRefusal::UnaryPlusOnText => UnevaluatedCause::UnaryPlusOnText {
            operand: "+text".to_owned(),
        },
        CalcRefusal::R1c1Reference => UnevaluatedCause::R1c1Indirect,
        CalcRefusal::ExternalReference => UnevaluatedCause::ExternalWorkbookLink,
        CalcRefusal::Malformed { offset } => UnevaluatedCause::Malformed {
            character: offset.saturating_add(1),
        },
        _ => UnevaluatedCause::NoResult,
    }
}

impl Calculator for Local {
    fn calculate(&self, request: Request<'_>) -> Option<Response> {
        if !request.preflight.is_empty() {
            return Some(Response {
                id: request.id,
                evaluation: Evaluation::default(),
                steps: 0,
            });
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
        let mut sheet_ids = BTreeMap::new();
        let mut formulas = Vec::new();
        let mut evaluation = Evaluation::default();
        let mut budget_cells = Vec::new();
        for sheet in request.workbook.sheets() {
            let id = workbook.add_sheet(sheet.name());
            sheet_ids.insert(sheet.name().to_lowercase(), id);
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
                        let address = CellAddress::new(sheet.name(), pos);
                        if let Some(array) = members.get(&(sheet.name(), pos)) {
                            if pos == array.first
                                && let Err(refusal) = workbook.set_array_formula(
                                    id,
                                    at,
                                    position(array.last),
                                    expr,
                                    ArrayKind::Fixed,
                                )
                            {
                                match refusal.root_cause() {
                                    CalcRefusal::BudgetExhausted(_) => budget_cells.push(address),
                                    _ => evaluation
                                        .unevaluated
                                        .push((address, map_refusal(&refusal))),
                                }
                                continue;
                            }
                        } else {
                            workbook.set_formula(id, at, expr);
                        }
                        formulas.push((id, at, address));
                    }
                }
            }
        }
        if !request.package.is_empty() {
            load_package_metadata(request.package, &sheet_ids, &mut workbook)?;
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
        for (id, cell, address) in formulas {
            match engine.value(id, cell) {
                Ok(Value::Number(n)) => {
                    if let Some(num) = Number::new(n) {
                        evaluation.values.insert(address, CellValue::Number(num));
                    } else {
                        evaluation
                            .values
                            .insert(address, CellValue::Error(model::ErrorValue::Num));
                    }
                }
                Ok(Value::Bool(b)) => {
                    evaluation.values.insert(address, CellValue::Bool(b));
                }
                Ok(Value::Text(s)) => {
                    evaluation.values.insert(address, CellValue::Text(s));
                }
                Ok(Value::Error(e)) => {
                    if let Some(err) = model::ErrorValue::parse(e.code()) {
                        evaluation.values.insert(address, CellValue::Error(err));
                    } else {
                        evaluation
                            .unevaluated
                            .push((address, UnevaluatedCause::NoResult));
                    }
                }
                Ok(Value::Empty) => {
                    evaluation
                        .values
                        .insert(address, CellValue::Number(Number::new(0.0)?));
                }
                Ok(_) => {
                    evaluation
                        .unevaluated
                        .push((address, UnevaluatedCause::NoResult));
                }
                Err(refusal) => match refusal.root_cause() {
                    CalcRefusal::BudgetExhausted(_) => budget_cells.push(address),
                    _ => evaluation
                        .unevaluated
                        .push((address, map_refusal(&refusal))),
                },
            }
        }
        let steps = engine.steps_used();
        if !budget_cells.is_empty() {
            evaluation.budget_exhausted = Some(BudgetExhausted {
                cells: budget_cells,
                steps_used: steps,
            });
        }
        Some(Response {
            id: request.id,
            evaluation,
            steps,
        })
    }
}

fn main() {
    set_editor_calculator(&Local);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as JsonValue, json};
    use weavon_archive::zip::ArchiveOverlay;
    use weavon_wasm::api::{self, CODE_CONVERT, Operation, WasmOutput};
    use weavon_wasm::session::Session;

    const FIXTURE: &[u8] =
        include_bytes!("../../../conformance/fixtures/reader-baseline/xlsx-cached-formula.xlsx");

    fn patch_xlsx(replacements: &[(&str, &str)]) -> Vec<u8> {
        let mut overlay = ArchiveOverlay::open(FIXTURE, ArchiveLimits::default()).unwrap();
        for (part, content) in replacements {
            let bytes = content.as_bytes().to_vec();
            if overlay.replace((*part).to_owned(), bytes.clone()).is_err() {
                overlay.add((*part).to_owned(), bytes).unwrap();
            }
        }
        overlay.write().unwrap().bytes
    }

    fn run_editor(bytes: &[u8], request: JsonValue) -> WasmOutput {
        set_editor_calculator(&Local);
        let mut session = Session::wasm();
        session.parts.insert("input".into(), bytes.to_vec());
        api::run(Operation::Edit, request.to_string().as_bytes(), session)
    }

    fn decode_frame(result: &WasmOutput) -> (JsonValue, &[u8]) {
        assert!(result.is_ok(), "{}", String::from_utf8_lossy(&result.data));
        let data = &result.data;
        let header_len = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let body_len = u64::from_le_bytes(data[4..12].try_into().unwrap());
        assert!((1..=4096).contains(&header_len));
        assert_eq!(data.len() as u64, 12 + header_len as u64 + body_len);
        (
            serde_json::from_slice(&data[12..12 + header_len]).unwrap(),
            &data[12 + header_len..],
        )
    }

    #[test]
    fn defined_names_evaluate_workbook_sheet_and_string_formulas() {
        let workbook_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Totals" sheetId="1" r:id="rSheet1"/></sheets><definedNames><definedName name="Nums">Totals!$A$1:$B$1</definedName><definedName name="LocalBonus" localSheetId="0">Totals!$B$1*2</definedName><definedName name="Label">"Sum="&amp;SUM(Nums)</definedName></definedNames></workbook>"#;
        let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:C2"/><sheetData><row r="1"><c r="A1" t="n"><v>8</v></c><c r="B1" t="n"><v>3</v></c></row><row r="2"><c r="A2" t="n"><f>SUM(Nums)</f><v>11</v></c><c r="B2" t="n"><f>LocalBonus+A1</f><v>14</v></c><c r="C2" t="str"><f>Label</f><v>Sum=11</v></c></row></sheetData></worksheet>"#;
        let bytes = patch_xlsx(&[
            ("xl/workbook.xml", workbook_xml),
            ("xl/worksheets/sheet1.xml", sheet_xml),
        ]);
        let opened = run_editor(
            &bytes,
            json!({"protocol":"editor.v1","source":"defined.xlsx","from":"xlsx","action":"open"}),
        );
        let (open_header, _) = decode_frame(&opened);
        let applied = run_editor(
            &bytes,
            json!({
                "protocol":"editor.v1",
                "source":"defined.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"defined.xlsx#Totals/A1:A1",
                "expect_sha256": open_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (apply_header, edited) = decode_frame(&applied);
        assert_eq!(
            apply_header["formula_deltas"],
            json!([
                {"address":"defined.xlsx#Totals/A2:A2","before":"11","after":"15"},
                {"address":"defined.xlsx#Totals/B2:B2","before":"14","after":"18"},
                {"address":"defined.xlsx#Totals/C2:C2","before":"Sum=11","after":"Sum=15"}
            ])
        );
        let reopened = run_editor(
            edited,
            json!({"protocol":"editor.v1","source":"defined.xlsx","from":"xlsx","action":"open"}),
        );
        let (_, view) = decode_frame(&reopened);
        let rows: JsonValue = serde_json::from_slice(view).unwrap();
        assert_eq!(rows[2]["display"], "15");
        assert_eq!(rows[3]["display"], "18");
        assert_eq!(rows[4]["display"], "Sum=15");
    }

    #[test]
    fn hidden_rows_are_honored_by_subtotal_functions() {
        let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B4"/><sheetData><row r="1"><c r="A1" t="n"><v>10</v></c></row><row r="2" hidden="1"><c r="A2" t="n"><v>20</v></c></row><row r="3"><c r="A3" t="n"><v>5</v></c></row><row r="4"><c r="A4" t="n"><f>SUBTOTAL(109,A1:A3)</f><v>15</v></c><c r="B4" t="n"><f>SUBTOTAL(9,A1:A3)</f><v>35</v></c></row></sheetData></worksheet>"#;
        let bytes = patch_xlsx(&[("xl/worksheets/sheet1.xml", sheet_xml)]);
        let opened = run_editor(
            &bytes,
            json!({"protocol":"editor.v1","source":"hidden.xlsx","from":"xlsx","action":"open"}),
        );
        let (open_header, _) = decode_frame(&opened);
        let applied = run_editor(
            &bytes,
            json!({
                "protocol":"editor.v1",
                "source":"hidden.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"hidden.xlsx#Totals/A1:A1",
                "expect_sha256": open_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (apply_header, _) = decode_frame(&applied);
        assert_eq!(
            apply_header["formula_deltas"],
            json!([
                {"address":"hidden.xlsx#Totals/A4:A4","before":"15","after":"17"},
                {"address":"hidden.xlsx#Totals/B4:B4","before":"35","after":"37"}
            ])
        );

        let filtered_sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B4"/><sheetData><row r="1"><c r="A1" t="n"><v>10</v></c></row><row r="2" hidden="1"><c r="A2" t="n"><v>20</v></c></row><row r="3"><c r="A3" t="n"><v>5</v></c></row><row r="4"><c r="A4" t="n"><f>SUBTOTAL(109,A1:A3)</f><v>15</v></c><c r="B4" t="n"><f>SUBTOTAL(9,A1:A3)</f><v>15</v></c></row></sheetData><autoFilter ref="A1:A3"><filterColumn colId="0"><filters><filter val="5"/></filters></filterColumn></autoFilter></worksheet>"#;
        let filtered_bytes = patch_xlsx(&[("xl/worksheets/sheet1.xml", filtered_sheet_xml)]);
        let filtered_open = run_editor(
            &filtered_bytes,
            json!({"protocol":"editor.v1","source":"filtered.xlsx","from":"xlsx","action":"open"}),
        );
        let (filtered_header, _) = decode_frame(&filtered_open);
        let filtered_apply = run_editor(
            &filtered_bytes,
            json!({
                "protocol":"editor.v1",
                "source":"filtered.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"filtered.xlsx#Totals/A1:A1",
                "expect_sha256": filtered_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (filtered_apply_header, _) = decode_frame(&filtered_apply);
        assert_eq!(
            filtered_apply_header["formula_deltas"],
            json!([
                {"address":"filtered.xlsx#Totals/A4:A4","before":"15","after":"17"},
                {"address":"filtered.xlsx#Totals/B4:B4","before":"15","after":"17"}
            ])
        );

        let empty_filter_col_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:B4"/><sheetData><row r="1"><c r="A1" t="n"><v>10</v></c></row><row r="2" hidden="1"><c r="A2" t="n"><v>20</v></c></row><row r="3"><c r="A3" t="n"><v>5</v></c></row><row r="4"><c r="A4" t="n"><f>SUBTOTAL(109,A1:A3)</f><v>15</v></c><c r="B4" t="n"><f>SUBTOTAL(9,A1:A3)</f><v>35</v></c></row></sheetData><autoFilter ref="A1:A3"><filterColumn colId="0" hiddenButton="1"/></autoFilter></worksheet>"#;
        let empty_col_bytes = patch_xlsx(&[("xl/worksheets/sheet1.xml", empty_filter_col_xml)]);
        let empty_col_open = run_editor(
            &empty_col_bytes,
            json!({"protocol":"editor.v1","source":"empty-col.xlsx","from":"xlsx","action":"open"}),
        );
        let (empty_col_header, _) = decode_frame(&empty_col_open);
        let empty_col_apply = run_editor(
            &empty_col_bytes,
            json!({
                "protocol":"editor.v1",
                "source":"empty-col.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"empty-col.xlsx#Totals/A1:A1",
                "expect_sha256": empty_col_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (empty_col_apply_header, _) = decode_frame(&empty_col_apply);
        assert_eq!(
            empty_col_apply_header["formula_deltas"],
            json!([
                {"address":"empty-col.xlsx#Totals/A4:A4","before":"15","after":"17"},
                {"address":"empty-col.xlsx#Totals/B4:B4","before":"35","after":"37"}
            ])
        );
    }

    #[test]
    fn table_filters_are_honored_by_subtotal_functions() {
        let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:F6"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Group</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="A3" t="inlineStr"><is><t>y</t></is></c><c r="B3" t="n"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>x</t></is></c><c r="B4" t="n"><v>5</v></c></row><row r="5" hidden="1"><c r="B5" t="n"><v>100</v></c></row><row r="6"><c r="B6" t="n"><f>SUBTOTAL(9,B2:B4)</f><v>15</v></c><c r="C6" t="n"><v>1</v></c><c r="D6" t="n"><f>SUBTOTAL(109,B2:B4)</f><v>15</v></c><c r="E6" t="n"><f>SUBTOTAL(9,B2:B5)</f><v>115</v></c><c r="F6" t="n"><f>SUBTOTAL(109,B2:B5)</f><v>15</v></c></row></sheetData><tableParts count="1"><tablePart r:id="rTable1"/></tableParts></worksheet>"#;
        let sheet_rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rTable1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>"#;
        let active_table_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Items" displayName="Items" ref="A1:B4" headerRowCount="1" totalsRowCount="0"><autoFilter ref="A1:B4"><filterColumn colId="0"><filters><filter val="x"/></filters></filterColumn></autoFilter><tableColumns count="2"><tableColumn id="1" name="Group"/><tableColumn id="2" name="Amount"/></tableColumns></table>"#;
        let bytes = patch_xlsx(&[
            ("xl/worksheets/sheet1.xml", sheet_xml),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels_xml),
            ("xl/tables/table1.xml", active_table_xml),
        ]);
        let opened = run_editor(
            &bytes,
            json!({"protocol":"editor.v1","source":"table-filtered.xlsx","from":"xlsx","action":"open"}),
        );
        let (open_header, _) = decode_frame(&opened);

        let unrelated = run_editor(
            &bytes,
            json!({
                "protocol":"editor.v1",
                "source":"table-filtered.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"table-filtered.xlsx#Totals/C6:C6",
                "expect_sha256": open_header["revision"],
                "kind":"number",
                "new":"2"
            }),
        );
        let (unrelated_header, unrelated_bytes) = decode_frame(&unrelated);
        assert_eq!(unrelated_header["formula_deltas"], json!([]));
        let reopened = run_editor(
            unrelated_bytes,
            json!({"protocol":"editor.v1","source":"table-filtered.xlsx","from":"xlsx","action":"open"}),
        );
        let (_, view) = decode_frame(&reopened);
        let entries: JsonValue = serde_json::from_slice(view).unwrap();
        let b6 = entries
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["address"] == "table-filtered.xlsx#Totals/B6:B6")
            .unwrap();
        assert_eq!(b6["display"], "15");

        let edited = run_editor(
            &bytes,
            json!({
                "protocol":"editor.v1",
                "source":"table-filtered.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"table-filtered.xlsx#Totals/B2:B2",
                "expect_sha256": open_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (edited_header, _) = decode_frame(&edited);
        assert_eq!(
            edited_header["formula_deltas"],
            json!([
                {"address":"table-filtered.xlsx#Totals/B6:B6","before":"15","after":"17"},
                {"address":"table-filtered.xlsx#Totals/D6:D6","before":"15","after":"17"},
                {"address":"table-filtered.xlsx#Totals/E6:E6","before":"115","after":"117"},
                {"address":"table-filtered.xlsx#Totals/F6:F6","before":"15","after":"17"}
            ])
        );

        let inactive_table_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Items" displayName="Items" ref="A1:B4" headerRowCount="1" totalsRowCount="0"><autoFilter ref="A1:B4"><filterColumn colId="0" hiddenButton="1"/></autoFilter><tableColumns count="2"><tableColumn id="1" name="Group"/><tableColumn id="2" name="Amount"/></tableColumns></table>"#;
        let inactive_sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D6"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Group</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="A3" t="inlineStr"><is><t>y</t></is></c><c r="B3" t="n"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>x</t></is></c><c r="B4" t="n"><v>5</v></c></row><row r="6"><c r="B6" t="n"><f>SUBTOTAL(9,B2:B4)</f><v>35</v></c><c r="D6" t="n"><f>SUBTOTAL(109,B2:B4)</f><v>15</v></c></row></sheetData><tableParts count="1"><tablePart r:id="rTable1"/></tableParts></worksheet>"#;
        let inactive_bytes = patch_xlsx(&[
            ("xl/worksheets/sheet1.xml", inactive_sheet_xml),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels_xml),
            ("xl/tables/table1.xml", inactive_table_xml),
        ]);
        let inactive_open = run_editor(
            &inactive_bytes,
            json!({"protocol":"editor.v1","source":"table-unfiltered.xlsx","from":"xlsx","action":"open"}),
        );
        let (inactive_header, _) = decode_frame(&inactive_open);
        let inactive_apply = run_editor(
            &inactive_bytes,
            json!({
                "protocol":"editor.v1",
                "source":"table-unfiltered.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"table-unfiltered.xlsx#Totals/B2:B2",
                "expect_sha256": inactive_header["revision"],
                "kind":"number",
                "new":"12"
            }),
        );
        let (inactive_apply_header, _) = decode_frame(&inactive_apply);
        assert_eq!(
            inactive_apply_header["formula_deltas"],
            json!([
                {"address":"table-unfiltered.xlsx#Totals/B6:B6","before":"35","after":"37"},
                {"address":"table-unfiltered.xlsx#Totals/D6:D6","before":"15","after":"17"}
            ])
        );

        let multi_sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D10"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>G1</t></is></c><c r="B1" t="inlineStr"><is><t>V1</t></is></c></row><row r="2"><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="B3" t="n"><v>20</v></c></row><row r="6"><c r="A6" t="inlineStr"><is><t>G2</t></is></c><c r="B6" t="inlineStr"><is><t>V2</t></is></c></row><row r="7"><c r="B7" t="n"><v>4</v></c></row><row r="8" hidden="1"><c r="B8" t="n"><v>9</v></c></row><row r="10"><c r="B10" t="n"><f>SUBTOTAL(9,B2:B3)</f><v>30</v></c><c r="C10" t="n"><f>SUBTOTAL(9,B7:B8)</f><v>4</v></c><c r="D10" t="n"><v>1</v></c></row></sheetData><tableParts count="2"><tablePart r:id="rTable1"/><tablePart r:id="rTable2"/></tableParts></worksheet>"#;
        let multi_rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rTable1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/><Relationship Id="rTable2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table2.xml"/></Relationships>"#;
        let table2_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="2" name="Second" displayName="Second" ref="A6:B8" headerRowCount="1" totalsRowCount="0"><autoFilter ref="A6:B8"><filterColumn colId="1"><customFilters><customFilter operator="lessThan" val="5"/></customFilters></filterColumn></autoFilter><tableColumns count="2"><tableColumn id="1" name="G2"/><tableColumn id="2" name="V2"/></tableColumns></table>"#;
        let multi_bytes = patch_xlsx(&[
            ("xl/worksheets/sheet1.xml", multi_sheet_xml),
            ("xl/worksheets/_rels/sheet1.xml.rels", multi_rels_xml),
            ("xl/tables/table1.xml", inactive_table_xml),
            ("xl/tables/table2.xml", table2_xml),
        ]);
        let multi_open = run_editor(
            &multi_bytes,
            json!({"protocol":"editor.v1","source":"multi-table.xlsx","from":"xlsx","action":"open"}),
        );
        let (multi_header, _) = decode_frame(&multi_open);
        let multi_apply = run_editor(
            &multi_bytes,
            json!({
                "protocol":"editor.v1",
                "source":"multi-table.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"multi-table.xlsx#Totals/D10:D10",
                "expect_sha256": multi_header["revision"],
                "kind":"number",
                "new":"2"
            }),
        );
        let (multi_apply_header, _) = decode_frame(&multi_apply);
        assert_eq!(multi_apply_header["formula_deltas"], json!([]));
    }

    #[test]
    fn worksheet_alternate_content_and_extlst_filters_preserve_subtotal() {
        let variants = [
            (
                "sheet-alt-content.xlsx",
                r#"<autoFilter ref="A1:B4"><filterColumn colId="0"><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><mc:Choice Requires="x14"><x14:iconFilter iconSet="3Stars" iconId="0"/></mc:Choice><mc:Fallback><customFilters><customFilter operator="notEqual" val="y"/></customFilters></mc:Fallback></mc:AlternateContent></filterColumn></autoFilter>"#,
            ),
            (
                "sheet-extlst-filter.xlsx",
                r#"<autoFilter ref="A1:B4"><filterColumn colId="0"><extLst><ext uri="{00000000-0000-0000-0000-000000000000}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:filterColumn colId="0"><x14:customFilters><x14:customFilter operator="notEqual" val="y"/></x14:customFilters></x14:filterColumn></ext></extLst></filterColumn></autoFilter>"#,
            ),
        ];
        for (source, auto_filter) in variants {
            let sheet_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D6"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Group</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="A3" t="inlineStr"><is><t>y</t></is></c><c r="B3" t="n"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>x</t></is></c><c r="B4" t="n"><v>5</v></c></row><row r="6"><c r="B6" t="n"><f>SUBTOTAL(9,B2:B4)</f><v>15</v></c><c r="C6" t="n"><v>1</v></c><c r="D6" t="n"><f>SUBTOTAL(109,B2:B4)</f><v>15</v></c></row></sheetData>{auto_filter}</worksheet>"#
            );
            let bytes = patch_xlsx(&[("xl/worksheets/sheet1.xml", &sheet_xml)]);
            let opened = run_editor(
                &bytes,
                json!({"protocol":"editor.v1","source":source,"from":"xlsx","action":"open"}),
            );
            let (open_header, _) = decode_frame(&opened);

            let unrelated = run_editor(
                &bytes,
                json!({
                    "protocol":"editor.v1",
                    "source":source,
                    "from":"xlsx",
                    "action":"apply",
                    "address":format!("{source}#Totals/C6:C6"),
                    "expect_sha256": open_header["revision"],
                    "kind":"number",
                    "new":"2"
                }),
            );
            let (unrelated_header, unrelated_bytes) = decode_frame(&unrelated);
            assert_eq!(unrelated_header["formula_deltas"], json!([]), "{source}");
            let reopened = run_editor(
                unrelated_bytes,
                json!({"protocol":"editor.v1","source":source,"from":"xlsx","action":"open"}),
            );
            let (_, view) = decode_frame(&reopened);
            let entries: JsonValue = serde_json::from_slice(view).unwrap();
            let b6 = entries
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["address"] == format!("{source}#Totals/B6:B6"))
                .unwrap();
            assert_eq!(b6["display"], "15", "{source}");

            let edited = run_editor(
                &bytes,
                json!({
                    "protocol":"editor.v1",
                    "source":source,
                    "from":"xlsx",
                    "action":"apply",
                    "address":format!("{source}#Totals/B2:B2"),
                    "expect_sha256": open_header["revision"],
                    "kind":"number",
                    "new":"12"
                }),
            );
            let (edited_header, _) = decode_frame(&edited);
            assert_eq!(
                edited_header["formula_deltas"],
                json!([
                    {"address":format!("{source}#Totals/B6:B6"),"before":"15","after":"17"},
                    {"address":format!("{source}#Totals/D6:D6"),"before":"15","after":"17"}
                ]),
                "{source}"
            );
        }
    }

    #[test]
    fn table_alternate_content_and_extlst_filters_preserve_subtotal() {
        let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><dimension ref="A1:D6"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Group</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>x</t></is></c><c r="B2" t="n"><v>10</v></c></row><row r="3" hidden="1"><c r="A3" t="inlineStr"><is><t>y</t></is></c><c r="B3" t="n"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>x</t></is></c><c r="B4" t="n"><v>5</v></c></row><row r="6"><c r="B6" t="n"><f>SUBTOTAL(9,B2:B4)</f><v>15</v></c><c r="C6" t="n"><v>1</v></c><c r="D6" t="n"><f>SUBTOTAL(109,B2:B4)</f><v>15</v></c></row></sheetData><tableParts count="1"><tablePart r:id="rTable1"/></tableParts></worksheet>"#;
        let sheet_rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rTable1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/></Relationships>"#;
        let variants = [
            (
                "table-alt-content.xlsx",
                r#"<autoFilter ref="A1:B4"><filterColumn colId="0"><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><mc:Choice Requires="x14"><x14:iconFilter iconSet="3Stars" iconId="0"/></mc:Choice><mc:Fallback><customFilters><customFilter operator="notEqual" val="y"/></customFilters></mc:Fallback></mc:AlternateContent></filterColumn></autoFilter>"#,
            ),
            (
                "table-extlst-filter.xlsx",
                r#"<autoFilter ref="A1:B4"><filterColumn colId="0"><extLst><ext uri="{00000000-0000-0000-0000-000000000000}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:filterColumn colId="0"><x14:customFilters><x14:customFilter operator="notEqual" val="y"/></x14:customFilters></x14:filterColumn></ext></extLst></filterColumn></autoFilter>"#,
            ),
        ];
        for (source, auto_filter) in variants {
            let table_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Items" displayName="Items" ref="A1:B4" headerRowCount="1" totalsRowCount="0">{auto_filter}<tableColumns count="2"><tableColumn id="1" name="Group"/><tableColumn id="2" name="Amount"/></tableColumns></table>"#
            );
            let bytes = patch_xlsx(&[
                ("xl/worksheets/sheet1.xml", sheet_xml),
                ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels_xml),
                ("xl/tables/table1.xml", &table_xml),
            ]);
            let opened = run_editor(
                &bytes,
                json!({"protocol":"editor.v1","source":source,"from":"xlsx","action":"open"}),
            );
            let (open_header, _) = decode_frame(&opened);

            let unrelated = run_editor(
                &bytes,
                json!({
                    "protocol":"editor.v1",
                    "source":source,
                    "from":"xlsx",
                    "action":"apply",
                    "address":format!("{source}#Totals/C6:C6"),
                    "expect_sha256": open_header["revision"],
                    "kind":"number",
                    "new":"2"
                }),
            );
            let (unrelated_header, unrelated_bytes) = decode_frame(&unrelated);
            assert_eq!(unrelated_header["formula_deltas"], json!([]), "{source}");
            let reopened = run_editor(
                unrelated_bytes,
                json!({"protocol":"editor.v1","source":source,"from":"xlsx","action":"open"}),
            );
            let (_, view) = decode_frame(&reopened);
            let entries: JsonValue = serde_json::from_slice(view).unwrap();
            let b6 = entries
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["address"] == format!("{source}#Totals/B6:B6"))
                .unwrap();
            assert_eq!(b6["display"], "15", "{source}");

            let edited = run_editor(
                &bytes,
                json!({
                    "protocol":"editor.v1",
                    "source":source,
                    "from":"xlsx",
                    "action":"apply",
                    "address":format!("{source}#Totals/B2:B2"),
                    "expect_sha256": open_header["revision"],
                    "kind":"number",
                    "new":"12"
                }),
            );
            let (edited_header, _) = decode_frame(&edited);
            assert_eq!(
                edited_header["formula_deltas"],
                json!([
                    {"address":format!("{source}#Totals/B6:B6"),"before":"15","after":"17"},
                    {"address":format!("{source}#Totals/D6:D6"),"before":"15","after":"17"}
                ]),
                "{source}"
            );
        }
    }

    #[test]
    fn typed_refusals_preserve_cycles_preflight_and_budget_exhaustion() {
        let opened = run_editor(
            FIXTURE,
            json!({"protocol":"editor.v1","source":"cycle.xlsx","from":"xlsx","action":"open"}),
        );
        let (open_header, _) = decode_frame(&opened);
        let cycle = run_editor(
            FIXTURE,
            json!({
                "protocol":"editor.v1",
                "source":"cycle.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"cycle.xlsx#Totals/A1:A1",
                "expect_sha256": open_header["revision"],
                "kind":"formula",
                "new":"=A1"
            }),
        );
        assert_eq!(cycle.code, CODE_CONVERT);
        assert!(
            cycle.message().contains("Totals/A1")
                && cycle.message().contains("depends on its own cell"),
            "unexpected cycle message: {}",
            cycle.message()
        );

        let unsupported = run_editor(
            FIXTURE,
            json!({
                "protocol":"editor.v1",
                "source":"fn.xlsx",
                "from":"xlsx",
                "action":"apply",
                "address":"fn.xlsx#Totals/A1:A1",
                "expect_sha256": open_header["revision"],
                "kind":"formula",
                "new":"=WEBSERVICE(\"https://example.invalid\")"
            }),
        );
        assert_eq!(unsupported.code, CODE_CONVERT);
        assert!(
            unsupported.message().contains("WEBSERVICE"),
            "unexpected unsupported message: {}",
            unsupported.message()
        );

        let mut model_book = model::Workbook::default();
        let mut sheet = model::Sheet::new("Totals");
        let a1 = model::CellPos::new(0, 0).unwrap();
        let a2 = model::CellPos::new(1, 0).unwrap();
        sheet.cells.insert(
            a1,
            model::Cell::from(CellValue::Number(Number::new(1.0).unwrap())),
        );
        sheet.cells.insert(
            a2,
            model::Cell::from(CellContent::formula(
                "=SUM(A1:A100)",
                model::FormulaState::StaleUncomputed,
            )),
        );
        model_book.push(sheet).unwrap();
        let id = weavon_core::revision::Sha256Digest::of(b"budget-test");
        let response = Local
            .calculate(Request {
                id,
                revision: id,
                package: &[],
                workbook: &model_book,
                arrays: &[],
                changes: &[],
                preflight: &[],
                date_1904: false,
                max_cells: 1024,
                max_steps: 1,
            })
            .expect("budget refusal should return a typed Response");
        let budget = response
            .evaluation
            .budget_exhausted
            .expect("budget_exhausted should be populated");
        assert_eq!(budget.cells, vec![CellAddress::new("Totals", a2)]);
        assert!(budget.steps_used <= response.steps);
    }
}
