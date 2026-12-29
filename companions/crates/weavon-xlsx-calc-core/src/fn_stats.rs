use crate::coerce::to_number;
use crate::eval::{Eval, Stop, number};
use crate::operand::{Args, Operand};
use crate::value::{ExcelError, Value};

fn fails<T>(error: ExcelError) -> Eval<T> {
    Err(Stop::Error(error))
}

/// Collects the numbers of some arguments.
fn numbers_of(args: &Args<'_, '_>, operands: &[Operand]) -> Eval<Vec<f64>> {
    let mut numbers = Vec::new();
    for operand in operands {
        args.numbers(operand, &mut |value, times| {
            args.env.reserve(times, 1)?;
            numbers.extend((0..times).map(|_| value));
            Ok(())
        })?;
    }
    Ok(numbers)
}

fn sample(args: &Args<'_, '_>, statistic: fn(&mut [f64]) -> Eval<f64>) -> Eval<Operand> {
    number(statistic(&mut numbers_of(args, args.list)?)?)
}

macro_rules! samples {
    ($($name:ident => $statistic:expr;)*) => {
        $(pub(crate) fn $name(args: &Args<'_, '_>) -> Eval<Operand> {
            sample(args, $statistic)
        })*
    };
}

samples! {
    average => mean;
    average_deviation => |x| {
        let center = mean(x)?;
        Ok(x.iter().map(|value| (value - center).abs()).sum::<f64>() / x.len() as f64)
    };
    squared_deviation => |x| if x.is_empty() { fails(ExcelError::Num) } else { spread(x) };
    geometric_mean => |x| {
        positive(x)?;
        Ok((x.iter().map(|value| value.ln()).sum::<f64>() / x.len() as f64).exp())
    };
    harmonic_mean => |x| {
        positive(x)?;
        Ok(x.len() as f64 / x.iter().map(|value| value.recip()).sum::<f64>())
    };
    kurtosis => |x| {
        let n = x.len() as f64;
        let sum = standardized(x, 4, 4)?;
        let scale = n * (n + 1.0) / ((n - 1.0) * (n - 2.0) * (n - 3.0));
        Ok(scale * sum - 3.0 * (n - 1.0).powi(2) / ((n - 2.0) * (n - 3.0)))
    };
    skewness => |x| {
        let n = x.len() as f64;
        Ok(standardized(x, 3, 3)? * n / ((n - 1.0) * (n - 2.0)))
    };
    median_of => median;
    mode_of => mode;
    minimum => |x| Ok(x.iter().copied().reduce(f64::min).unwrap_or(0.0));
    maximum => |x| Ok(x.iter().copied().reduce(f64::max).unwrap_or(0.0));
    deviation_s => |x| Ok(variance_s(x)?.sqrt());
    deviation_p => |x| Ok(variance_p(x)?.sqrt());
    variance_of_sample => variance_s;
    variance_of_population => variance_p;
}

fn mean(x: &mut [f64]) -> Eval<f64> {
    if x.is_empty() {
        return fails(ExcelError::Div0);
    }
    Ok(x.iter().sum::<f64>() / x.len() as f64)
}

/// The sum of the squared distances from the mean.
fn spread(x: &mut [f64]) -> Eval<f64> {
    let center = mean(x)?;
    Ok(x.iter().map(|value| (value - center).powi(2)).sum())
}

pub(crate) fn variance_s(x: &mut [f64]) -> Eval<f64> {
    if x.len() < 2 {
        return fails(ExcelError::Div0);
    }
    Ok(spread(x)? / (x.len() - 1) as f64)
}

pub(crate) fn variance_p(x: &mut [f64]) -> Eval<f64> {
    Ok(spread(x)? / x.len() as f64)
}

/// The sum of a power of the distances from the mean in standard deviations.
fn standardized(x: &mut [f64], exponent: i32, least: usize) -> Eval<f64> {
    let deviation = variance_s(x)?.sqrt();
    if x.len() < least || deviation == 0.0 {
        return fails(ExcelError::Div0);
    }
    let center = mean(x)?;
    Ok(x.iter()
        .map(|value| ((value - center) / deviation).powi(exponent))
        .sum())
}

fn positive(x: &[f64]) -> Eval<()> {
    if x.is_empty() || x.iter().any(|value| *value <= 0.0) {
        return fails(ExcelError::Num);
    }
    Ok(())
}

