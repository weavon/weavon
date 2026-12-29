use crate::eval::{Eval, Stop, number, power};
use crate::operand::{Args, Operand};
use crate::value::{ExcelError, Value};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Rounding {
    Nearest,
    AwayFromZero,
    TowardZero,
}

/// Rounds to a number of decimals. The decimals that Excel shows decide, not the
/// binary ones, so 2.675 rounds to 2.68.
pub(crate) fn round_to(value: f64, digits: i64, rounding: Rounding) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    let exponent = value.abs().log10().floor() as i64;
    if digits.saturating_add(exponent) >= 15 {
        return value;
    }
    if digits < -308 {
        return 0.0;
    }
    let scale = 10_f64.powi(digits.unsigned_abs() as i32);
    let scaled = if digits < 0 {
        value.abs() / scale
    } else {
        value.abs() * scale
    };
    let scaled = crate::coerce::round15(scaled);
    let whole = scaled.floor();
    let fraction = scaled - whole;
    let up = match rounding {
        Rounding::Nearest => fraction >= 0.5,
        Rounding::AwayFromZero => fraction > 0.0,
        Rounding::TowardZero => false,
    };
    let rounded = whole + f64::from(u8::from(up));
    let result = if digits < 0 {
        rounded * scale
    } else {
        rounded / scale
    };
    result.copysign(value)
}

/// Rounds a quotient that is a whole number except for its rounding error.
fn settle_quotient(quotient: f64) -> f64 {
    let near = quotient.round();
    if (quotient - near).abs() <= quotient.abs() * 8e-16 {
        near
    } else {
        quotient
    }
}

fn unary(args: &Args<'_, '_>, function: fn(f64) -> f64) -> Eval<Operand> {
    number(function(args.num(0)?))
}

macro_rules! unary_functions {
    ($($name:ident => $function:expr;)*) => {
        $(pub(crate) fn $name(args: &Args<'_, '_>) -> Eval<Operand> {
            unary(args, $function)
        })*
    };
}

unary_functions! {
    abs => f64::abs;
    acos => f64::acos;
    asin => f64::asin;
    atan => f64::atan;
    cos => f64::cos;
    cosh => f64::cosh;
    degrees => f64::to_degrees;
    even => |x| ((x.abs() / 2.0).ceil() * 2.0).copysign(x);
    exp => f64::exp;
    fact => factorial;
    int => f64::floor;
    ln => f64::ln;
    log10 => f64::log10;
    odd => |x| (((x.abs() - 1.0) / 2.0).ceil().max(0.0) * 2.0 + 1.0).copysign(x);
    radians => f64::to_radians;
    sign => |x| if x == 0.0 { 0.0 } else { x.signum() };
    sin => f64::sin;
    sinh => f64::sinh;
    sqrt => f64::sqrt;
    tan => f64::tan;
    tanh => f64::tanh;
}

fn factorial(x: f64) -> f64 {
    let whole = x.trunc();
    if !(0.0..=170.0).contains(&whole) {
        return f64::NAN;
    }
    (1..=whole as u32).map(f64::from).product()
}

pub(crate) fn pi(_: &Args<'_, '_>) -> Eval<Operand> {
    number(std::f64::consts::PI)
}

pub(crate) fn atan2(args: &Args<'_, '_>) -> Eval<Operand> {
    let (x, y) = (args.num(0)?, args.num(1)?);
    if x == 0.0 && y == 0.0 {
        return Err(Stop::Error(ExcelError::Div0));
    }
    number(y.atan2(x))
}

pub(crate) fn log(args: &Args<'_, '_>) -> Eval<Operand> {
    let (value, base) = (args.num(0)?, args.num_or(1, 10.0)?);
    if value <= 0.0 || base <= 0.0 {
        return Err(Stop::Error(ExcelError::Num));
    }
    if base == 1.0 {
        return Err(Stop::Error(ExcelError::Div0));
    }
    number(if base == 10.0 {
        value.log10()
    } else {
        value.ln() / base.ln()
    })
}

pub(crate) fn power_of(args: &Args<'_, '_>) -> Eval<Operand> {
    number(power(args.num(0)?, args.num(1)?)?)
}

pub(crate) fn modulo(args: &Args<'_, '_>) -> Eval<Operand> {
    const LARGEST_QUOTIENT: f64 = 1_125_899_906_842_624.0;
    let (value, divisor) = (args.num(0)?, args.num(1)?);
    if divisor == 0.0 {
        return Err(Stop::Error(ExcelError::Div0));
    }
    let quotient = (value / divisor).floor();
    if quotient.abs() >= LARGEST_QUOTIENT {
        return Err(Stop::Error(ExcelError::Num));
    }
    number(value - divisor * quotient)
}

pub(crate) fn quotient(args: &Args<'_, '_>) -> Eval<Operand> {
    let (value, divisor) = (args.num(0)?, args.num(1)?);
    if divisor == 0.0 {
        return Err(Stop::Error(ExcelError::Div0));
    }
    number((value / divisor).trunc())
}

fn rounded(args: &Args<'_, '_>, rounding: Rounding) -> Eval<Operand> {
    number(round_to(args.num(0)?, args.int_or(1, 0)?, rounding))
}

pub(crate) fn round(args: &Args<'_, '_>) -> Eval<Operand> {
    rounded(args, Rounding::Nearest)
}

pub(crate) fn round_up(args: &Args<'_, '_>) -> Eval<Operand> {
    rounded(args, Rounding::AwayFromZero)
}

