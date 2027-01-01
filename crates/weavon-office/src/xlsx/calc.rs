use std::cmp::Ordering;

use weavon_ast::SortCold as _;
use weavon_core::Diagnostic;

mod eval;

/// Diagnostic code emitted when an `.xlsx` formula cell lacks a cached value
/// or has a stale cached value that could not be trusted or recalculated.
pub const XLSX_FORMULA_UNCACHED_CODE: &str = "W_XLSX_FORMULA_UNCACHED";

pub(super) const MAX_DEPTH: usize = 64;
pub(super) const MAX_STEPS: usize = 100_000;
pub(super) const MAX_ROW: usize = 1_048_576;
pub(super) const MAX_COL: usize = 16_384;

use crate::texts::{list_find, list_pos_ci};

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

#[inline]
pub(super) fn norm_zero(number: f64) -> f64 {
    if number == 0.0 { 0.0 } else { number }
}

fn normalize_formula_value(val: CalcValue) -> CalcValue {
    match val {
        CalcValue::Empty => CalcValue::Number(0.0),
        CalcValue::Number(n) => CalcValue::Number(norm_zero(n)),
        other => other,
    }
}

#[cold]
#[inline(never)]
pub(crate) fn format_calc_number(number: f64) -> String {
    if !number.is_finite() {
        return "#NUM!".to_owned();
    }
    crate::edit::markup::number(norm_zero(number))
}

#[cold]
#[inline(never)]
pub(crate) fn uncached_warning(
    sheet: &str,
    coord: &str,
    formula: &str,
    detail: &str,
) -> Diagnostic {
    let message = if formula.is_empty() {
        weavon_data::concat_slices(&["Worksheet '", sheet, "' cell ", coord, " ", detail])
    } else {
        weavon_data::concat_slices(&[
            "Worksheet '",
            sheet,
            "' cell ",
            coord,
            " formula '=",
            formula,
            "' ",
            detail,
        ])
    };
    Diagnostic::warning(XLSX_FORMULA_UNCACHED_CODE, message)
}

pub(crate) fn parse_error_code(lit: &str) -> Option<&'static str> {
    list_find(xml!("#DIV/0!|#VALUE!|#REF!|#NAME?|#N/A|#NUM!|#NULL!"), lit)
}

fn push_col_letters(out: &mut String, mut col: usize) {
    let mut letters = [0u8; 4];
    let mut len = 0usize;
    while col > 0 {
        if let Some(slot) = letters.get_mut(len) {
            *slot = b'A' + ((col - 1) % 26) as u8;
            len += 1;
        }
        col = (col - 1) / 26;
    }
    for &b in letters.get(..len).unwrap_or_default().iter().rev() {
        out.push(b as char);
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
    pub(super) sheets: Vec<String>,
    pub(super) cells: Vec<(CellKey, CalcCell)>,
    pub(super) unavailable: Vec<DepRect>,
    sorted: bool,
    steps: usize,
}

impl CalcBook {
    pub(crate) fn new(sheets: Vec<String>) -> Self {
        Self {
            sheets,
            cells: Vec::new(),
            unavailable: Vec::new(),
            sorted: true,
            steps: 0,
        }
    }

    pub(crate) fn add_unavailable_range(&mut self, rect: DepRect) {
        self.unavailable.push(rect);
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
    pub(crate) fn evaluate_cell(
        &mut self,
        sheet: usize,
        row: usize,
        col: usize,
    ) -> Option<CalcValue> {
        if !self.sorted {
            self.cells.reverse();
            self.cells.sort_cold_by_key(|(key, _)| *key);
            self.cells.dedup_by_key(|(key, _)| *key);
            self.sorted = true;
        }
        self.eval_key(cell_key(sheet, row, col), sheet, 0)
            .map(normalize_formula_value)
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
        if self.unavailable.iter().any(|r| r.contains_key(key)) {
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
        let result =
            eval::evaluate_formula(self, sheet, &formula, depth + 1).map(normalize_formula_value);
        self.cells[idx].1.state = EvalState::Done(result.clone());
        result
    }
}

pub(super) fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.')
}

pub(super) fn scan_ident_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && is_ident_cont(bytes[i]) {
        i += 1;
    }
    i
}

#[cold]
#[inline(never)]
pub(super) fn scan_quoted(src: &[u8], start: usize, quote: u8) -> Option<(String, usize)> {
    let mut i = start + 1;
    let mut out = String::new();
    while i < src.len() {
        if src[i] == quote {
            i += 1;
            if src.get(i) == Some(&quote) {
                out.push(quote as char);
                i += 1;
                continue;
            }
            return Some((out, i));
        }
        let ch = std::str::from_utf8(src.get(i..)?).ok()?.chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

#[cold]
#[inline(never)]
pub(super) fn scan_quoted_end(bytes: &[u8], start: usize, quote: u8) -> Option<usize> {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            i += 1;
            if bytes.get(i) == Some(&quote) {
                i += 1;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

pub(super) fn scan_error_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'/' | b'_')) {
        i += 1;
    }
    i + usize::from(matches!(bytes.get(i), Some(b'!' | b'?')))
}

#[cold]
#[inline(never)]
pub(super) fn scan_number_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let saved = i;
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let digits = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits {
            i = saved;
        }
    }
    i
}

