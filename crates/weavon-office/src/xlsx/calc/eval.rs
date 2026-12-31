use super::super::coordinate;
use super::{CalcBook, CalcValue, MAX_COL, MAX_ROW, MAX_STEPS, cell_key, parse_error_code};

enum Arg {
    Value(CalcValue),
    Range {
        sheet: usize,
        r1: usize,
        c1: usize,
        r2: usize,
        c2: usize,
    },
}

pub(super) fn evaluate_formula(
    book: &mut CalcBook,
    sheet: usize,
    formula: &str,
    depth: usize,
) -> Option<CalcValue> {
    let mut eval = Evaluator {
        book,
        sheet,
        src: formula.as_bytes(),
        pos: 0,
        depth,
    };
    eval.evaluate_root()
}

struct Evaluator<'a> {
    book: &'a mut CalcBook,
    sheet: usize,
    src: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Evaluator<'_> {
    #[cold]
    #[inline(never)]
    fn evaluate_root(&mut self) -> Option<CalcValue> {
        self.skip_ws();
        if self.peek() == Some(b'=') {
            self.pos += 1;
        }
        let val = self.parse_cmp()?;
        self.skip_ws();
        (self.pos == self.src.len()).then_some(val)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    #[cold]
    #[inline(never)]
    fn parse_cmp(&mut self) -> Option<CalcValue> {
        let mut left = self.parse_concat()?;
        loop {
            self.skip_ws();
            let op = match self.src.get(self.pos..) {
                Some([b'<', b'>', ..]) => {
                    self.pos += 2;
                    0u8
                }
                Some([b'<', b'=', ..]) => {
                    self.pos += 2;
                    1u8
                }
                Some([b'>', b'=', ..]) => {
                    self.pos += 2;
                    2u8
                }
                Some([b'=', ..]) => {
                    self.pos += 1;
                    3u8
                }
                Some([b'<', ..]) => {
                    self.pos += 1;
                    4u8
                }
                Some([b'>', ..]) => {
                    self.pos += 1;
                    5u8
                }
                _ => break,
            };
            let right = self.parse_concat()?;
            left = eval_cmp(left, right, op);
        }
        Some(left)
    }

    #[cold]
    #[inline(never)]
    fn parse_concat(&mut self) -> Option<CalcValue> {
        let mut left = self.parse_add()?;
        loop {
            self.skip_ws();
            if self.peek() != Some(b'&') {
                break;
            }
            self.pos += 1;
            let right = self.parse_add()?;
            left = match (left.as_text(), right.as_text()) {
                (Ok(mut a), Ok(b)) => {
                    a.push_str(&b);
                    CalcValue::Text(a)
                }
                (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
            };
        }
        Some(left)
    }

    #[cold]
    #[inline(never)]
    fn parse_add(&mut self) -> Option<CalcValue> {
        let mut left = self.parse_mul()?;
        loop {
            self.skip_ws();
            let Some(op @ (b'+' | b'-')) = self.peek() else {
                break;
            };
            self.pos += 1;
            let right = self.parse_mul()?;
            left = eval_arith(left, right, op)?;
        }
        Some(left)
    }

    #[cold]
    #[inline(never)]
    fn parse_mul(&mut self) -> Option<CalcValue> {
        let mut left = self.parse_pow()?;
        loop {
            self.skip_ws();
            let Some(op @ (b'*' | b'/')) = self.peek() else {
                break;
            };
            self.pos += 1;
            let right = self.parse_pow()?;
            left = eval_arith(left, right, op)?;
        }
        Some(left)
    }

    #[cold]
    #[inline(never)]
    fn parse_pow(&mut self) -> Option<CalcValue> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            if self.peek() != Some(b'^') {
                break;
            }
            self.pos += 1;
            let right = self.parse_unary()?;
            left = eval_arith(left, right, b'^')?;
        }
        Some(left)
    }

    #[cold]
    #[inline(never)]
    fn parse_unary(&mut self) -> Option<CalcValue> {
        self.skip_ws();
        let mut out = match self.peek() {
            Some(op @ (b'+' | b'-')) => {
                self.pos += 1;
                match self.parse_unary()?.as_number() {
                    Ok(n) => CalcValue::Number(if op == b'-' { -n } else { n }),
                    Err(e) => CalcValue::Error(e),
                }
            }
            _ => self.parse_primary()?,
        };
        loop {
            self.skip_ws();
            if self.peek() != Some(b'%') {
                break;
            }
            self.pos += 1;
            out = match out.as_number() {
                Ok(n) => CalcValue::Number(n / 100.0),
                Err(e) => CalcValue::Error(e),
            };
        }
        Some(out)
    }

    #[cold]
    #[inline(never)]
    fn parse_primary(&mut self) -> Option<CalcValue> {
        self.skip_ws();
        let b = self.peek()?;
        if b == b'(' {
            self.pos += 1;
            let val = self.parse_cmp()?;
            self.skip_ws();
            if self.peek() != Some(b')') {
                return None;
            }
            self.pos += 1;
            return Some(val);
        }
        if b == b'"' {
            return self.parse_quoted(b'"').map(CalcValue::Text);
        }
        if b == b'#' {
            return self.parse_error_literal();
        }
        if b.is_ascii_digit() || b == b'.' {
            return self.parse_number().map(CalcValue::Number);
        }
        if b == b'\'' {
            let arg = self.parse_ref_or_range()?;
            return self.arg_to_scalar(&arg);
        }
        if b == b'$' || b.is_ascii_alphabetic() || b == b'_' {
            let saved = self.pos;
            if let Some(arg) = self.parse_ref_or_range() {
                return self.arg_to_scalar(&arg);
            }
            self.pos = saved;
            let start = self.pos;
            while self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_alphanumeric()
                    || matches!(self.src[self.pos], b'_' | b'.'))
            {
                self.pos += 1;
            }
            if self.pos == start {
                return None;
            }
            let ident = std::str::from_utf8(self.src.get(start..self.pos)?)
                .ok()?
                .to_owned();
            self.skip_ws();
            if self.peek() == Some(b'(') {
                return self.parse_call(&ident);
            }
            if ident.eq_ignore_ascii_case("TRUE") {
                return Some(CalcValue::Bool(true));
            }
            if ident.eq_ignore_ascii_case("FALSE") {
                return Some(CalcValue::Bool(false));
            }
        }
        None
    }

    fn arg_to_scalar(&mut self, arg: &Arg) -> Option<CalcValue> {
        match *arg {
            Arg::Value(ref v) => Some(v.clone()),
            Arg::Range {
                sheet,
                r1,
                c1,
                r2,
                c2,
            } if r1 == r2 && c1 == c2 => {
                self.book
                    .eval_key(cell_key(sheet, r1, c1), sheet, self.depth)
            }
            Arg::Range { .. } => None,
        }
    }

    #[cold]
    #[inline(never)]
    fn parse_quoted(&mut self, quote: u8) -> Option<String> {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.src.len() {
            if self.src[self.pos] == quote {
                self.pos += 1;
                if self.peek() == Some(quote) {
                    out.push(quote as char);
                    self.pos += 1;
                    continue;
                }
                return Some(out);
            }
            let ch = std::str::from_utf8(self.src.get(self.pos..)?)
                .ok()?
                .chars()
                .next()?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        None
    }

    #[cold]
    #[inline(never)]
    fn parse_error_literal(&mut self) -> Option<CalcValue> {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.src.len()
            && (self.src[self.pos].is_ascii_alphanumeric()
                || matches!(self.src[self.pos], b'/' | b'_'))
        {
            self.pos += 1;
        }
        if matches!(self.peek(), Some(b'!' | b'?')) {
            self.pos += 1;
        }
        parse_error_code(std::str::from_utf8(self.src.get(start..self.pos)?).ok()?)
            .map(CalcValue::Error)
    }

    #[cold]
    #[inline(never)]
    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let exp_pos = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let digits = self.pos;
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == digits {
                self.pos = exp_pos;
            }
        }
        std::str::from_utf8(self.src.get(start..self.pos)?)
            .ok()?
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
    }

    #[cold]
    #[inline(never)]
    fn parse_ref_or_range(&mut self) -> Option<Arg> {
        self.skip_ws();
        let saved = self.pos;
        let sheet_name = if self.peek() == Some(b'\'') {
            let name = self.parse_quoted(b'\'')?;
            if self.peek() != Some(b'!') || name.contains(['[', ':']) {
                self.pos = saved;
                return None;
            }
            self.pos += 1;
            Some(name)
        } else {
            let mut end = self.pos;
            while end < self.src.len()
                && (self.src[end].is_ascii_alphanumeric() || matches!(self.src[end], b'_' | b'.'))
            {
                end += 1;
            }
            if self.src.get(end) == Some(&b'!') && end > self.pos {
                let name = std::str::from_utf8(self.src.get(self.pos..end)?)
                    .ok()?
                    .to_owned();
                self.pos = end + 1;
                Some(name)
            } else {
                None
            }
        };
        let Some((r1, c1)) = self.parse_cell_coord() else {
            self.pos = saved;
            return None;
        };
        if self.peek() == Some(b'(') {
            self.pos = saved;
            return None;
        }
        let (r2, c2) = if self.peek() == Some(b':') {
            self.pos += 1;
            let Some((r2, c2)) = self.parse_cell_coord() else {
                self.pos = saved;
                return None;
            };
            (r2, c2)
        } else {
            (r1, c1)
        };
        let sheet = match sheet_name {
            Some(name) => match self.book.find_sheet(&name) {
                Some(idx) => idx,
                None => return Some(Arg::Value(CalcValue::Error("#REF!"))),
            },
            None => self.sheet,
        };
        Some(Arg::Range {
            sheet,
            r1: r1.min(r2),
            c1: c1.min(c2),
            r2: r1.max(r2),
            c2: c1.max(c2),
        })
    }

    #[cold]
    #[inline(never)]
    fn parse_cell_coord(&mut self) -> Option<(usize, usize)> {
        let saved = self.pos;
        if self.peek() == Some(b'$') {
            self.pos += 1;
        }
        let col_start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_alphabetic() {
            self.pos += 1;
        }
        let col_len = self.pos - col_start;
        if col_len == 0 || col_len > 3 {
            self.pos = saved;
            return None;
        }
        if self.peek() == Some(b'$') {
            self.pos += 1;
        }
        let row_start = self.pos;
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == row_start
            || self
                .peek()
                .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        {
            self.pos = saved;
            return None;
        }
        let col_str = std::str::from_utf8(self.src.get(col_start..col_start + col_len)?).ok()?;
        let row_str = std::str::from_utf8(self.src.get(row_start..self.pos)?).ok()?;
        let (row, col) = coordinate(&weavon_data::concat2(col_str, row_str))?;
        if row > MAX_ROW || col > MAX_COL {
            self.pos = saved;
            return None;
        }
        Some((row, col))
    }

    fn skip_arg_expr(&mut self) -> Option<()> {
        let mut depth = 0usize;
        while self.pos < self.src.len() {
            match self.src[self.pos] {
                q @ (b'"' | b'\'') => {
                    let _ = self.parse_quoted(q)?;
                }
                b'(' => {
                    depth += 1;
                    self.pos += 1;
                }
                b')' => {
                    if depth == 0 {
                        return Some(());
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                b',' if depth == 0 => return Some(()),
                _ => self.pos += 1,
            }
        }
        None
    }

    #[cold]
    #[inline(never)]
    fn parse_call(&mut self, raw_name: &str) -> Option<CalcValue> {
        self.pos += 1;
        let upper = raw_name.to_ascii_uppercase();
        let name = upper.strip_prefix("_XLFN.").unwrap_or(&upper);
        if name == "IF" {
            return self.eval_if();
        }
        let mut args = Vec::new();
        self.skip_ws();
        if self.peek() != Some(b')') {
            loop {
                self.skip_ws();
                let saved = self.pos;
                let arg = if let Some(r) = self.parse_ref_or_range() {
                    self.skip_ws();
                    if matches!(self.peek(), Some(b',' | b')')) {
                        r
                    } else {
                        self.pos = saved;
                        Arg::Value(self.parse_cmp()?)
                    }
                } else {
                    Arg::Value(self.parse_cmp()?)
                };
                args.push(arg);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b')') => break,
                    _ => return None,
                }
            }
        }
        self.pos += 1;
        self.eval_function(name, &args)
    }

    #[cold]
    #[inline(never)]
    fn eval_if(&mut self) -> Option<CalcValue> {
        let cond = self.parse_cmp()?;
        self.skip_ws();
        if self.peek() != Some(b',') {
            return None;
        }
        self.pos += 1;
        let result = match cond.as_bool() {
            Err(e) => {
                self.skip_arg_expr()?;
                if self.peek() == Some(b',') {
                    self.pos += 1;
                    self.skip_arg_expr()?;
                }
                CalcValue::Error(e)
            }
            Ok(true) => {
                let v = self.parse_cmp()?;
                self.skip_ws();
                if self.peek() == Some(b',') {
                    self.pos += 1;
                    self.skip_arg_expr()?;
                }
                v
            }
            Ok(false) => {
                self.skip_arg_expr()?;
                if self.peek() == Some(b',') {
                    self.pos += 1;
                    self.parse_cmp()?
                } else {
                    CalcValue::Bool(false)
                }
            }
        };
        self.skip_ws();
        if self.peek() != Some(b')') {
            return None;
        }
        self.pos += 1;
        Some(result)
    }

    #[cold]
    #[inline(never)]
    fn visit_args(
        &mut self,
        args: &[Arg],
        visit: &mut dyn FnMut(CalcValue, bool) -> Result<(), &'static str>,
    ) -> Option<Result<(), &'static str>> {
        for arg in args {
            match *arg {
                Arg::Value(ref v) => {
                    if let Err(e) = visit(v.clone(), false) {
                        return Some(Err(e));
                    }
                }
                Arg::Range {
                    sheet,
                    r1,
                    c1,
                    r2,
                    c2,
                } => {
                    let area = (r2 - r1 + 1).checked_mul(c2 - c1 + 1)?;
                    if area > MAX_STEPS {
                        return None;
                    }
                    let lo = cell_key(sheet, r1, 0);
                    let hi = cell_key(sheet, r2, MAX_COL);
                    let start = self.book.cells.partition_point(|(k, _)| *k < lo);
                    let mut keys = Vec::new();
                    for &(k, _) in self.book.cells.get(start..).unwrap_or_default() {
                        if k > hi {
                            break;
                        }
                        let col = (k & 0xFFFF) as usize;
                        if (c1..=c2).contains(&col) {
                            keys.push(k);
                        }
                    }
                    for k in keys {
                        let val = self.book.eval_key(k, sheet, self.depth)?;
                        if let Err(e) = visit(val, true) {
                            return Some(Err(e));
                        }
                    }
                }
            }
        }
        Some(Ok(()))
    }

    #[cold]
    #[inline(never)]
    fn eval_function(&mut self, name: &str, args: &[Arg]) -> Option<CalcValue> {
        match name {
            "SUM" | "AVERAGE" | "MIN" | "MAX" | "PRODUCT" => {
                let mut sum = 0.0;
                let mut prod = 1.0;
                let mut min = f64::INFINITY;
                let mut max = f64::NEG_INFINITY;
                let mut count = 0usize;
                let res = self.visit_args(args, &mut |v, in_range| {
                    let num = if in_range {
                        match v {
                            CalcValue::Number(n) => Some(n),
                            CalcValue::Error(e) => return Err(e),
                            _ => None,
                        }
                    } else {
                        Some(v.as_number()?)
                    };
                    if let Some(n) = num {
                        sum += n;
                        prod *= n;
                        min = min.min(n);
                        max = max.max(n);
                        count += 1;
                    }
                    Ok(())
                })?;
                if let Err(e) = res {
                    return Some(CalcValue::Error(e));
                }
                Some(match name {
                    "SUM" => CalcValue::Number(sum),
                    "AVERAGE" if count == 0 => CalcValue::Error("#DIV/0!"),
                    "AVERAGE" => CalcValue::Number(sum / count as f64),
                    "MIN" => CalcValue::Number(if count == 0 { 0.0 } else { min }),
                    "MAX" => CalcValue::Number(if count == 0 { 0.0 } else { max }),
                    _ => CalcValue::Number(if count == 0 { 0.0 } else { prod }),
                })
            }
            "COUNT" | "COUNTA" => {
                let is_count = name == "COUNT";
                let mut count = 0usize;
                let _ = self.visit_args(args, &mut |v, _| {
                    if if is_count {
                        matches!(v, CalcValue::Number(_))
                    } else {
                        !matches!(v, CalcValue::Empty)
                    } {
                        count += 1;
                    }
                    Ok(())
                })?;
                Some(CalcValue::Number(count as f64))
            }
            "AND" | "OR" => {
                let is_and = name == "AND";
                let mut found = false;
                let mut acc = is_and;
                let res = self.visit_args(args, &mut |v, _| {
                    match v {
                        CalcValue::Bool(b) => {
                            found = true;
                            acc = if is_and { acc && b } else { acc || b };
                        }
                        CalcValue::Number(n) => {
                            found = true;
                            acc = if is_and {
                                acc && n != 0.0
                            } else {
                                acc || n != 0.0
                            };
                        }
                        CalcValue::Error(e) => return Err(e),
                        CalcValue::Empty | CalcValue::Text(_) => {}
                    }
                    Ok(())
                })?;
                Some(match res {
                    Err(e) => CalcValue::Error(e),
                    Ok(()) if found => CalcValue::Bool(acc),
                    Ok(()) => CalcValue::Error("#VALUE!"),
                })
            }
            "CONCAT" | "CONCATENATE" => {
                let mut out = String::new();
                let res = self.visit_args(args, &mut |v, _| {
                    out.push_str(&v.as_text()?);
                    Ok(())
                })?;
                Some(match res {
                    Ok(()) => CalcValue::Text(out),
                    Err(e) => CalcValue::Error(e),
                })
            }
            "NOT" if args.len() == 1 => Some(match self.arg_to_scalar(&args[0])?.as_bool() {
                Ok(b) => CalcValue::Bool(!b),
                Err(e) => CalcValue::Error(e),
            }),
            "IFERROR" if args.len() == 2 => {
                let first = self.arg_to_scalar(&args[0])?;
                if matches!(first, CalcValue::Error(_)) {
                    self.arg_to_scalar(&args[1])
                } else {
                    Some(first)
                }
            }
            "ABS" | "INT" | "SQRT" if args.len() == 1 => {
                Some(match self.arg_to_scalar(&args[0])?.as_number() {
                    Ok(n) => match name {
                        "ABS" => CalcValue::Number(n.abs()),
                        "INT" => CalcValue::Number(n.floor()),
                        _ if n < 0.0 => CalcValue::Error("#NUM!"),
                        _ => CalcValue::Number(n.sqrt()),
                    },
                    Err(e) => CalcValue::Error(e),
                })
            }
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "MOD" | "POWER" if args.len() == 2 => {
                let a = self.arg_to_scalar(&args[0])?;
                let b = self.arg_to_scalar(&args[1])?;
                match (a.as_number(), b.as_number()) {
                    (Ok(x), Ok(y)) => match name {
                        "MOD" if y == 0.0 => Some(CalcValue::Error("#DIV/0!")),
                        "MOD" => Some(CalcValue::Number(x - y * (x / y).floor())),
                        "POWER" => eval_pow_int(x, y),
                        _ => {
                            let factor = pow_int(10.0, y.trunc() as i32);
                            let scaled = x * factor;
                            let rounded = match name {
                                "ROUNDUP" if scaled >= 0.0 => scaled.ceil(),
                                "ROUNDUP" => scaled.floor(),
                                "ROUNDDOWN" => scaled.trunc(),
                                _ => scaled.round(),
                            };
                            Some(CalcValue::Number(rounded / factor))
                        }
                    },
                    (Err(e), _) | (_, Err(e)) => Some(CalcValue::Error(e)),
                }
            }
            "LEN" | "LOWER" | "UPPER" | "TRIM" if args.len() == 1 => {
                Some(match self.arg_to_scalar(&args[0])?.as_text() {
                    Ok(s) => match name {
                        "LEN" => CalcValue::Number(s.chars().count() as f64),
                        "LOWER" => CalcValue::Text(s.to_lowercase()),
                        "UPPER" => CalcValue::Text(s.to_uppercase()),
                        _ => CalcValue::Text(s.split_whitespace().collect::<Vec<_>>().join(" ")),
                    },
                    Err(e) => CalcValue::Error(e),
                })
            }
            "ISBLANK" | "ISNUMBER" | "ISTEXT" | "ISERROR" | "ISNA" if args.len() == 1 => {
                let v = self.arg_to_scalar(&args[0])?;
                Some(CalcValue::Bool(match name {
                    "ISBLANK" => matches!(v, CalcValue::Empty),
                    "ISNUMBER" => matches!(v, CalcValue::Number(_)),
                    "ISTEXT" => matches!(v, CalcValue::Text(_)),
                    "ISERROR" => matches!(v, CalcValue::Error(_)),
                    _ => matches!(v, CalcValue::Error("#N/A")),
                }))
            }
            _ => None,
        }
    }
}