pub(crate) fn median(x: &mut [f64]) -> Eval<f64> {
    if x.is_empty() {
        return fails(ExcelError::Num);
    }
    x.sort_by(f64::total_cmp);
    let half = x.len() / 2;
    Ok(if x.len() % 2 == 1 {
        x[half]
    } else {
        (x[half - 1] + x[half]) / 2.0
    })
}

/// The number that occurs most, and of several the one that comes first.
pub(crate) fn mode(x: &mut [f64]) -> Eval<f64> {
    let mut order: Vec<(f64, usize)> = x.iter().copied().zip(0..).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<(usize, usize, f64)> = None;
    for run in order.chunk_by(|a, b| a.0 == b.0) {
        let (count, (value, first)) = (run.len(), run[0]);
        let better = best.is_none_or(|(most, at, _)| count > most || (count == most && first < at));
        if count > 1 && better {
            best = Some((count, first, value));
        }
    }
    match best {
        Some((_, _, value)) => Ok(value),
        None => fails(ExcelError::Na),
    }
}

/// The functions that sort their numbers and take one from a position.
#[derive(Clone, Copy)]
pub(crate) enum Ranked {
    Large,
    Small,
    PercentileInclusive,
    PercentileExclusive,
    QuartileInclusive,
    QuartileExclusive,
}

impl Ranked {
    pub(crate) fn pick(self, x: &mut [f64], k: f64) -> Eval<f64> {
        if x.is_empty() {
            return fails(ExcelError::Num);
        }
        x.sort_by(f64::total_cmp);
        let count = x.len() as f64;
        let position = match self {
            Self::Small => k.ceil() - 1.0,
            Self::Large => count - k.ceil(),
            Self::PercentileInclusive if (0.0..=1.0).contains(&k) => k * (count - 1.0),
            Self::PercentileExclusive if k > 0.0 && k < 1.0 => k * (count + 1.0) - 1.0,
            Self::QuartileInclusive => {
                return Self::PercentileInclusive.pick(x, k.trunc() / 4.0);
            }
            Self::QuartileExclusive => {
                return Self::PercentileExclusive.pick(x, k.trunc() / 4.0);
            }
            _ => return fails(ExcelError::Num),
        };
        if !(0.0..=count - 1.0).contains(&position) {
            return fails(ExcelError::Num);
        }
        let low = x[position as usize];
        let high = x.get(position as usize + 1).copied().unwrap_or(low);
        Ok(low + (high - low) * position.fract())
    }
}

fn ranked(args: &Args<'_, '_>, kind: Ranked) -> Eval<Operand> {
    let mut numbers = numbers_of(args, &args.list[..1])?;
    number(kind.pick(&mut numbers, args.num(1)?)?)
}

pub(crate) fn large(args: &Args<'_, '_>) -> Eval<Operand> {
    ranked(args, Ranked::Large)
}

pub(crate) fn small(args: &Args<'_, '_>) -> Eval<Operand> {
    ranked(args, Ranked::Small)
}

pub(crate) fn percentile_inc(args: &Args<'_, '_>) -> Eval<Operand> {
    ranked(args, Ranked::PercentileInclusive)
}

pub(crate) fn quartile_inc(args: &Args<'_, '_>) -> Eval<Operand> {
    ranked(args, Ranked::QuartileInclusive)
}

pub(crate) fn trimmed_mean(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut numbers = numbers_of(args, &args.list[..1])?;
    let share = args.num(1)?;
    if !(0.0..1.0).contains(&share) || numbers.is_empty() {
        return fails(ExcelError::Num);
    }
    numbers.sort_by(f64::total_cmp);
    let cut = (numbers.len() as f64 * share / 2.0).floor() as usize;
    let kept = numbers.len() - cut;
    number(mean(&mut numbers[cut..kept])?)
}

fn rank_of(args: &Args<'_, '_>, average: bool) -> Eval<Operand> {
    let value = args.num(0)?;
    let numbers = numbers_of(args, &args.list[1..2])?;
    let ascending = args.num_or(2, 0.0)? != 0.0;
    let ahead = |other: &&f64| {
        if ascending {
            **other < value
        } else {
            **other > value
        }
    };
    let better = numbers.iter().filter(ahead).count() as f64;
    let equal = numbers.iter().filter(|other| **other == value).count() as f64;
    if equal == 0.0 {
        return fails(ExcelError::Na);
    }
    let shift = if average { (equal - 1.0) / 2.0 } else { 0.0 };
    number(better + 1.0 + shift)
}