#[cold]
#[inline(never)]
pub(super) fn scan_sheet_prefix(
    src: &[u8],
    start: usize,
    allow_3d: bool,
) -> Option<(String, usize)> {
    if src.get(start) == Some(&b'\'') {
        let (name, end) = scan_quoted(src, start, b'\'')?;
        if src.get(end) != Some(&b'!') || (!allow_3d && name.contains(['[', ':'])) {
            return None;
        }
        return Some((name, end + 1));
    }
    if src.get(start) == Some(&b'$') {
        return None;
    }
    let mut bang = scan_ident_end(src, start);
    if allow_3d && src.get(bang) == Some(&b':') {
        let end2 = scan_ident_end(src, bang + 1);
        if end2 > bang + 1 && src.get(end2) == Some(&b'!') {
            bang = end2;
        }
    }
    if bang > start && src.get(bang) == Some(&b'!') {
        let name = std::str::from_utf8(src.get(start..bang)?).ok()?.to_owned();
        return Some((name, bang + 1));
    }
    None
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
            let end = scan_quoted_end(bytes, i, b).unwrap_or(bytes.len());
            out.push_str(formula.get(i..end)?);
            i = end;
            continue;
        }
        if (b == b'$' || b.is_ascii_alphabetic())
            && (i == 0 || !is_ident_cont(bytes[i - 1]))
            && let Some((row, col, col_abs, row_abs, len)) = parse_a1_bytes(&bytes[i..])
            && !matches!(bytes.get(i + len), Some(b'(' | b'!'))
        {
            let shift = |val: usize, abs: bool, delta: isize, max: usize| {
                if abs {
                    Some(val)
                } else {
                    let s = val as isize + delta;
                    (1..=max as isize).contains(&s).then_some(s as usize)
                }
            };
            let new_col = shift(col, col_abs, col_delta, MAX_COL)?;
            let new_row = shift(row, row_abs, row_delta, MAX_ROW)?;
            if col_abs {
                out.push('$');
            }
            push_col_letters(&mut out, new_col);
            if row_abs {
                out.push('$');
            }
            out.push_str(&weavon_data::usize_str(new_row));
            i += len;
            continue;
        }
        let ch = formula.get(i..)?.chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    Some(out)
}

fn parse_col_part(src: &[u8]) -> Option<(usize, bool, usize)> {
    let col_abs = src.first() == Some(&b'$');
    let mut i = usize::from(col_abs);
    let start = i;
    let mut col = 0usize;
    while i < src.len() && src[i].is_ascii_alphabetic() {
        col = col * 26 + usize::from(src[i].to_ascii_uppercase() - b'A' + 1);
        i += 1;
    }
    let len = i - start;
    (len > 0 && len <= 3 && col <= MAX_COL).then_some((col, col_abs, i))
}

fn parse_row_part(src: &[u8]) -> Option<(usize, bool, usize)> {
    let row_abs = src.first() == Some(&b'$');
    let mut i = usize::from(row_abs);
    let start = i;
    let mut row = 0usize;
    while i < src.len() && src[i].is_ascii_digit() {
        row = row
            .checked_mul(10)?
            .checked_add(usize::from(src[i] - b'0'))?;
        i += 1;
    }
    (i > start && row > 0 && row <= MAX_ROW && !src.get(i).copied().is_some_and(is_ident_cont))
        .then_some((row, row_abs, i))
}

