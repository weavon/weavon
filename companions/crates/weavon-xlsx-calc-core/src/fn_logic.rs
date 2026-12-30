use crate::coerce::{compare, to_bool};
use crate::eval::{Eval, Lazy, Stop};
use crate::operand::{Args, Operand};
use crate::value::{ExcelError, Value};

/// Selects one of two operands for each element of a condition. `choose` returns
/// true for `yes`.
fn select(
    call: &Lazy<'_, '_>,
    condition: Operand,
    choose: fn(&Value) -> Eval<bool>,
    yes: &dyn Fn() -> Eval<Operand>,
    no: &dyn Fn() -> Eval<Operand>,
) -> Eval<Operand> {
    if !matches!(condition, Operand::Grid(_)) {
        return if choose(condition.as_value())? {
            yes()
        } else {
            no()
        };
    }
    let mut needed = [false; 2];
    call.env.each(&condition, &mut |value, _| {
        if let Ok(selected) = choose(value) {
            needed[usize::from(selected)] = true;
        }
        Ok(())
    })?;
    let branch = |selected: bool, run: &dyn Fn() -> Eval<Operand>| {
        if needed[usize::from(selected)] {
            call.env.scalar(run()?, true)
        } else {
            Ok(Operand::Missing)
        }
    };
    let list = [condition, branch(true, yes)?, branch(false, no)?];
    call.env.broadcast(&list, &|_| true, &|list| {
        let chosen = if choose(list[0].as_value())? { 1 } else { 2 };
        Ok(list[chosen].clone())
    })
}

pub(crate) fn if_else(call: &Lazy<'_, '_>) -> Eval<Operand> {
    let otherwise = || match call.len() {
        2 => Ok(Operand::from(false)),
        _ => call.operand(2),
    };
    select(
        call,
        call.scalar(0)?,
        |value| Ok(to_bool(value)?),
        &|| call.operand(1),
        &otherwise,
    )
}

pub(crate) fn if_error(call: &Lazy<'_, '_>) -> Eval<Operand> {
    fallback(call, |value| Ok(matches!(value, Value::Error(_))))
}

pub(crate) fn if_na(call: &Lazy<'_, '_>) -> Eval<Operand> {
    fallback(call, |value| Ok(*value == Value::Error(ExcelError::Na)))
}

fn fallback(call: &Lazy<'_, '_>, caught: fn(&Value) -> Eval<bool>) -> Eval<Operand> {
    let value = call.scalar(0)?;
    select(call, value.clone(), caught, &|| call.scalar(1), &|| {
        Ok(value.clone())
    })
}

pub(crate) fn ifs(call: &Lazy<'_, '_>) -> Eval<Operand> {
    for index in (0..call.len()).step_by(2) {
        if index + 1 >= call.len() {
            return Err(Stop::Error(ExcelError::Value));
        }
        let condition = call.scalar(index)?;
        refuse_array(&condition, "IFS")?;
        if to_bool(condition.as_value())? {
            return call.operand(index + 1);
        }
    }
    Err(Stop::Error(ExcelError::Na))
}

pub(crate) fn switch(call: &Lazy<'_, '_>) -> Eval<Operand> {
    let subject = call.scalar(0)?;
    refuse_array(&subject, "SWITCH")?;
    if let Value::Error(error) = subject.as_value() {
        return Err(Stop::Error(*error));
    }
    let mut index = 1;
    while index + 1 < call.len() {
        let case = call.scalar(index)?;
        refuse_array(&case, "SWITCH")?;
        if let Value::Error(error) = case.as_value() {
            return Err(Stop::Error(*error));
        }
        if compare(subject.as_value(), case.as_value()).is_eq() {
            return call.operand(index + 1);
        }
        index += 2;
    }
    if index < call.len() {
        call.operand(index)
    } else {
        Err(Stop::Error(ExcelError::Na))
    }
}

fn refuse_array(operand: &Operand, function: &'static str) -> Eval<()> {
    match operand {
        Operand::Grid(_) => {
            Err(crate::refusal::CalcRefusal::UnsupportedArgument { function }.into())
        }
        _ => Ok(()),
    }
}

/// `CHOOSE`. An array as the index joins the chosen columns into one array, as
/// in `VLOOKUP(x,CHOOSE({1,2},B1:B9,A1:A9),2,0)`.
pub(crate) fn choose(call: &Lazy<'_, '_>) -> Eval<Operand> {
    let dates = call.env.dates();
    let position = |value: &Value| -> Eval<usize> {
        let number = crate::coerce::to_number(value, dates)?.trunc();
        if number >= 1.0 && number < call.len() as f64 {
            Ok(number as usize)
        } else {
            Err(Stop::Error(ExcelError::Value))
        }
    };
    let index = call.scalar(0)?;
    if !matches!(index, Operand::Grid(_)) {
        return call.operand(position(index.as_value())?);
    }
    let mut list = vec![index];
    for choice in 1..call.len() {
        list.push(call.env.scalar(call.operand(choice)?, true)?);
    }
    call.env.broadcast(&list, &|_| true, &|list| {
        Ok(list[position(list[0].as_value())?].clone())
    })
}

/// Folds the truth values of all arguments. A text in a range is left out, and
/// a call with no truth value at all is a `#VALUE!` error.
fn fold(args: &Args<'_, '_>, join: fn(bool, bool) -> bool) -> Eval<Operand> {
    let mut result: Option<bool> = None;
    let mut add = |flag| result = Some(result.map_or(flag, |old| join(old, flag)));
    for operand in args.list {
        if matches!(operand, Operand::Value(_) | Operand::Missing) {
            add(to_bool(operand.as_value())?);
            continue;
        }
        args.env.each(operand, &mut |value, times| {
            if matches!(value, Value::Number(_) | Value::Bool(_) | Value::Error(_)) {
                let flag = to_bool(value)?;
                add(flag);
                if times % 2 == 0 {
                    add(flag);
                }
            }
            Ok(())
        })?;
    }
    result
        .map(Operand::from)
        .ok_or(Stop::Error(ExcelError::Value))
}

pub(crate) fn and(args: &Args<'_, '_>) -> Eval<Operand> {
    fold(args, |a, b| a && b)
}

pub(crate) fn or(args: &Args<'_, '_>) -> Eval<Operand> {
    fold(args, |a, b| a || b)
}

pub(crate) fn xor(args: &Args<'_, '_>) -> Eval<Operand> {
    fold(args, |a, b| a != b)
}

pub(crate) fn not(args: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(!to_bool(args.value(0))?))
}

pub(crate) fn always_true(_: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(true))
}

pub(crate) fn always_false(_: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(false))
}
