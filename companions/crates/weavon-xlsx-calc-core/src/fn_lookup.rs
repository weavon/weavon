use std::cmp::Ordering;

use crate::address::{Area, CellPos, MAX_COLS, MAX_ROWS, column_name};
use crate::coerce::{compare_text, same_text};
use crate::criteria::Pattern;
use crate::eval::{Eval, Stop, number};
use crate::grid::Grid;
use crate::operand::{Args, Operand, Vector, View};
use crate::refusal::CalcRefusal;
use crate::value::{ExcelError, Value};
use crate::workbook::Slot;

fn fails<T>(error: ExcelError) -> Eval<T> {
    Err(Stop::Error(error))
}

/// Compares two values of the same type. Values of different types, blanks and
/// errors have no order in a lookup.
fn order(value: &Value, wanted: &Value) -> Option<Ordering> {
    match (value, wanted) {
        (Value::Number(a), Value::Number(b)) => a.partial_cmp(b),
        (Value::Text(a), Value::Text(b)) => Some(compare_text(a, b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

/// Which element a lookup takes when no element is equal.
#[derive(Clone, Copy, PartialEq)]
enum Near {
    Exact,
    NextSmaller,
    NextLarger,
    Wildcard,
}

/// A blank lookup value stands for 0.
fn wanted(args: &Args<'_, '_>) -> Value {
    match args.value(0) {
        Value::Empty => Value::Number(0.0),
        other => other.clone(),
    }
}

/// Searches from the first or from the last element.
fn scan(
    args: &Args<'_, '_>,
    vector: Vector<'_>,
    wanted: &Value,
    near: Near,
    from_last: bool,
) -> Eval<Option<u32>> {
    let pattern = match wanted {
        Value::Text(text) if near == Near::Wildcard && Pattern::is_wild(text) => {
            Some(Pattern::new(text))
        }
        _ => None,
    };
    let stored = vector.stored();
    let visited = stored + u32::from(stored < vector.len());
    args.env.spend(u64::from(visited))?;
    let mut best: Option<(u32, &Value)> = None;
    for step in 0..visited {
        let index = match (from_last, step) {
            (true, 0) => vector.len() - 1,
            (true, _) => visited - 1 - step,
            _ => step,
        };
        let value = vector.at(index)?;
        let equal = match (&pattern, value, wanted) {
            (Some(pattern), Value::Text(text), _) => pattern.matches(text),
            (None, Value::Text(text), Value::Text(wanted)) => same_text(text, wanted),
            _ => order(value, wanted) == Some(Ordering::Equal),
        };
        if equal {
            return Ok(Some(index));
        }
        let side = match near {
            Near::NextSmaller => Ordering::Less,
            Near::NextLarger => Ordering::Greater,
            Near::Exact | Near::Wildcard => continue,
        };
        let closer = |best: &Value| order(value, best) == Some(side.reverse());
        if order(value, wanted) == Some(side) && best.is_none_or(|(_, best)| closer(best)) {
            best = Some((index, value));
        }
    }
    Ok(best.map(|(index, _)| index))
}

/// Finds the last element that is not greater than the wanted value, in a vector
/// that ascends. With `descending`, it finds the last one that is not less.
fn bisect(
    args: &Args<'_, '_>,
    vector: Vector<'_>,
    wanted: &Value,
    descending: bool,
) -> Eval<Option<u32>> {
    let (mut low, mut high) = (0, vector.stored());
    let mut found = None;
    while low < high {
        let middle = low + (high - low) / 2;
        let mut probe = middle;
        let relation = loop {
            args.env.spend(1)?;
            match order(vector.at(probe)?, wanted) {
                Some(relation) => break Some(relation),
                None if probe + 1 < high => probe += 1,
                None => break None,
            }
        };
        let relation = relation.map(|r| if descending { r.reverse() } else { r });
        if relation.is_some_and(Ordering::is_le) {
            found = Some(probe);
            low = probe + 1;
        } else {
            high = middle;
        }
    }
    Ok(found)
}

/// The match rule of `VLOOKUP` and `MATCH`.
fn classic(args: &Args<'_, '_>, vector: Vector<'_>, exact: bool) -> Eval<u32> {
    let wanted = wanted(args);
    let found = if exact {
        scan(args, vector, &wanted, Near::Wildcard, false)?
    } else {
        bisect(args, vector, &wanted, false)?
    };
    found.ok_or(Stop::Error(ExcelError::Na))
}

pub(crate) fn match_position(args: &Args<'_, '_>) -> Eval<Operand> {
    let kind = args.num_or(2, 1.0)?;
    let view = args.view(1)?;
    let Some(vector) = view.vector() else {
        return fails(ExcelError::Na);
    };
    let found = if kind < 0.0 {
        let found = bisect(args, vector, &wanted(args), true)?;
        found.ok_or(Stop::Error(ExcelError::Na))?
    } else {
        classic(args, vector, kind == 0.0)?
    };
    number(f64::from(found) + 1.0)
}

/// `VLOOKUP` with `vertical` set, and `HLOOKUP` without it.
fn table_lookup(args: &Args<'_, '_>, vertical: bool) -> Eval<Operand> {
    let view = args.view(1)?;
    let offset = args.num(2)?.trunc();
    if offset < 1.0 {
        return fails(ExcelError::Value);
    }
    let exact = !args.flag_or(3, true)?;
    let width = if vertical { view.cols() } else { view.rows() };
    if offset > f64::from(width) {
        return fails(ExcelError::Ref);
    }
    let offset = offset as u32 - 1;
    let found = classic(args, Vector::edge(&view, vertical), exact)?;
    let value = if vertical {
        view.at(found, offset)?
    } else {
        view.at(offset, found)?
    };
    Ok(Operand::Value(value.clone()))
}

pub(crate) fn vlookup(args: &Args<'_, '_>) -> Eval<Operand> {
    table_lookup(args, true)
}

pub(crate) fn hlookup(args: &Args<'_, '_>) -> Eval<Operand> {
    table_lookup(args, false)
}

/// `LOOKUP`, with a result vector or with a table that holds both vectors.
pub(crate) fn lookup(args: &Args<'_, '_>) -> Eval<Operand> {
    let table = args.view(1)?;
    let vertical = table.rows() >= table.cols();
    let found = classic(args, Vector::edge(&table, vertical), false)?;
    if args.len() < 3 {
        let value = if vertical {
            table.at(found, table.cols() - 1)?
        } else {
            table.at(table.rows() - 1, found)?
        };
        return Ok(Operand::Value(value.clone()));
    }
    let results = args.view(2)?;
    match results.vector() {
        Some(vector) if found < vector.len() => Ok(Operand::Value(vector.at(found)?.clone())),
        _ => fails(ExcelError::Na),
    }
}

/// The search of `XLOOKUP` and `XMATCH`.
fn extended(args: &Args<'_, '_>, vector: Vector<'_>, first: usize) -> Eval<Option<u32>> {
    let near = match args.int_or(first, 0)? {
        0 => Near::Exact,
        -1 => Near::NextSmaller,
        1 => Near::NextLarger,
        2 => Near::Wildcard,
        _ => return fails(ExcelError::Value),
    };
    let mode = if args.given(first + 1) {
        args.int(first + 1)?
    } else {
        1
    };
    let from_last = match mode {
        1 | 2 | -2 => false,
        -1 => true,
        _ => return fails(ExcelError::Value),
    };
    // A binary search finds the same element when the vector is in order. Excel
    // documents no result for the other case.
    if mode.abs() == 2 && !in_order(args, vector, mode < 0)? {
        return Err(CalcRefusal::UnsupportedArgument {
            function: if first == 2 { "XMATCH" } else { "XLOOKUP" },
        }
        .into());
    }
    scan(args, vector, &wanted(args), near, from_last)
}

fn in_order(args: &Args<'_, '_>, vector: Vector<'_>, descending: bool) -> Eval<bool> {
    args.env.spend(u64::from(vector.stored()))?;
    let forbidden = if descending {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    for index in 1..vector.stored() {
        let relation = order(vector.at(index - 1)?, vector.at(index)?);
        if relation.is_none_or(|relation| relation == forbidden) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn xmatch(args: &Args<'_, '_>) -> Eval<Operand> {
    let view = args.view(1)?;
    let Some(vector) = view.vector() else {
        return fails(ExcelError::Value);
    };
    match extended(args, vector, 2)? {
        Some(found) => number(f64::from(found) + 1.0),
        None => fails(ExcelError::Na),
    }
}

pub(crate) fn xlookup(args: &Args<'_, '_>) -> Eval<Operand> {
    let view = args.view(1)?;
    let Some(vector) = view.vector() else {
        return fails(ExcelError::Value);
    };
    let results = args.view(2)?;
    let vertical = vector.is_vertical() && (view.rows() > 1 || results.rows() == 1);
    let length = if vertical {
        results.rows()
    } else {
        results.cols()
    };
    if length != vector.len() {
        return fails(ExcelError::Value);
    }
    match extended(args, vector, 4)? {
        None if args.given(3) => Ok(args.operand(3).clone()),
        None => fails(ExcelError::Na),
        Some(found) => part(args, args.operand(2), &results, vertical, found),
    }
}

/// Returns one row, or one column without `row`, of a range or an array.
fn part(
    args: &Args<'_, '_>,
    source: &Operand,
    view: &View<'_>,
    row: bool,
    index: u32,
) -> Eval<Operand> {
    if let Operand::Area(area) = source {
        let (mut first, mut last) = (area.first, area.last);
        if row {
            first.row += index;
            last.row = first.row;
        } else {
            first.col += index;
            last.col = first.col;
        }
        return Ok(Operand::Area(Area::span(area.sheet, first, last)));
    }
    let (rows, cols) = if row {
        (1, view.cols())
    } else {
        (view.rows(), 1)
    };
    let cells = args.env.collect_cells(rows, cols, |r, c| {
        let value = if row {
            view.at(index, c)
        } else {
            view.at(r, index)
        };
        Ok(value?.clone())
    })?;
    Ok(match cells.as_slice() {
        [value] => Operand::Value(value.clone()),
        _ => Grid::new(rows, cols, cells, Vec::new()).into(),
    })
}

/// Reads a row or a column number of `INDEX`, where 0 selects all.
fn position(args: &Args<'_, '_>, index: usize) -> Eval<u32> {
    let position = args.num_or(index, 0.0)?.trunc();
    if position < 0.0 {
        return fails(ExcelError::Value);
    }
    Ok(position.min(f64::from(u32::MAX)) as u32)
}

pub(crate) fn index(args: &Args<'_, '_>) -> Eval<Operand> {
    let source = args.operand(0);
    if let Operand::Value(Value::Error(error)) = source {
        return fails(*error);
    }
    let area = match source {
        Operand::Union(areas) => {
            let chosen = args.int_or(3, 1)?;
            match areas.get(chosen.saturating_sub(1) as usize) {
                Some(area) => Some(*area),
                None => return fails(ExcelError::Ref),
            }
        }
        Operand::Area(area) => Some(*area),
        _ => None,
    };
    let (rows, cols) = match (area, source) {
        (Some(area), _) => (area.rows(), area.cols()),
        (None, Operand::Grid(grid)) => (grid.rows(), grid.cols()),
        _ => (1, 1),
    };
    if area.is_some() && !matches!(source, Operand::Union(_)) && args.int_or(3, 1)? != 1 {
        return fails(ExcelError::Ref);
    }
    let (mut row, mut col) = (position(args, 1)?, position(args, 2)?);
    if args.len() == 2 && rows == 1 {
        (row, col) = (0, row);
    }
    if row > rows || col > cols {
        return fails(ExcelError::Ref);
    }
    let Some(area) = area else {
        let view = args.env.view(source)?;
        return match (row, col) {
            (0, 0) => Ok(source.clone()),
            (0, col) if rows > 1 => part(args, source, &view, false, col - 1),
            (row, 0) if cols > 1 => part(args, source, &view, true, row - 1),
            _ => Ok(view.at(row.max(1) - 1, col.max(1) - 1)?.clone().into()),
        };
    };
    let range = |start: u32, end: u32, chosen: u32| match chosen {
        0 => (start, end),
        _ => (start + chosen - 1, start + chosen - 1),
    };
    let (top, bottom) = range(area.first.row, area.last.row, row);
    let (left, right) = range(area.first.col, area.last.col, col);
    Ok(Operand::Area(Area::span(
        area.sheet,
        CellPos::new(top, left),
        CellPos::new(bottom, right),
    )))
}

/// Numbers the rows or the columns of a reference, or of the formula's cell.
fn numbers_of(args: &Args<'_, '_>, rows: bool) -> Eval<Operand> {
    let area = if args.given(0) {
        args.operand(0).area()?
    } else {
        Area::cell(args.env.sheet, args.env.pos)
    };
    let (first, count) = if rows {
        (area.first.row, area.rows())
    } else {
        (area.first.col, area.cols())
    };
    if count == 1 {
        return number(f64::from(first) + 1.0);
    }
    args.env.reserve(count, 1)?;
    let values = (0..count).map(|index| Value::Number(f64::from(first + index) + 1.0));
    let values: Vec<_> = values.collect();
    Ok(if rows {
        Grid::column(values).into()
    } else {
        Grid::new(1, count, values, Vec::new()).into()
    })
}

pub(crate) fn row(args: &Args<'_, '_>) -> Eval<Operand> {
    numbers_of(args, true)
}

pub(crate) fn column(args: &Args<'_, '_>) -> Eval<Operand> {
    numbers_of(args, false)
}

fn size(args: &Args<'_, '_>) -> Eval<(u32, u32)> {
    Ok(match args.operand(0) {
        Operand::Grid(grid) => (grid.rows(), grid.cols()),
        Operand::Area(area) => (area.rows(), area.cols()),
        Operand::Value(Value::Error(error)) => return fails(*error),
        Operand::Union(_) => return fails(ExcelError::Ref),
        _ => (1, 1),
    })
}

pub(crate) fn rows(args: &Args<'_, '_>) -> Eval<Operand> {
    number(f64::from(size(args)?.0))
}

pub(crate) fn columns(args: &Args<'_, '_>) -> Eval<Operand> {
    number(f64::from(size(args)?.1))
}

pub(crate) fn areas(args: &Args<'_, '_>) -> Eval<Operand> {
    number(args.operand(0).areas()?.len() as f64)
}

pub(crate) fn address(args: &Args<'_, '_>) -> Eval<Operand> {
    let (row, col) = (args.int(0)?, args.int(1)?);
    let kind = if args.given(2) { args.int(2)? } else { 1 };
    let in_sheet =
        (1..=i64::from(MAX_ROWS)).contains(&row) && (1..=i64::from(MAX_COLS)).contains(&col);
    if !in_sheet || !(1..=4).contains(&kind) {
        return fails(ExcelError::Value);
    }
    let (row_absolute, col_absolute) = (kind < 3, kind % 2 == 1);
    let cell = if args.flag_or(3, true)? {
        let dollar = |absolute| if absolute { "$" } else { "" };
        let letters = column_name(col as u32 - 1);
        format!(
            "{}{letters}{}{row}",
            dollar(col_absolute),
            dollar(row_absolute)
        )
    } else {
        let part = |mark: char, position: i64, absolute: bool| match absolute {
            true => format!("{mark}{position}"),
            false => format!("{mark}[{position}]"),
        };
        part('R', row, row_absolute) + &part('C', col, col_absolute)
    };
    if !args.given(4) {
        return args.env.text(cell);
    }
    let sheet = args.text(4)?;
    let plain = |symbol: char| symbol.is_alphanumeric() || matches!(symbol, '_' | '.');
    let starts_with_digit = sheet.starts_with(|symbol: char| symbol.is_ascii_digit());
    args.env.text(if sheet.is_empty() {
        format!("!{cell}")
    } else if sheet.chars().all(plain) && !starts_with_digit {
        format!("{sheet}!{cell}")
    } else {
        format!("'{}'!{cell}", sheet.replace('\'', "''"))
    })
}

pub(crate) fn transpose(args: &Args<'_, '_>) -> Eval<Operand> {
    let view = args.view(0)?;
    let (rows, cols) = (view.cols(), view.rows());
    let cells = args
        .env
        .collect_cells(rows, cols, |row, col| Ok(view.at(col, row)?.clone()))?;
    Ok(Grid::new(rows, cols, cells, Vec::new()).into())
}

/// `HYPERLINK` shows its second argument, or the address when there is none.
pub(crate) fn hyperlink(args: &Args<'_, '_>) -> Eval<Operand> {
    let shown = usize::from(args.len() > 1);
    Ok(Operand::Value(args.value(shown).clone()))
}

pub(crate) fn formula_text(args: &Args<'_, '_>) -> Eval<Operand> {
    let area = match args.operand(0) {
        Operand::Area(area) => *area,
        _ => return fails(ExcelError::Na),
    };
    let engine = args.env.engine;
    let Some(Slot::Formula(formula)) = engine.book.slot(area.sheet, area.first) else {
        return fails(ExcelError::Na);
    };
    let Some(cell) = engine.formula(*formula) else {
        return fails(ExcelError::Na);
    };
    let definition = &engine.book.definitions[cell.definition as usize];
    if definition.base != cell.pos || cell.spill.is_some() || definition.text.contains("_xl") {
        return Err(CalcRefusal::UnsupportedArgument {
            function: "FORMULATEXT",
        }
        .into());
    }
    let text = definition.text.trim_start_matches('=');
    args.env.text(format!("={text}"))
}