pub(crate) fn round_down(args: &Args<'_, '_>) -> Eval<Operand> {
    rounded(args, Rounding::TowardZero)
}

pub(crate) fn mround(args: &Args<'_, '_>) -> Eval<Operand> {
    let (value, multiple) = (args.num(0)?, args.num(1)?);
    if value == 0.0 || multiple == 0.0 {
        return number(0.0);
    }
    if (value < 0.0) != (multiple < 0.0) {
        return Err(Stop::Error(ExcelError::Num));
    }
    number(settle_quotient(value / multiple).round() * multiple)
}

/// Rounds to a multiple, up for `CEILING` and down for `FLOOR`. A negative
/// multiple mirrors the direction.
fn to_multiple(args: &Args<'_, '_>, up: bool) -> Eval<Operand> {
    let (value, multiple) = (args.num(0)?, args.num(1)?);
    if value == 0.0 {
        return number(0.0);
    }
    if multiple == 0.0 {
        return if up {
            number(0.0)
        } else {
            Err(Stop::Error(ExcelError::Div0))
        };
    }
    if value > 0.0 && multiple < 0.0 {
        return Err(Stop::Error(ExcelError::Num));
    }
    let quotient = settle_quotient(value / multiple);
    number(
        multiple
            * if up {
                quotient.ceil()
            } else {
                quotient.floor()
            },
    )
}

pub(crate) fn ceiling(args: &Args<'_, '_>) -> Eval<Operand> {
    to_multiple(args, true)
}

pub(crate) fn floor(args: &Args<'_, '_>) -> Eval<Operand> {
    to_multiple(args, false)
}

pub(crate) fn combin(args: &Args<'_, '_>) -> Eval<Operand> {
    let (total, chosen) = (args.num(0)?.trunc(), args.num(1)?.trunc());
    if total < 0.0 || chosen < 0.0 || chosen > total {
        return Err(Stop::Error(ExcelError::Num));
    }
    let factors = chosen.min(total - chosen);
    let mut result = 1.0;
    let mut factor = 1.0;
    while factor <= factors && f64::is_finite(result) {
        args.env.spend(1)?;
        result = result * (total - factors + factor) / factor;
        factor += 1.0;
    }
    number(result.round())
}

fn divisor(mut a: f64, mut b: f64) -> f64 {
    while b != 0.0 {
        (a, b) = (b, a % b);
    }
    a
}

fn fold_whole(args: &Args<'_, '_>, start: f64, join: fn(f64, f64) -> f64) -> Eval<Operand> {
    const LARGEST: f64 = 9_007_199_254_740_992.0;
    let mut result = start;
    for operand in args.list {
        args.numbers(operand, &mut |value, _| {
            let value = value.trunc();
            if !(0.0..LARGEST).contains(&value) {
                return Err(Stop::Error(ExcelError::Num));
            }
            result = join(result, value);
            if result >= LARGEST {
                return Err(Stop::Error(ExcelError::Num));
            }
            Ok(())
        })?;
    }
    number(result)
}

pub(crate) fn gcd(args: &Args<'_, '_>) -> Eval<Operand> {
    fold_whole(args, 0.0, divisor)
}

pub(crate) fn lcm(args: &Args<'_, '_>) -> Eval<Operand> {
    fold_whole(args, 1.0, |a, b| {
        if a == 0.0 || b == 0.0 {
            0.0
        } else {
            a / divisor(a, b) * b
        }
    })
}

pub(crate) fn series_sum(args: &Args<'_, '_>) -> Eval<Operand> {
    let (x, start, step) = (args.num(0)?, args.num(1)?, args.num(2)?);
    let mut exponent = start;
    let mut sum = 0.0;
    args.numbers(args.operand(3), &mut |coefficient, times| {
        args.env.spend(u64::from(times))?;
        for _ in 0..times {
            sum += coefficient * x.powf(exponent);
            exponent += step;
        }
        Ok(())
    })?;
    number(sum)
}

/// Reads the elements of a matrix. Each one must be a number.
fn matrix(args: &Args<'_, '_>, index: usize) -> Eval<(u32, u32, Vec<f64>)> {
    let view = args.view(index)?;
    let (rows, cols) = (view.rows(), view.cols());
    args.env.reserve(rows, cols)?;
    let mut cells = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            match view.at(row, col)? {
                Value::Number(number) => cells.push(*number),
                Value::Error(error) => return Err(Stop::Error(*error)),
                _ => return Err(Stop::Error(ExcelError::Value)),
            }
        }
    }
    Ok((rows, cols, cells))
}

pub(crate) fn matrix_product(args: &Args<'_, '_>) -> Eval<Operand> {
    let (rows, shared, left) = matrix(args, 0)?;
    let (height, cols, right) = matrix(args, 1)?;
    if shared != height {
        return Err(Stop::Error(ExcelError::Value));
    }
    args.env.reserve(rows, cols)?;
    args.env
        .spend(u64::from(rows) * u64::from(cols) * u64::from(shared))?;
    let mut cells = Vec::new();
    for row in left.chunks(shared as usize) {
        for col in 0..cols as usize {
            let column = right.iter().skip(col).step_by(cols as usize);
            let sum: f64 = row.iter().zip(column).map(|(a, b)| a * b).sum();
            cells.push(if sum.is_finite() {
                Value::Number(sum)
            } else {
                Value::Error(ExcelError::Num)
            });
        }
    }
    Ok(crate::grid::Grid::new(rows, cols, cells, Vec::new()).into())
}
