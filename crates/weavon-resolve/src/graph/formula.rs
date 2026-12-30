use super::{Quantity, RelationRefusalReason, SourceKind};
use crate::names::FormulaText;
use crate::rational::Rational;
use crate::{Cell, Part, SheetName};

fn address(q: &Quantity) -> Option<(&SheetName, Cell)> {
    match q.selection.locator().part() {
        Part::Cell(sheet, cell) => Some((sheet, *cell)),
        Part::Range(sheet, first, last) if first == last => Some((sheet, *first)),
        _ => None,
    }
}

pub(super) fn evaluate(
    expression: &FormulaText,
    inputs: &[&Quantity],
    output: &Quantity,
) -> Result<Rational, RelationRefusalReason> {
    use RelationRefusalReason::{FormulaBudgetExhausted, UnevaluatedFormula};
    if output.source_kind != SourceKind::XlsxFormulaEvaluated
        || output
            .formula_raw
            .as_ref()
            .is_some_and(|raw| raw != expression)
    {
        return Err(UnevaluatedFormula);
    }
    if expression.as_str().chars().count() > 8192 {
        return Err(FormulaBudgetExhausted);
    }
    let (sheet, target) = address(output).ok_or(UnevaluatedFormula)?;
    let mut cells: Vec<(String, Rational, bool)> = Vec::new();
    for input in inputs {
        let (source, cell) = address(input).ok_or(UnevaluatedFormula)?;
        if source != sheet
            || input.selection.revision() != output.selection.revision()
            || cell == target
            || input.source_kind == SourceKind::XlsxFormulaCached
        {
            return Err(UnevaluatedFormula);
        }
        let value = input
            .value
            .rational()
            .ok_or(RelationRefusalReason::InsufficientPrecision)?;
        let key = cell.to_string();
        if cells.iter().any(|(existing, _, _)| *existing == key) {
            return Err(UnevaluatedFormula);
        }
        cells.push((key, value, false));
    }
    let mut parser = Parser {
        rest: &expression.as_str()[1..],
        cells,
    };
    let result = parser.expression(1, 0)?;
    if !parser.rest.trim().is_empty() || parser.cells.iter().any(|(_, _, used)| !used) {
        return Err(UnevaluatedFormula);
    }
    Ok(result)
}

struct Parser<'a> {
    rest: &'a str,
    cells: Vec<(String, Rational, bool)>,
}

impl<'a> Parser<'a> {
    fn expression(&mut self, minimum: u8, depth: u8) -> Result<Rational, RelationRefusalReason> {
        use RelationRefusalReason::{FormulaBudgetExhausted, UnevaluatedFormula};
        if depth > 128 {
            return Err(FormulaBudgetExhausted);
        }
        self.rest = self.rest.trim_start();
        let mut value = match self.rest.as_bytes().first() {
            Some(b'(') => {
                self.rest = &self.rest[1..];
                let value = self.expression(1, depth + 1)?;
                self.rest = self
                    .rest
                    .trim_start()
                    .strip_prefix(')')
                    .ok_or(UnevaluatedFormula)?;
                value
            }
            Some(sign @ (b'+' | b'-')) => {
                self.rest = &self.rest[1..];
                let value = self.expression(3, depth + 1)?;
                if *sign == b'-' {
                    Rational::ZERO.sub(value).ok_or(UnevaluatedFormula)?
                } else {
                    value
                }
            }
            Some(b'0'..=b'9' | b'.') => self.number().ok_or(UnevaluatedFormula)?,
            _ => self.reference().ok_or(UnevaluatedFormula)?,
        };
        loop {
            self.rest = self.rest.trim_start();
            type Operation = fn(Rational, Rational) -> Option<Rational>;
            let (precedence, operation): (u8, Operation) = match self.rest.as_bytes().first() {
                Some(b'+') => (1, Rational::add),
                Some(b'-') => (1, Rational::sub),
                Some(b'*') => (2, Rational::mul),
                Some(b'/') => (2, Rational::div),
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            self.rest = &self.rest[1..];
            let right = self.expression(precedence + 1, depth + 1)?;
            value = operation(value, right).ok_or(UnevaluatedFormula)?;
        }
        Ok(value)
    }

    fn take(&mut self, matches: fn(char) -> bool) -> &'a str {
        let start = self.rest;
        self.rest = start.trim_start_matches(matches);
        &start[..start.len() - self.rest.len()]
    }

    fn number(&mut self) -> Option<Rational> {
        let integer = self.take(|c| c.is_ascii_digit());
        let decimals = if let Some(rest) = self.rest.strip_prefix('.') {
            self.rest = rest;
            self.take(|c| c.is_ascii_digit())
        } else {
            ""
        };
        let value = format!("{integer}{decimals}").parse().ok()?;
        Rational::scaled(value, -i32::try_from(decimals.len()).ok()?)
    }

    fn reference(&mut self) -> Option<Rational> {
        self.rest = self.rest.strip_prefix('$').unwrap_or(self.rest);
        let column = self.take(|c| c.is_ascii_alphabetic());
        self.rest = self.rest.strip_prefix('$').unwrap_or(self.rest);
        let row = self.take(|c| c.is_ascii_digit());
        let key = format!("{}{row}", column.to_ascii_uppercase());
        let (_, value, used) = self.cells.iter_mut().find(|(k, _, _)| *k == key)?;
        *used = true;
        Some(*value)
    }
}