pub(crate) fn rank(args: &Args<'_, '_>) -> Eval<Operand> {
    rank_of(args, false)
}

pub(crate) fn rank_average(args: &Args<'_, '_>) -> Eval<Operand> {
    rank_of(args, true)
}

/// Collects numbers where a text is 0 and a truth value is 0 or 1, for the
/// functions with a name that ends in `A`.
fn sample_a(args: &Args<'_, '_>, statistic: fn(&mut [f64]) -> Eval<f64>) -> Eval<Operand> {
    let mut numbers = Vec::new();
    for operand in args.list {
        if let Operand::Value(value) = operand {
            numbers.push(to_number(value, args.env.dates())?);
            continue;
        }
        args.env.each(operand, &mut |value, times| {
            let value = match value {
                Value::Number(number) => *number,
                Value::Bool(flag) => f64::from(u8::from(*flag)),
                Value::Error(error) => return fails(*error),
                Value::Text(_) => 0.0,
                Value::Empty | Value::Array(_) => return Ok(()),
            };
            args.env.reserve(times, 1)?;
            numbers.extend((0..times).map(|_| value));
            Ok(())
        })?;
    }
    number(statistic(&mut numbers)?)
}

pub(crate) fn average_a(args: &Args<'_, '_>) -> Eval<Operand> {
    sample_a(args, mean)
}

pub(crate) fn minimum_a(args: &Args<'_, '_>) -> Eval<Operand> {
    sample_a(args, |x| {
        Ok(x.iter().copied().reduce(f64::min).unwrap_or(0.0))
    })
}

pub(crate) fn maximum_a(args: &Args<'_, '_>) -> Eval<Operand> {
    sample_a(args, |x| {
        Ok(x.iter().copied().reduce(f64::max).unwrap_or(0.0))
    })
}

pub(crate) fn deviation_a(args: &Args<'_, '_>) -> Eval<Operand> {
    sample_a(args, |x| Ok(variance_s(x)?.sqrt()))
}

/// `COUNT`. A constant argument counts when it converts to a number.
pub(crate) fn count(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut count = 0.0;
    for operand in args.list {
        if matches!(operand, Operand::Value(_) | Operand::Missing) {
            count += f64::from(u8::from(
                to_number(operand.as_value(), args.env.dates()).is_ok(),
            ));
            continue;
        }
        args.env.each(operand, &mut |value, times| {
            if matches!(value, Value::Number(_)) {
                count += f64::from(times);
            }
            Ok(())
        })?;
    }
    number(count)
}

/// `COUNTA`. It counts each cell that is not blank, also one with an error.
pub(crate) fn count_a(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut count = 0.0;
    for operand in args.list {
        if operand.is_missing() {
            count += 1.0;
            continue;
        }
        args.env.each(operand, &mut |value, times| {
            if *value != Value::Empty {
                count += f64::from(times);
            }
            Ok(())
        })?;
    }
    number(count)
}

/// The sums over the pairs of two ranges where both cells hold a number.
struct Pairs {
    count: f64,
    mean_x: f64,
    mean_y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

fn pairs(args: &Args<'_, '_>, x: usize, y: usize) -> Eval<Pairs> {
    let (view_x, view_y) = (args.view(x)?, args.view(y)?);
    let size = u64::from(view_x.rows()) * u64::from(view_x.cols());
    if size != u64::from(view_y.rows()) * u64::from(view_y.cols()) {
        return fails(ExcelError::Na);
    }
    let same_shape = view_x.cols() == view_y.cols();
    let stored = view_x.stored_rows().max(view_y.stored_rows());
    let rows = if same_shape { stored } else { view_x.rows() };
    args.env.reserve(rows, view_x.cols())?;
    let mut found = Vec::new();
    for row in 0..rows {
        for col in 0..view_x.cols() {
            let index = u64::from(row) * u64::from(view_x.cols()) + u64::from(col);
            let row_y = (index / u64::from(view_y.cols())) as u32;
            let col_y = (index % u64::from(view_y.cols())) as u32;
            match (view_x.at(row, col)?, view_y.at(row_y, col_y)?) {
                (Value::Error(error), _) | (_, Value::Error(error)) => return fails(*error),
                (Value::Number(a), Value::Number(b)) => found.push((*a, *b)),
                _ => {}
            }
        }
    }
    let count = found.len() as f64;
    if found.is_empty() {
        return fails(ExcelError::Div0);
    }
    let mean_x = found.iter().map(|pair| pair.0).sum::<f64>() / count;
    let mean_y = found.iter().map(|pair| pair.1).sum::<f64>() / count;
    let sum = |term: &dyn Fn(f64, f64) -> f64| -> f64 {
        let terms = found
            .iter()
            .map(|pair| term(pair.0 - mean_x, pair.1 - mean_y));
        terms.sum()
    };
    Ok(Pairs {
        count,
        mean_x,
        mean_y,
        xx: sum(&|a, _| a * a),
        yy: sum(&|_, b| b * b),
        xy: sum(&|a, b| a * b),
    })
}

/// Divides, with `#DIV/0!` for a divisor of 0.
fn ratio(dividend: f64, divisor: f64) -> Eval<Operand> {
    if divisor == 0.0 {
        return fails(ExcelError::Div0);
    }
    number(dividend / divisor)
}

pub(crate) fn correlation(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 0, 1)?;
    ratio(pairs.xy, (pairs.xx * pairs.yy).sqrt())
}

