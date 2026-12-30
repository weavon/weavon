use crate::eval::{Eval, Stop, number};
use crate::operand::{Args, Operand};
use crate::refusal::CalcRefusal;
use crate::value::{ExcelError, Value};

fn is(args: &Args<'_, '_>, test: fn(&Value) -> bool) -> Eval<Operand> {
    Ok(Operand::from(test(args.value(0))))
}

macro_rules! tests_of_value {
    ($($name:ident => $pattern:pat,)*) => {
        $(pub(crate) fn $name(args: &Args<'_, '_>) -> Eval<Operand> {
            is(args, |value| matches!(value, $pattern))
        })*
    };
}

tests_of_value! {
    is_blank => Value::Empty,
    is_error => Value::Error(_),
    is_na => Value::Error(ExcelError::Na),
    is_logical => Value::Bool(_),
    is_number => Value::Number(_),
    is_text => Value::Text(_),
}

pub(crate) fn is_err(args: &Args<'_, '_>) -> Eval<Operand> {
    is(
        args,
        |value| matches!(value, Value::Error(error) if *error != ExcelError::Na),
    )
}

fn is_odd_number(args: &Args<'_, '_>) -> Eval<bool> {
    if matches!(args.value(0), Value::Bool(_)) {
        return Err(Stop::Error(ExcelError::Value));
    }
    Ok(args.num(0)?.trunc() % 2.0 != 0.0)
}

pub(crate) fn is_odd(args: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(is_odd_number(args)?))
}

pub(crate) fn is_even(args: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(!is_odd_number(args)?))
}

pub(crate) fn na(_: &Args<'_, '_>) -> Eval<Operand> {
    Err(Stop::Error(ExcelError::Na))
}

/// `N`. A text is 0.
pub(crate) fn n(args: &Args<'_, '_>) -> Eval<Operand> {
    match args.value(0) {
        Value::Number(value) => number(*value),
        Value::Bool(flag) => number(f64::from(u8::from(*flag))),
        _ => number(0.0),
    }
}

/// `CELL` for the properties that depend only on the position and the value.
pub(crate) fn cell(args: &Args<'_, '_>) -> Eval<Operand> {
    let property = args.text(0)?.to_ascii_lowercase();
    if !args.given(1) {
        return Err(CalcRefusal::Volatile {
            name: "CELL".to_owned(),
        }
        .into());
    }
    let area = args.operand(1).area()?;
    match property.as_str() {
        "row" => number(f64::from(area.first.row) + 1.0),
        "col" => number(f64::from(area.first.col) + 1.0),
        "contents" => Ok(args.env.read(area.sheet, area.first)?.clone().into()),
        "type" => Ok(Operand::Value(Value::from(
            match args.env.read(area.sheet, area.first)? {
                Value::Empty => "b",
                Value::Text(_) => "l",
                _ => "v",
            },
        ))),
        _ => Err(CalcRefusal::UnsupportedArgument { function: "CELL" }.into()),
    }
}