fn pow_int(mut base: f64, exp: i32) -> f64 {
    if exp == 0 {
        return 1.0;
    }
    let neg = exp < 0;
    let mut n = exp.unsigned_abs();
    let mut acc = 1.0;
    while n > 0 {
        if n & 1 != 0 {
            acc *= base;
        }
        base *= base;
        n >>= 1;
    }
    if neg { 1.0 / acc } else { acc }
}

fn eval_pow_int(base: f64, exp: f64) -> Option<CalcValue> {
    let trunc = exp.trunc();
    if (exp - trunc).abs() > 1e-12 || !(-1024.0..=1024.0).contains(&trunc) {
        return None;
    }
    let res = pow_int(base, trunc as i32);
    Some(if res.is_finite() {
        CalcValue::Number(res)
    } else {
        CalcValue::Error("#NUM!")
    })
}

#[cold]
#[inline(never)]
fn eval_arith(left: CalcValue, right: CalcValue, op: u8) -> Option<CalcValue> {
    match (left.as_number(), right.as_number()) {
        (Ok(a), Ok(b)) => {
            if op == b'^' {
                return eval_pow_int(a, b);
            }
            let res = match op {
                b'+' => a + b,
                b'-' => a - b,
                b'*' => a * b,
                _ if b == 0.0 => return Some(CalcValue::Error("#DIV/0!")),
                _ => a / b,
            };
            Some(if res.is_finite() {
                CalcValue::Number(res)
            } else {
                CalcValue::Error("#NUM!")
            })
        }
        (Err(e), _) | (_, Err(e)) => Some(CalcValue::Error(e)),
    }
}