pub(crate) fn determination(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 0, 1)?;
    ratio(pairs.xy * pairs.xy, pairs.xx * pairs.yy)
}

pub(crate) fn covariance_p(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 0, 1)?;
    ratio(pairs.xy, pairs.count)
}

pub(crate) fn covariance_s(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 0, 1)?;
    ratio(pairs.xy, pairs.count - 1.0)
}

/// The first argument of `SLOPE` holds the y values.
pub(crate) fn slope(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 1, 0)?;
    ratio(pairs.xy, pairs.xx)
}

pub(crate) fn intercept(args: &Args<'_, '_>) -> Eval<Operand> {
    let pairs = pairs(args, 1, 0)?;
    ratio(pairs.mean_y * pairs.xx - pairs.xy * pairs.mean_x, pairs.xx)
}

pub(crate) fn forecast(args: &Args<'_, '_>) -> Eval<Operand> {
    let x = args.num(0)?;
    let pairs = pairs(args, 2, 1)?;
    ratio(
        pairs.mean_y * pairs.xx + pairs.xy * (x - pairs.mean_x),
        pairs.xx,
    )
}

/// The integral of the normal density up to `z`.
///
/// It uses the series of the error function near 0 and its continued fraction
/// farther out. Both reach the precision of `f64`.
fn normal_cumulative(z: f64) -> f64 {
    let x = z.abs() / std::f64::consts::SQRT_2;
    let density = (-x * x).exp() / std::f64::consts::PI.sqrt();
    let upper = if x < 2.5 {
        let mut term = x;
        let mut sum = x;
        let mut n = 0.0;
        while term.abs() > sum.abs() * 1e-17 {
            n += 1.0;
            term *= 2.0 * x * x / (2.0 * n + 1.0);
            sum += term;
        }
        0.5 - density * sum
    } else {
        let fraction = (1..=60)
            .rev()
            .fold(x, |rest, n| x + f64::from(n) / 2.0 / rest);
        0.5 * density / fraction
    };
    if z > 0.0 { 1.0 - upper } else { upper }
}

pub(crate) fn normal(args: &Args<'_, '_>) -> Eval<Operand> {
    let (mean, deviation) = (args.num(1)?, args.num(2)?);
    if deviation <= 0.0 {
        return fails(ExcelError::Num);
    }
    let z = (args.num(0)? - mean) / deviation;
    number(if args.flag_or(3, false)? {
        normal_cumulative(z)
    } else {
        (-z * z / 2.0).exp() / (deviation * (2.0 * std::f64::consts::PI).sqrt())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_normal_integral_agrees_with_published_values() {
        for (z, expected) in [
            (0.0, 0.5),
            (1.0, 0.841_344_746_068_542_9),
            (-1.0, 0.158_655_253_931_457_05),
            (1.96, 0.975_002_104_851_779_5),
            (-3.0, 0.001_349_898_031_630_094_6),
            (-3.6, 0.000_159_108_590_157_534_1),
            (-6.0, 9.865_876_450_376_946e-10),
        ] {
            let actual = normal_cumulative(z);
            assert!((actual / expected - 1.0).abs() < 1e-13, "{z}: {actual}");
        }
    }
}
