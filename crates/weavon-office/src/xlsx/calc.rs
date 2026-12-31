use weavon_ast::SortCold as _;

use super::coordinate;

mod eval;

/// Diagnostic code emitted when an `.xlsx` formula cell lacks a cached value
/// or has a stale cached value that could not be trusted or recalculated.
pub const XLSX_FORMULA_UNCACHED_CODE: &str = "W_XLSX_FORMULA_UNCACHED";

pub(super) const MAX_DEPTH: usize = 64;
pub(super) const MAX_STEPS: usize = 100_000;
pub(super) const MAX_ROW: usize = 1_048_576;
pub(super) const MAX_COL: usize = 16_384;

pub(crate) type CellKey = u64;

#[inline]
pub(crate) fn cell_key(sheet: usize, row: usize, col: usize) -> CellKey {
    ((sheet as u64) << 40) | ((row as u64) << 16) | (col as u64)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CalcValue {
    Empty,
    Number(f64),
    Bool(bool),
    Text(String),
    Error(&'static str),
}

impl CalcValue {
    #[cold]
    #[inline(never)]
    pub(crate) fn as_number(&self) -> Result<f64, &'static str> {
        match self {
            CalcValue::Empty => Ok(0.0),
            CalcValue::Number(n) => Ok(*n),
            CalcValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            CalcValue::Text(s) => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or("#VALUE!"),
            CalcValue::Error(e) => Err(e),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn as_bool(&self) -> Result<bool, &'static str> {
        match self {
            CalcValue::Empty => Ok(false),
            CalcValue::Bool(b) => Ok(*b),
            CalcValue::Number(n) => Ok(*n != 0.0),
            CalcValue::Text(s) if s.eq_ignore_ascii_case("TRUE") => Ok(true),
            CalcValue::Text(s) if s.eq_ignore_ascii_case("FALSE") => Ok(false),
            CalcValue::Text(_) => Err("#VALUE!"),
            CalcValue::Error(e) => Err(e),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn as_text(&self) -> Result<String, &'static str> {
        match self {
            CalcValue::Empty => Ok(String::new()),
            CalcValue::Number(n) => Ok(format_calc_number(*n)),
            CalcValue::Bool(true) => Ok("TRUE".to_owned()),
            CalcValue::Bool(false) => Ok("FALSE".to_owned()),
            CalcValue::Text(s) => Ok(s.clone()),
            CalcValue::Error(e) => Err(e),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn matches_cached(&self, cached: &CalcValue) -> bool {
        match (self, cached) {
            (CalcValue::Number(a), CalcValue::Number(b)) => {
                (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
            }
            (CalcValue::Bool(a), CalcValue::Bool(b)) => a == b,
            (CalcValue::Text(a), CalcValue::Text(b)) => a == b,
            (CalcValue::Error(a), CalcValue::Error(b)) => a == b,
            (CalcValue::Empty, CalcValue::Empty) => true,
            (CalcValue::Number(n), CalcValue::Empty) | (CalcValue::Empty, CalcValue::Number(n)) => {
                *n == 0.0
            }
            _ => false,
        }
    }
}

#[cold]
#[inline(never)]
pub(crate) fn format_calc_number(number: f64) -> String {
    if !number.is_finite() {
        return "#NUM!".to_owned();
    }
    crate::edit::markup::number(if number == 0.0 { 0.0 } else { number })
}

pub(crate) fn parse_error_code(lit: &str) -> Option<&'static str> {
    const CODES: [&str; 7] = [
        "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#N/A", "#NUM!", "#NULL!",
    ];
    CODES.into_iter().find(|&c| c == lit)
}

#[cold]
#[inline(never)]
fn push_col_letters(out: &mut String, mut col: usize) {
    let mut letters = [0u8; 4];
    let mut len = 0usize;
    while col > 0 && len < letters.len() {
        letters[len] = b'A' + ((col - 1) % 26) as u8;
        len += 1;
        col = (col - 1) / 26;
    }
    while len > 0 {
        len -= 1;
        out.push(letters[len] as char);
    }
}

#[cold]
#[inline(never)]
pub(crate) fn format_a1(row: usize, col: usize) -> String {
    let mut out = String::with_capacity(10);
    push_col_letters(&mut out, col);
    out.push_str(&weavon_data::usize_str(row));
    out
}

enum EvalState {
    Pending,
    Visiting,
    Done(Option<CalcValue>),
}

pub(crate) struct CalcCell {
    pub(crate) formula: Option<String>,
    pub(crate) unsupported_formula: bool,
    pub(crate) value: CalcValue,
    state: EvalState,
}

impl CalcCell {
    pub(crate) fn new(
        formula: Option<String>,
        unsupported_formula: bool,
        value: CalcValue,
    ) -> Self {
        Self {
            formula,
            unsupported_formula,
            value,
            state: EvalState::Pending,
        }
    }
}

pub(crate) struct CalcBook {
    sheets: Vec<String>,
    pub(super) cells: Vec<(CellKey, CalcCell)>,
    sorted: bool,
    steps: usize,
}

impl CalcBook {
    #[cold]
    #[inline(never)]
    pub(crate) fn new(sheets: Vec<String>) -> Self {
        Self {
            sheets,
            cells: Vec::new(),
            sorted: true,
            steps: 0,
        }
    }

    pub(crate) fn insert(&mut self, sheet: usize, row: usize, col: usize, cell: CalcCell) {
        let key = cell_key(sheet, row, col);
        if self.cells.last().is_some_and(|(last, _)| *last >= key) {
            self.sorted = false;
        }
        self.cells.push((key, cell));
    }

    #[cold]
    #[inline(never)]
    fn ensure_sorted(&mut self) {
        if !self.sorted {
            self.cells.reverse();
            self.cells.sort_cold_by_key(|(key, _)| *key);
            self.cells.dedup_by_key(|(key, _)| *key);
            self.sorted = true;
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn evaluate_cell(
        &mut self,
        sheet: usize,
        row: usize,
        col: usize,
    ) -> Option<CalcValue> {
        self.ensure_sorted();
        let val = self.eval_key(cell_key(sheet, row, col), sheet, 0)?;
        Some(match val {
            CalcValue::Empty => CalcValue::Number(0.0),
            other => other,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn eval_key(
        &mut self,
        key: CellKey,
        sheet: usize,
        depth: usize,
    ) -> Option<CalcValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.steps = self.steps.saturating_add(1);
        if self.steps > MAX_STEPS {
            return None;
        }
        let Ok(idx) = self.cells.binary_search_by_key(&key, |(k, _)| *k) else {
            return Some(CalcValue::Empty);
        };
        let cell = &mut self.cells[idx].1;
        match &cell.state {
            EvalState::Done(val) => return val.clone(),
            EvalState::Visiting => return None,
            EvalState::Pending => {}
        }
        if cell.unsupported_formula {
            cell.state = EvalState::Done(None);
            return None;
        }
        let Some(formula) = cell.formula.clone() else {
            return Some(cell.value.clone());
        };
        cell.state = EvalState::Visiting;
        let result = eval::evaluate_formula(self, sheet, &formula, depth + 1);
        self.cells[idx].1.state = EvalState::Done(result.clone());
        result
    }

    pub(super) fn find_sheet(&self, name: &str) -> Option<usize> {
        self.sheets.iter().position(|s| s == name).or_else(|| {
            self.sheets
                .iter()
                .position(|s| s.eq_ignore_ascii_case(name))
        })
    }
}

#[cold]
#[inline(never)]
pub(crate) fn shift_shared_formula(
    formula: &str,
    row_delta: isize,
    col_delta: isize,
) -> Option<String> {
    if row_delta == 0 && col_delta == 0 {
        return Some(formula.to_owned());
    }
    let bytes = formula.as_bytes();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            out.push_str(formula.get(start..i)?);
            continue;
        }
        if (b == b'$' || b.is_ascii_alphabetic())
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'.')))
        {
            match try_shift_ref(formula, i, row_delta, col_delta) {
                ShiftRef::Shifted(shifted, end) if !matches!(bytes.get(end), Some(b'(' | b'!')) => {
                    out.push_str(&shifted);
                    i = end;
                    continue;
                }
                ShiftRef::OutOfBounds(end) if !matches!(bytes.get(end), Some(b'(' | b'!')) => {
                    return None;
                }
                _ => {}
            }
        }
        let ch = formula.get(i..)?.chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    Some(out)
}

enum ShiftRef {
    NotRef,
    OutOfBounds(usize),
    Shifted(String, usize),
}

#[cold]
#[inline(never)]
fn try_shift_ref(formula: &str, start: usize, row_delta: isize, col_delta: isize) -> ShiftRef {
    let bytes = formula.as_bytes();
    let mut i = start;
    let col_abs = bytes.get(i) == Some(&b'$');
    i += usize::from(col_abs);
    let col_start = i;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    let col_len = i - col_start;
    if col_len == 0 || col_len > 3 {
        return ShiftRef::NotRef;
    }
    let row_abs = bytes.get(i) == Some(&b'$');
    i += usize::from(row_abs);
    let row_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == row_start
        || bytes
            .get(i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return ShiftRef::NotRef;
    }
    let (Some(col_str), Some(row_str)) = (
        formula.get(col_start..col_start + col_len),
        formula.get(row_start..i),
    ) else {
        return ShiftRef::NotRef;
    };
    let Some((row, col)) = coordinate(&weavon_data::concat2(col_str, row_str)) else {
        return ShiftRef::NotRef;
    };
    if col > MAX_COL || row > MAX_ROW {
        return ShiftRef::NotRef;
    }
    let shift_axis = |val: usize, abs: bool, delta: isize, max: usize| {
        if abs {
            return Some(val);
        }
        let shifted = val as isize + delta;
        (1..=max as isize)
            .contains(&shifted)
            .then_some(shifted as usize)
    };
    let (Some(new_col), Some(new_row)) = (
        shift_axis(col, col_abs, col_delta, MAX_COL),
        shift_axis(row, row_abs, row_delta, MAX_ROW),
    ) else {
        return ShiftRef::OutOfBounds(i);
    };
    let mut out = String::new();
    if col_abs {
        out.push('$');
    }
    push_col_letters(&mut out, new_col);
    if row_abs {
        out.push('$');
    }
    out.push_str(&weavon_data::usize_str(new_row));
    ShiftRef::Shifted(out, i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book_with(cells: &[(usize, usize, usize, Option<&str>, CalcValue)]) -> CalcBook {
        let mut book = CalcBook::new(vec!["Sheet1".into(), "Q1 Sales".into()]);
        for &(sheet, row, col, formula, ref value) in cells {
            book.insert(
                sheet,
                row,
                col,
                CalcCell::new(formula.map(str::to_owned), false, value.clone()),
            );
        }
        book
    }

    #[test]
    fn evaluates_common_functions_chains_and_cross_sheet_refs() {
        let mut book = book_with(&[
            (0, 1, 1, None, CalcValue::Number(10.0)),
            (0, 2, 1, None, CalcValue::Number(20.0)),
            (0, 3, 1, None, CalcValue::Number(30.0)),
            (0, 4, 1, None, CalcValue::Text("note".into())),
            (0, 1, 2, Some("SUM(A1:A3)"), CalcValue::Empty),
            (0, 2, 2, Some("AVERAGE(A1:A3)"), CalcValue::Empty),
            (0, 3, 2, Some("MIN(A1:A3)+MAX(A1:A3)"), CalcValue::Empty),
            (0, 4, 2, Some("COUNT(A1:A4)"), CalcValue::Empty),
            (0, 5, 2, Some("COUNTA(A1:A4)"), CalcValue::Empty),
            (0, 6, 2, Some("IF(B1>50, B1*2, 1/0)"), CalcValue::Empty),
            (0, 7, 2, Some("IFERROR(1/0, 99)"), CalcValue::Empty),
            (0, 8, 2, Some("ROUND(10/3, 2)"), CalcValue::Empty),
            (1, 1, 1, Some("Sheet1!B1+5"), CalcValue::Empty),
            (0, 9, 2, Some("'Q1 Sales'!$A$1*2"), CalcValue::Empty),
        ]);
        assert_eq!(book.evaluate_cell(0, 1, 2), Some(CalcValue::Number(60.0)));
        assert_eq!(book.evaluate_cell(0, 2, 2), Some(CalcValue::Number(20.0)));
        assert_eq!(book.evaluate_cell(0, 3, 2), Some(CalcValue::Number(40.0)));
        assert_eq!(book.evaluate_cell(0, 4, 2), Some(CalcValue::Number(3.0)));
        assert_eq!(book.evaluate_cell(0, 5, 2), Some(CalcValue::Number(4.0)));
        assert_eq!(book.evaluate_cell(0, 6, 2), Some(CalcValue::Number(120.0)));
        assert_eq!(book.evaluate_cell(0, 7, 2), Some(CalcValue::Number(99.0)));
        assert_eq!(book.evaluate_cell(0, 8, 2), Some(CalcValue::Number(3.33)));
        assert_eq!(book.evaluate_cell(1, 1, 1), Some(CalcValue::Number(65.0)));
        assert_eq!(book.evaluate_cell(0, 9, 2), Some(CalcValue::Number(130.0)));
    }

    #[test]
    fn cycles_and_unknown_functions_return_none() {
        let mut book = book_with(&[
            (0, 1, 1, Some("A2+1"), CalcValue::Empty),
            (0, 2, 1, Some("A1+1"), CalcValue::Empty),
            (0, 3, 1, Some("VLOOKUP(1,A1:B2,2,FALSE)"), CalcValue::Empty),
        ]);
        assert_eq!(book.evaluate_cell(0, 1, 1), None);
        assert_eq!(book.evaluate_cell(0, 3, 1), None);
    }

    #[test]
    fn shift_shared_formula_respects_anchors_and_strings() {
        assert_eq!(
            shift_shared_formula("B2*$C$1+\"B2\"+SUM(A1:A2)", 2, 1),
            Some("C4*$C$1+\"B2\"+SUM(B3:B4)".to_owned())
        );
        assert_eq!(shift_shared_formula("A1+1", -1, 0), None);
    }
}
