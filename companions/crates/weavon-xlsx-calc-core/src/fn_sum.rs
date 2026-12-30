use crate::address::{Area, CellPos};
use crate::coerce::to_number;
use crate::criteria::{Criterion, Filters};
use crate::eval::{Eval, Stop, number};
use crate::fn_stats::{self, Ranked};
use crate::operand::{Args, Operand, View};
use crate::value::{ExcelError, Value};
use crate::workbook::{HiddenBy, Slot};

impl Args<'_, '_> {
    /// Visits the numbers of an operand and how often each one repeats. A
    /// constant argument converts to a number. In a range or an array, a text
    /// and a truth value are left out.
    pub(crate) fn numbers(
        &self,
        operand: &Operand,
        visit: &mut dyn FnMut(f64, u32) -> Eval<()>,
    ) -> Eval<()> {
        if matches!(operand, Operand::Value(_) | Operand::Missing) {
            return visit(to_number(operand.as_value(), self.env.dates())?, 1);
        }
        self.env.each(operand, &mut |value, times| match value {
            Value::Number(number) => visit(*number, times),
            Value::Error(error) => Err(Stop::Error(*error)),
            _ => Ok(()),
        })
    }

    /// Visits the numbers of all arguments.
    pub(crate) fn all_numbers(&self, visit: &mut dyn FnMut(f64, u32) -> Eval<()>) -> Eval<()> {
        let mut operands = self.list.iter();
        operands.try_for_each(|operand| self.numbers(operand, visit))
    }
}

pub(crate) fn sum(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut total = 0.0;
    args.all_numbers(&mut |value, times| {
        total += value * f64::from(times);
        Ok(())
    })?;
    number(total)
}

pub(crate) fn sum_of_squares(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut total = 0.0;
    args.all_numbers(&mut |value, times| {
        total += value * value * f64::from(times);
        Ok(())
    })?;
    number(total)
}

pub(crate) fn product(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut result = 1.0;
    let mut found = false;
    args.all_numbers(&mut |value, times| {
        result *= value.powf(f64::from(times));
        found = true;
        Ok(())
    })?;
    number(if found { result } else { 0.0 })
}

pub(crate) fn sum_product(args: &Args<'_, '_>) -> Eval<Operand> {
    let views: Vec<View<'_>> = (0..args.len())
        .map(|index| args.view(index))
        .collect::<Eval<_>>()?;
    let Some(first) = views.first() else {
        return Err(Stop::Error(ExcelError::Value));
    };
    let (rows, cols) = (first.rows(), first.cols());
    if views
        .iter()
        .any(|view| (view.rows(), view.cols()) != (rows, cols))
    {
        return Err(Stop::Error(ExcelError::Value));
    }
    let stored = views.iter().map(View::stored_rows).max().unwrap_or(0);
    args.env
        .spend(u64::from(stored) * u64::from(cols) * views.len() as u64)?;
    let mut total = 0.0;
    for row in 0..=stored.min(rows - 1) {
        let times = if row < stored { 1 } else { rows - stored };
        for col in 0..cols {
            let mut factor = f64::from(times);
            for view in &views {
                factor *= match view.at(row, col)? {
                    Value::Number(number) => *number,
                    Value::Error(error) => return Err(Stop::Error(*error)),
                    _ => 0.0,
                };
            }
            total += factor;
        }
    }
    number(total)
}

/// The totals of the numbers that pass the criteria of a `*IF` function.
#[derive(Default)]
struct Totals {
    sum: f64,
    count: f64,
    extreme: Option<f64>,
}

/// Collects the numbers of `values` where the criteria match. `keep` selects the
/// new extreme when it returns true.
fn matched(
    args: &Args<'_, '_>,
    filters: &Filters<'_>,
    values: &View<'_>,
    keep: fn(f64, f64) -> bool,
) -> Eval<Totals> {
    let mut totals = Totals::default();
    filters.each(
        args,
        values.stored_rows(),
        &mut |row, col, times| match values.at(row, col)? {
            Value::Number(number) => {
                totals.sum += number * f64::from(times);
                totals.count += f64::from(times);
                if totals.extreme.is_none_or(|extreme| keep(*number, extreme)) {
                    totals.extreme = Some(*number);
                }
                Ok(())
            }
            Value::Error(error) => Err(Stop::Error(*error)),
            _ => Ok(()),
        },
    )?;
    Ok(totals)
}