pub(super) fn parse_a1_bytes(src: &[u8]) -> Option<(usize, usize, bool, bool, usize)> {
    let (col, col_abs, col_end) = parse_col_part(src)?;
    let (row, row_abs, row_len) = parse_row_part(&src[col_end..])?;
    Some((row, col, col_abs, row_abs, col_end + row_len))
}

fn parse_col_only(src: &[u8]) -> Option<(usize, usize)> {
    let (col, _, end) = parse_col_part(src)?;
    (!src.get(end).copied().is_some_and(is_ident_cont)).then_some((col, end))
}

#[cold]
#[inline(never)]
fn parse_range_tail(src: &[u8]) -> Option<(usize, usize, usize, usize, usize)> {
    let bad_after = |idx: usize| matches!(src.get(idx), Some(b'(' | b'!' | b'['));
    if let Some((r1, c1, _, _, end1)) = parse_a1_bytes(src) {
        if bad_after(end1) {
            return None;
        }
        if src.get(end1) == Some(&b':')
            && let Some((r2, c2, _, _, end2)) = parse_a1_bytes(&src[end1 + 1..])
            && !bad_after(end1 + 1 + end2)
        {
            return Some((
                r1.min(r2),
                c1.min(c2),
                r1.max(r2),
                c1.max(c2),
                end1 + 1 + end2,
            ));
        }
        return Some((r1, c1, r1, c1, end1));
    }
    if let Some((c1, end1)) = parse_col_only(src)
        && src.get(end1) == Some(&b':')
        && let Some((c2, end2)) = parse_col_only(&src[end1 + 1..])
        && !bad_after(end1 + 1 + end2)
    {
        return Some((1, c1.min(c2), MAX_ROW, c1.max(c2), end1 + 1 + end2));
    }
    if let Some((r1, _, end1)) = parse_row_part(src)
        && src.get(end1) == Some(&b':')
        && let Some((r2, _, end2)) = parse_row_part(&src[end1 + 1..])
        && !bad_after(end1 + 1 + end2)
    {
        return Some((r1.min(r2), 1, r1.max(r2), MAX_COL, end1 + 1 + end2));
    }
    None
}

pub(crate) struct DefinedNameDef {
    pub(crate) name: String,
    pub(crate) local_sheet_id: Option<usize>,
    pub(crate) target: String,
}

#[cold]
#[inline(never)]
pub(crate) fn expand_defined_names(
    formula: &str,
    sheet_idx: usize,
    sheet_names: &[String],
    defs: &[DefinedNameDef],
    collect_bindings: bool,
) -> (Vec<DepRect>, bool, Vec<(String, String)>) {
    let scanned = scan_formula_refs(formula, sheet_idx, sheet_names);
    let mut rects = scanned.rects;
    let mut opaque = scanned.opaque;
    let mut bindings: Vec<(String, String)> = Vec::new();
    if defs.is_empty() || scanned.names.is_empty() {
        return (rects, opaque, bindings);
    }
    let mut seen: Vec<String> = Vec::new();
    let mut queue = scanned.names;
    let mut depth = 0usize;
    while !queue.is_empty() && depth < 8 {
        depth += 1;
        for ident in std::mem::take(&mut queue) {
            if seen.iter().any(|s| s.eq_ignore_ascii_case(&ident)) {
                continue;
            }
            seen.push(ident.clone());
            let found = defs
                .iter()
                .find(|d| {
                    d.local_sheet_id == Some(sheet_idx) && d.name.eq_ignore_ascii_case(&ident)
                })
                .or_else(|| {
                    defs.iter()
                        .find(|d| d.local_sheet_id.is_none() && d.name.eq_ignore_ascii_case(&ident))
                });
            if let Some(def) = found {
                if collect_bindings {
                    bindings.push((def.name.clone(), def.target.clone()));
                }
                let sub = scan_formula_refs(&def.target, sheet_idx, sheet_names);
                if !collect_bindings {
                    rects.extend(sub.rects);
                    opaque |= sub.opaque;
                }
                for nested in sub.names {
                    if !seen.iter().any(|s| s.eq_ignore_ascii_case(&nested)) {
                        queue.push(nested);
                    }
                }
            }
        }
    }
    if collect_bindings {
        bindings.sort_cold_by(|a, b| cmp_ascii_ci(&a.0, &b.0));
    }
    (rects, opaque, bindings)
}

