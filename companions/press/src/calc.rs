use crate::wire::{Error::*, *};
use std::collections::BTreeSet;
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind as K, JsonRef as J, JsonValue},
};
use weavon_companion_ipc::protocol::Grant;
use weavon_xlsx_calc_core::{
    CalcRefusal, CellPos, DateSystem, Engine, ExcelError, Limits, Value, Workbook,
};

fn coord(v: J<'_>) -> Result<(usize, CellPos)> {
    let pos = CellPos::parse(string(v, "cell")?).ok_or(Invalid)?;
    check(pos.to_string() == string(v, "cell")?)?;
    Ok((number(v, "sheet")?.try_into().map_err(|_| Invalid)?, pos))
}
fn scalar(v: J<'_>) -> Result<Value> {
    Ok(match v.kind() {
        K::Null => Value::Empty,
        K::Bool(b) => Value::Bool(b),
        K::Number(n) => Value::Number(finite(n)?),
        K::String(s) if s.len() <= 32767 => Value::Text(s.to_owned()),
        K::Object(1) => Value::Error(ExcelError::from_code(string(v, "error")?).ok_or(Invalid)?),
        _ => return Err(Invalid),
    })
}
fn value(v: &Value, out: &mut String, cap: usize) -> Result<()> {
    out.push_str("{\"type\":");
    match v {
        Value::Empty => out.push_str("\"empty\""),
        Value::Number(n) if n.is_finite() => out.push_str(&format!(r#""number","value":{n}"#)),
        Value::Bool(b) => out.push_str(&format!(r#""bool","value":{b}"#)),
        Value::Error(e) => out.push_str(&format!(r#""error","value":{}"#, quote(e.code()))),
        Value::Text(s) => {
            if s.len() > cap {
                return Err(Limit);
            }
            out.push_str("\"text\",\"value\":");
            out.push_str(&quote(s));
        }
        Value::Array(rows) => {
            out.push_str("\"array\",\"value\":[");
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push(',')
                }
                out.push('[');
                for (j, v) in row.iter().enumerate() {
                    if j > 0 {
                        out.push(',')
                    }
                    value(v, out, cap)?;
                }
                out.push(']');
            }
            out.push(']');
        }
        _ => return Err(Invalid),
    }
    out.push('}');
    if out.len() > cap {
        return Err(Limit);
    }
    Ok(())
}
pub(crate) fn run(
    body: &[u8],
    g: Grant,
    expected_dates: Option<u64>,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    if body.len() > 16 << 20 {
        return Err(Limit);
    }
    f.step(body.len())?;
    let doc = JsonValue::parse_bytes(body, f)?;
    let root = doc.root();
    shape(root, 6)?;
    let revision = digest(root, "revision")?;
    let dates = number(root, "date_system")?;
    check(expected_dates.is_none_or(|expected| expected == dates))?;
    let dates = match dates {
        1900 => DateSystem::Excel1900,
        1904 => DateSystem::Excel1904,
        _ => return Err(Invalid),
    };
    let mut book = Workbook::new();
    book.set_date_system(dates);
    let mut names = BTreeSet::new();
    for sheet in items(field(root, "sheets")?)? {
        let name = text(sheet)?;
        check(
            !name.is_empty()
                && name.chars().count() <= 31
                && !name.contains(['/', '\\', '?', '*', ':', '[', ']'])
                && names.insert(name.to_lowercase()),
        )?;
        f.reserve(512)?;
        book.add_sheet(name);
    }
    let mut cells = BTreeSet::new();
    for cell in items(field(root, "cells")?)? {
        shape(cell, 3)?;
        let key = coord(cell)?;
        let (sheet, pos) = key;
        let sheet_id = book.sheet_id(sheet).ok_or(Invalid)?;
        f.reserve(512)?;
        let formula = cell.get("formula").map(text).transpose()?;
        check(cells.insert(key))?;
        if let Some(s) = formula {
            check(!s.is_empty() && s.len() <= 8192)?;
            f.reserve(16 * s.len())?;
            book.set_formula(sheet_id, pos, s);
        } else {
            let v = field(cell, "value")?;
            if let K::String(s) = v.kind() {
                f.reserve(s.len())?;
            }
            book.set_value(sheet_id, pos, scalar(v)?);
        }
    }
    let mut seen = BTreeSet::new();
    let mut changed = Vec::new();
    for cell in items(field(root, "changed")?)? {
        shape(cell, 2)?;
        let key = coord(cell)?;
        check(cells.contains(&key) && seen.insert(key))?;
        changed.push((key, book.sheet_id(key.0).ok_or(Invalid)?));
    }
    check(!changed.is_empty())?;
    let cap = g.max_out.min(16 << 20).min(f.bytes_left() as u64) as usize;
    let l = field(root, "limits")?;
    shape(l, 5)?;
    let limits = Limits {
        formula_steps: number(l, "formula_steps")?.min(50_000_000),
        total_steps: number(l, "total_steps")?.min(f.steps_left() as u64),
        depth: number(l, "depth")?.min(g.depth.into()).min(96) as u32,
        array_cells: number(l, "array_cells")?.min((cap / 32) as u64).min(262144),
        text_bytes: number(l, "text_bytes")?.min(cap as u64),
    };
    let mut engine = Engine::with_limits(book, limits);
    let key = Sha256::digest(body);
    let mut out =
        format!(r#"{{"version":1,"request_sha256":"{key}","revision":"{revision}","results":["#);
    for (i, ((sheet, pos), id)) in changed.iter().enumerate() {
        if i > 0 {
            out.push(',')
        }
        out.push_str(&format!(r#"{{"sheet":{sheet},"cell":"{pos}","#));
        match engine.value(*id, *pos) {
            Ok(v) => {
                out.push_str("\"result\":");
                value(&v, &mut out, cap)?;
            }
            Err(e) => {
                out.push_str(&format!(r#""refusal":"{}""#, e.code()));
                if let CalcRefusal::BudgetExhausted(b) = e.root_cause() {
                    out.push_str(&format!(r#","budget":"{b:?}""#));
                }
            }
        }
        out.push('}');
        if out.len() > cap {
            return Err(Limit);
        }
    }
    f.step(engine.steps_used().try_into().map_err(|_| Limit)?)?;
    out.push_str("]}");
    f.reserve(out.len())?;
    if out.len() > cap {
        return Err(Limit);
    }
    Ok(out.into_bytes())
}

/// Re-evaluate the exact request before accepting a result, including order and types.
pub fn verify_calculation(body: &[u8], grant: Grant, response: &[u8]) -> Result<()> {
    let mut f = fuel(grant);
    f.reserve(body.len())?;
    check(response.len() as u64 <= grant.max_out && run(body, grant, None, &mut f)? == response)
}