/// `SUMIF` and `AVERAGEIF`. The third range starts at its first cell and takes
/// the size of the first range.
fn single(args: &Args<'_, '_>) -> Eval<Totals> {
    let range = args.operand(0).area()?;
    let values = if args.given(2) {
        let start = args.operand(2).area()?.first;
        let last = CellPos::new(start.row + range.rows() - 1, start.col + range.cols() - 1);
        if !last.in_sheet() {
            return Err(Stop::Error(ExcelError::Value));
        }
        let sheet = args.operand(2).area()?.sheet;
        Operand::Area(Area::span(sheet, start, last))
    } else {
        Operand::Area(range)
    };
    let list = [args.operand(0).clone(), args.operand(1).clone()];
    let pair = Args {
        env: args.env,
        list: &list,
    };
    let filters = Filters::new(&pair, 0)?;
    matched(args, &filters, &args.env.view(&values)?, |_, _| false)
}

/// The functions whose first argument is the range of values.
fn several(args: &Args<'_, '_>, keep: fn(f64, f64) -> bool) -> Eval<Totals> {
    let values = args.operand(0).area()?;
    let criteria = args.operand(1).area()?;
    if (values.rows(), values.cols()) != (criteria.rows(), criteria.cols()) {
        return Err(Stop::Error(ExcelError::Value));
    }
    matched(args, &Filters::new(args, 1)?, &args.view(0)?, keep)
}

fn mean(totals: &Totals) -> Eval<Operand> {
    if totals.count == 0.0 {
        return Err(Stop::Error(ExcelError::Div0));
    }
    number(totals.sum / totals.count)
}

pub(crate) fn sum_if(args: &Args<'_, '_>) -> Eval<Operand> {
    number(single(args)?.sum)
}

pub(crate) fn average_if(args: &Args<'_, '_>) -> Eval<Operand> {
    mean(&single(args)?)
}

pub(crate) fn sum_ifs(args: &Args<'_, '_>) -> Eval<Operand> {
    number(several(args, |_, _| false)?.sum)
}

pub(crate) fn average_ifs(args: &Args<'_, '_>) -> Eval<Operand> {
    mean(&several(args, |_, _| false)?)
}

pub(crate) fn min_ifs(args: &Args<'_, '_>) -> Eval<Operand> {
    number(several(args, |new, old| new < old)?.extreme.unwrap_or(0.0))
}

pub(crate) fn max_ifs(args: &Args<'_, '_>) -> Eval<Operand> {
    number(several(args, |new, old| new > old)?.extreme.unwrap_or(0.0))
}

/// `COUNTIF` and `COUNTIFS`.
pub(crate) fn count_ifs(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut count = 0.0;
    Filters::new(args, 0)?.each(args, 0, &mut |_, _, times| {
        count += f64::from(times);
        Ok(())
    })?;
    number(count)
}

/// `COUNTBLANK`. An empty text counts as blank.
pub(crate) fn count_blank(args: &Args<'_, '_>) -> Eval<Operand> {
    let view = args.view(0)?;
    let blank = Criterion::new(&Value::from(""), args.env.dates());
    let stored = view.stored_rows();
    args.env.spend(u64::from(stored) * u64::from(view.cols()))?;
    let mut count = f64::from(view.rows() - stored) * f64::from(view.cols());
    for row in 0..stored {
        for col in 0..view.cols() {
            count += f64::from(u8::from(blank.matches(view.at(row, col)?)));
        }
    }
    number(count)
}

/// What `SUBTOTAL` and `AGGREGATE` do with an error in a cell.
#[derive(Clone, Copy)]
enum OnError {
    Return,
    LeaveOut,
    /// `COUNTA` counts the cell, and `COUNT` does not.
    Count,
}

/// What `SUBTOTAL` and `AGGREGATE` leave out.
#[derive(Clone, Copy)]
struct Skip {
    nested: bool,
    user_hidden: bool,
    filtered: bool,
    errors: OnError,
}