pub(super) fn cmp_ascii_ci_fold(a: &str, b: &str) -> Ordering {
    for (x, y) in a.bytes().zip(b.bytes()) {
        let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

pub(crate) fn cmp_ascii_ci(a: &str, b: &str) -> Ordering {
    cmp_ascii_ci_fold(a, b).then_with(|| a.cmp(b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DepRect {
    pub(crate) sheet: usize,
    pub(crate) r1: usize,
    pub(crate) c1: usize,
    pub(crate) r2: usize,
    pub(crate) c2: usize,
}

impl DepRect {
    pub(crate) fn new(sheet: usize, r1: usize, c1: usize, r2: usize, c2: usize) -> Self {
        Self {
            sheet,
            r1,
            c1,
            r2,
            c2,
        }
    }

    pub(crate) fn cell(sheet: usize, row: usize, col: usize) -> Self {
        Self::new(sheet, row, col, row, col)
    }

    pub(crate) fn contains_key(self, key: CellKey) -> bool {
        let sheet = (key >> 40) as usize;
        let row = ((key >> 16) & 0xFF_FFFF) as usize;
        let col = (key & 0xFFFF) as usize;
        self.sheet == sheet
            && (self.r1..=self.r2).contains(&row)
            && (self.c1..=self.c2).contains(&col)
    }

    pub(crate) fn overlaps(self, other: DepRect) -> bool {
        self.sheet == other.sheet
            && self.r1 <= other.r2
            && other.r1 <= self.r2
            && self.c1 <= other.c2
            && other.c1 <= self.c2
    }
}

#[derive(Default)]
pub(crate) struct FormulaRefs {
    pub(crate) rects: Vec<DepRect>,
    pub(crate) names: Vec<String>,
    pub(crate) opaque: bool,
}

pub(super) fn find_sheet_idx(sheets: &[String], name: &str) -> Option<usize> {
    sheets
        .iter()
        .position(|s| s == name)
        .or_else(|| sheets.iter().position(|s| s.eq_ignore_ascii_case(name)))
}

fn is_volatile_or_dynamic_fn(name: &str) -> bool {
    let base = if name.len() > 6 && name.as_bytes()[..6].eq_ignore_ascii_case(b"_XLFN.") {
        &name[6..]
    } else {
        name
    };
    list_pos_ci(
        xml!("INDIRECT|OFFSET|NOW|TODAY|RAND|RANDBETWEEN|RANDARRAY|INFO|CELL"),
        base,
    )
    .is_some()
}

#[cold]
#[inline(never)]
fn push_sheet_rects(spec: &str, tail: &[u8], sheets: &[String], out: &mut Vec<DepRect>) -> usize {
    let Some((r1, c1, r2, c2, len)) = parse_range_tail(tail) else {
        return 0;
    };
    if !spec.contains('[') {
        let span = match spec.split_once(':') {
            Some((a, b)) => find_sheet_idx(sheets, a)
                .zip(find_sheet_idx(sheets, b))
                .map(|(ia, ib)| (ia.min(ib), ia.max(ib))),
            None => find_sheet_idx(sheets, spec).map(|idx| (idx, idx)),
        };
        if let Some((s1, s2)) = span {
            for sheet in s1..=s2 {
                out.push(DepRect::new(sheet, r1, c1, r2, c2));
            }
        }
    }
    len
}

#[cold]
#[inline(never)]
pub(crate) fn scan_formula_refs(
    formula: &str,
    current_sheet: usize,
    sheets: &[String],
) -> FormulaRefs {
    let bytes = formula.as_bytes();
    let mut out = FormulaRefs::default();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'"' {
            i = scan_quoted_end(bytes, i, b'"').unwrap_or(bytes.len());
            continue;
        }
        if b == b'#' {
            i = scan_error_end(bytes, i);
            continue;
        }
        if b == b'\'' || b.is_ascii_alphabetic() || b == b'_' {
            if let Some((spec, next)) = scan_sheet_prefix(bytes, i, true) {
                i = next + push_sheet_rects(&spec, &bytes[next..], sheets, &mut out.rects);
                continue;
            }
            if b == b'\'' {
                i = scan_quoted_end(bytes, i, b'\'').unwrap_or(bytes.len());
                continue;
            }
        }
        if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            if b.is_ascii_digit()
                && (i == 0 || !is_ident_cont(bytes[i - 1]))
                && let Some((r1, c1, r2, c2, len)) = parse_range_tail(&bytes[i..])
            {
                out.rects.push(DepRect::new(current_sheet, r1, c1, r2, c2));
                i += len;
                continue;
            }
            i = scan_number_end(bytes, i);
            continue;
        }
        if b == b'$' || b.is_ascii_alphabetic() || b == b'_' {
            if let Some((r1, c1, r2, c2, len)) = parse_range_tail(&bytes[i..]) {
                out.rects.push(DepRect::new(current_sheet, r1, c1, r2, c2));
                i += len;
                continue;
            }
            if b == b'$' {
                i += 1;
                continue;
            }
            let start = i;
            i = scan_ident_end(bytes, i);
            let ident = formula.get(start..i).unwrap_or_default();
            let mut look = i;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            match bytes.get(look) {
                Some(b'(') => out.opaque |= is_volatile_or_dynamic_fn(ident),
                Some(b'[') => out.opaque = true,
                _ if !ident.eq_ignore_ascii_case("TRUE")
                    && !ident.eq_ignore_ascii_case("FALSE")
                    && !out.names.iter().any(|n| n.eq_ignore_ascii_case(ident)) =>
                {
                    out.names.push(ident.to_owned());
                }
                _ => {}
            }
            continue;
        }
        i += 1;
    }
    out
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

    #[test]
    fn formula_returning_empty_cell_normalizes_to_zero_for_aggregates() {
        let mut book = book_with(&[
            (0, 1, 1, None, CalcValue::Number(10.0)),
            (0, 1, 2, Some("Z1"), CalcValue::Empty),
            (0, 1, 3, Some("COUNT(A1:B1)"), CalcValue::Empty),
            (0, 1, 4, Some("AVERAGE(A1:B1)"), CalcValue::Empty),
            (0, 1, 5, Some("COUNTA(A1:B1)"), CalcValue::Empty),
            (0, 1, 6, Some("ISBLANK(Z1)"), CalcValue::Empty),
            (0, 1, 7, Some("ISBLANK(B1)"), CalcValue::Empty),
            (0, 1, 8, Some("COUNT(A1,Z1)"), CalcValue::Empty),
        ]);
        assert_eq!(book.evaluate_cell(0, 1, 2), Some(CalcValue::Number(0.0)));
        assert_eq!(book.evaluate_cell(0, 1, 3), Some(CalcValue::Number(2.0)));
        assert_eq!(book.evaluate_cell(0, 1, 4), Some(CalcValue::Number(5.0)));
        assert_eq!(book.evaluate_cell(0, 1, 5), Some(CalcValue::Number(2.0)));
        assert_eq!(book.evaluate_cell(0, 1, 6), Some(CalcValue::Bool(true)));
        assert_eq!(book.evaluate_cell(0, 1, 7), Some(CalcValue::Bool(false)));
        assert_eq!(book.evaluate_cell(0, 1, 8), Some(CalcValue::Number(1.0)));
    }

    #[test]
    fn signed_zero_compares_equal_to_positive_zero() {
        let mut book = book_with(&[
            (0, 1, 1, None, CalcValue::Number(10.0)),
            (0, 1, 2, Some("IF(A1*0=0,1,0)"), CalcValue::Empty),
            (0, 1, 3, Some("IF(-A1*0=0,1,0)"), CalcValue::Empty),
            (0, 1, 4, Some("IF(-A1*0=Z1,1,0)"), CalcValue::Empty),
            (0, 1, 5, Some("-A1*0"), CalcValue::Empty),
        ]);
        assert_eq!(book.evaluate_cell(0, 1, 2), Some(CalcValue::Number(1.0)));
        assert_eq!(book.evaluate_cell(0, 1, 3), Some(CalcValue::Number(1.0)));
        assert_eq!(book.evaluate_cell(0, 1, 4), Some(CalcValue::Number(1.0)));
        let neg_zero = book.evaluate_cell(0, 1, 5).unwrap();
        assert_eq!(neg_zero, CalcValue::Number(0.0));
        if let CalcValue::Number(n) = neg_zero {
            assert!(!n.is_sign_negative(), "expected normalized +0.0, got {n:?}");
        }
    }
}