#[cold]
#[inline(never)]
fn eval_cmp(left: CalcValue, right: CalcValue, op: u8) -> CalcValue {
    if let CalcValue::Error(e) = left {
        return CalcValue::Error(e);
    }
    if let CalcValue::Error(e) = right {
        return CalcValue::Error(e);
    }
    let ord = match (&left, &right) {
        (CalcValue::Empty, CalcValue::Empty) => std::cmp::Ordering::Equal,
        (CalcValue::Empty, CalcValue::Number(b)) => 0.0_f64.total_cmp(b),
        (CalcValue::Number(a), CalcValue::Empty) => a.total_cmp(&0.0),
        (CalcValue::Empty, CalcValue::Text(b)) => "".cmp(b.as_str()),
        (CalcValue::Text(a), CalcValue::Empty) => a.as_str().cmp(""),
        (CalcValue::Empty, CalcValue::Bool(b)) => false.cmp(b),
        (CalcValue::Bool(a), CalcValue::Empty) => a.cmp(&false),
        (CalcValue::Number(a), CalcValue::Number(b)) => a.total_cmp(b),
        (CalcValue::Bool(a), CalcValue::Bool(b)) => a.cmp(b),
        (CalcValue::Text(a), CalcValue::Text(b)) => {
            a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
        }
        (CalcValue::Number(_), CalcValue::Text(_)) => std::cmp::Ordering::Less,
        (CalcValue::Text(_), CalcValue::Number(_)) => std::cmp::Ordering::Greater,
        (CalcValue::Bool(_), _) => std::cmp::Ordering::Greater,
        (_, CalcValue::Bool(_)) => std::cmp::Ordering::Less,
        _ => std::cmp::Ordering::Equal,
    };
    CalcValue::Bool(match op {
        0 => ord != std::cmp::Ordering::Equal,
        1 => ord != std::cmp::Ordering::Greater,
        2 => ord != std::cmp::Ordering::Less,
        3 => ord == std::cmp::Ordering::Equal,
        4 => ord == std::cmp::Ordering::Less,
        _ => ord == std::cmp::Ordering::Greater,
    })
}