/// The values that are left, and how many cells with content there are.
fn visible(args: &Args<'_, '_>, from: usize, skip: Skip) -> Eval<(Vec<f64>, u32)> {
    let env = args.env;
    let mut numbers = Vec::new();
    let mut filled = 0;
    let mut take = |value: &Value, times: u32| {
        match value {
            Value::Number(number) => {
                env.reserve(times, 1)?;
                numbers.extend((0..times).map(|_| *number));
            }
            Value::Error(error) => match skip.errors {
                OnError::Return => return Err(Stop::Error(*error)),
                OnError::LeaveOut => return Ok(()),
                OnError::Count => {}
            },
            Value::Empty => return Ok(()),
            _ => {}
        }
        filled += times;
        Ok(())
    };
    for operand in args.list.get(from..).unwrap_or(&[]) {
        let areas = match operand {
            Operand::Area(area) => std::slice::from_ref(area),
            Operand::Union(areas) => areas,
            other => {
                env.each(other, &mut take)?;
                continue;
            }
        };
        for area in areas {
            env.each_cell(area, &mut |sheet, pos, slot| {
                let sheet = env.engine.book.sheets.get(sheet as usize);
                let hidden = match sheet.and_then(|sheet| sheet.hidden.get(&pos.row)) {
                    Some(HiddenBy::User) => skip.user_hidden,
                    Some(HiddenBy::Filter) => skip.filtered,
                    None => false,
                };
                if hidden || (skip.nested && is_subtotal(args, slot)) {
                    return Ok(());
                }
                take(env.slot_value(slot, pos)?, 1)
            })?;
        }
    }
    Ok((numbers, filled))
}

fn is_subtotal(args: &Args<'_, '_>, slot: &Slot) -> bool {
    let engine = args.env.engine;
    let Slot::Formula(formula) = slot else {
        return false;
    };
    let cell = engine.formula(*formula);
    cell.is_some_and(|cell| engine.ast(cell.definition).is_ok_and(|ast| ast.subtotal))
}

fn aggregate_of(function: i64, mut numbers: Vec<f64>, filled: u32) -> Eval<Operand> {
    let count = numbers.len() as f64;
    let sum = || numbers.iter().sum::<f64>();
    number(match function {
        1 if count == 0.0 => return Err(Stop::Error(ExcelError::Div0)),
        1 => sum() / count,
        2 => count,
        3 => f64::from(filled),
        4 => numbers.iter().copied().reduce(f64::max).unwrap_or(0.0),
        5 => numbers.iter().copied().reduce(f64::min).unwrap_or(0.0),
        6 if count == 0.0 => 0.0,
        6 => numbers.iter().product(),
        7 => fn_stats::variance_s(&mut numbers)?.sqrt(),
        8 => fn_stats::variance_p(&mut numbers)?.sqrt(),
        9 => sum(),
        10 => fn_stats::variance_s(&mut numbers)?,
        11 => fn_stats::variance_p(&mut numbers)?,
        12 => fn_stats::median(&mut numbers)?,
        13 => fn_stats::mode(&mut numbers)?,
        _ => return Err(Stop::Error(ExcelError::Value)),
    })
}

pub(crate) fn subtotal(args: &Args<'_, '_>) -> Eval<Operand> {
    let function = args.int(0)?;
    if !matches!(function, 1..=11 | 101..=111) {
        return Err(Stop::Error(ExcelError::Value));
    }
    let skip = Skip {
        nested: true,
        user_hidden: function > 100,
        filtered: true,
        errors: on_error(function % 100, false),
    };
    let (numbers, filled) = visible(args, 1, skip)?;
    aggregate_of(function % 100, numbers, filled)
}

fn on_error(function: i64, leave_out: bool) -> OnError {
    match function {
        _ if leave_out => OnError::LeaveOut,
        2 | 3 => OnError::Count,
        _ => OnError::Return,
    }
}

pub(crate) fn aggregate(args: &Args<'_, '_>) -> Eval<Operand> {
    let (function, options) = (args.int(0)?, args.int(1)?);
    if !(1..=19).contains(&function) || !(0..=7).contains(&options) {
        return Err(Stop::Error(ExcelError::Value));
    }
    let hidden = options & 1 == 1;
    let skip = Skip {
        nested: options < 4,
        user_hidden: hidden,
        filtered: hidden,
        errors: on_error(function, matches!(options, 2 | 3 | 6 | 7)),
    };
    if function < 14 {
        let (numbers, filled) = visible(args, 2, skip)?;
        return aggregate_of(function, numbers, filled);
    }
    let list = [Operand::Missing, args.operand(2).clone()];
    let values = Args {
        env: args.env,
        list: &list,
    };
    let (mut numbers, _) = visible(&values, 1, skip)?;
    let ranked = match function {
        14 => Ranked::Large,
        15 => Ranked::Small,
        16 => Ranked::PercentileInclusive,
        17 => Ranked::QuartileInclusive,
        18 => Ranked::PercentileExclusive,
        _ => Ranked::QuartileExclusive,
    };
    if args.len() != 4 {
        return Err(Stop::Error(ExcelError::Value));
    }
    number(ranked.pick(&mut numbers, args.num(3)?)?)
}
