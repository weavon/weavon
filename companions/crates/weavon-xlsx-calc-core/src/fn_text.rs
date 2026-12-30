use crate::coerce::{parse_plain, to_number};
use crate::criteria::Pattern;
use crate::eval::{Eval, MAX_TEXT, Stop, number};
use crate::fn_math::{Rounding, round_to};
use crate::number_format::{Format, group_digits};
use crate::operand::{Args, Operand};
use crate::value::{ExcelError, Value};

fn fails<T>(error: ExcelError) -> Eval<T> {
    Err(Stop::Error(error))
}

/// Excel counts the UTF-16 units of a text, so one emoji has the length 2.
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn count_units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Reads a number of characters that cannot be negative.
fn count(args: &Args<'_, '_>, index: usize) -> Eval<usize> {
    let count = args.num_or(index, 1.0)?.trunc();
    if count < 0.0 {
        return fails(ExcelError::Value);
    }
    Ok(count.min(MAX_TEXT as f64) as usize)
}

/// Reads a position that counts from 1, and returns it from 0.
fn position(args: &Args<'_, '_>, index: usize) -> Eval<usize> {
    match count(args, index)? {
        0 => fails(ExcelError::Value),
        position => Ok(position - 1),
    }
}

fn slice(args: &Args<'_, '_>, text: &[u16]) -> Eval<Operand> {
    args.env.text(String::from_utf16_lossy(text))
}

pub(crate) fn left(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = units(&args.text(0)?);
    let end = count(args, 1)?.min(text.len());
    slice(args, &text[..end])
}

pub(crate) fn right(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = units(&args.text(0)?);
    let start = text.len().saturating_sub(count(args, 1)?);
    slice(args, &text[start..])
}

pub(crate) fn mid(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = units(&args.text(0)?);
    let start = position(args, 1)?.min(text.len());
    let end = (start + count(args, 2)?).min(text.len());
    slice(args, &text[start..end])
}

pub(crate) fn replace(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = units(&args.text(0)?);
    let start = position(args, 1)?.min(text.len());
    let end = (start + count(args, 2)?).min(text.len());
    let mut result = String::from_utf16_lossy(&text[..start]);
    result.push_str(&args.text(3)?);
    result.push_str(&String::from_utf16_lossy(&text[end..]));
    args.env.text(result)
}

pub(crate) fn length(args: &Args<'_, '_>) -> Eval<Operand> {
    number(count_units(&args.text(0)?) as f64)
}

/// `FIND` with `exact` set, and `SEARCH` without it.
fn locate(args: &Args<'_, '_>, exact: bool) -> Eval<Operand> {
    let (wanted, text) = (args.text(0)?, args.text(1)?);
    let start = if args.len() > 2 {
        position(args, 2)?
    } else {
        0
    };
    let symbols: Vec<char> = text.chars().collect();
    let mut skipped = 0;
    let mut first = 0;
    while skipped < start {
        let Some(symbol) = symbols.get(first) else {
            return fails(ExcelError::Value);
        };
        skipped += symbol.len_utf16();
        first += 1;
    }
    args.env.spend(symbols.len() as u64)?;
    let found = if exact {
        let rest: String = symbols[first..].iter().collect();
        rest.find(&*wanted)
            .map(|byte| first + rest[..byte].chars().count())
    } else {
        Pattern::new(&wanted).find(&Pattern::folded(&text), first)
    };
    match found {
        Some(at) => {
            let before = symbols[..at].iter().map(|symbol| symbol.len_utf16());
            number(before.sum::<usize>() as f64 + 1.0)
        }
        None => fails(ExcelError::Value),
    }
}

pub(crate) fn find(args: &Args<'_, '_>) -> Eval<Operand> {
    locate(args, true)
}

pub(crate) fn search(args: &Args<'_, '_>) -> Eval<Operand> {
    locate(args, false)
}

pub(crate) fn substitute(args: &Args<'_, '_>) -> Eval<Operand> {
    let (text, old, new) = (args.text(0)?, args.text(1)?, args.text(2)?);
    let instance = if args.len() > 3 {
        match args.num(3)?.trunc() {
            chosen if chosen >= 1.0 => Some(chosen as usize),
            _ => return fails(ExcelError::Value),
        }
    } else {
        None
    };
    if old.is_empty() {
        return args.env.text(text.into_owned());
    }
    let mut result = String::new();
    let mut rest = &*text;
    let mut seen = 0;
    while let Some(at) = rest.find(&*old) {
        seen += 1;
        result.push_str(&rest[..at]);
        let chosen = instance.is_none_or(|instance| instance == seen);
        result.push_str(if chosen { &new } else { &old });
        rest = &rest[at + old.len()..];
        if result.len() > MAX_TEXT * 4 {
            return fails(ExcelError::Value);
        }
    }
    result.push_str(rest);
    args.env.text(result)
}

/// `TRIM` removes only the space character, and leaves one between words.
pub(crate) fn trim(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = args.text(0)?;
    let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
    args.env.text(words.join(" "))
}

pub(crate) fn clean(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = args.text(0)?;
    args.env
        .text(text.chars().filter(|symbol| *symbol >= ' ').collect())
}

pub(crate) fn upper(args: &Args<'_, '_>) -> Eval<Operand> {
    args.env.text(args.text(0)?.to_uppercase())
}

pub(crate) fn lower(args: &Args<'_, '_>) -> Eval<Operand> {
    args.env.text(args.text(0)?.to_lowercase())
}

pub(crate) fn proper(args: &Args<'_, '_>) -> Eval<Operand> {
    let mut result = String::new();
    let mut inside = false;
    for symbol in args.text(0)?.chars() {
        if inside {
            result.extend(symbol.to_lowercase());
        } else {
            result.extend(symbol.to_uppercase());
        }
        inside = symbol.is_alphabetic();
    }
    args.env.text(result)
}

pub(crate) fn exact(args: &Args<'_, '_>) -> Eval<Operand> {
    Ok(Operand::from(args.text(0)? == args.text(1)?))
}

/// Joins the values of the arguments from `first` on.
fn join(args: &Args<'_, '_>, first: usize, delimiter: &str, skip_empty: bool) -> Eval<Operand> {
    let mut result = String::new();
    let mut started = false;
    let mut add = |value: &Value| {
        let text = crate::coerce::to_text(value)?;
        if skip_empty && text.is_empty() {
            return Ok(());
        }
        if started {
            result.push_str(delimiter);
        }
        started = true;
        result.push_str(&text);
        if result.len() > MAX_TEXT * 4 {
            return fails(ExcelError::Value);
        }
        Ok(())
    };
    for operand in args.list.get(first..).unwrap_or(&[]) {
        if skip_empty || delimiter.is_empty() {
            args.env.each(operand, &mut |value, times| {
                args.env.spend(u64::from(times))?;
                (0..times).try_for_each(|_| add(value))
            })?;
            continue;
        }
        let view = args.env.view(operand)?;
        for row in 0..view.rows() {
            args.env.spend(u64::from(view.cols()))?;
            for col in 0..view.cols() {
                add(view.at(row, col)?)?;
            }
        }
    }
    args.env.text(result)
}

pub(crate) fn concat(args: &Args<'_, '_>) -> Eval<Operand> {
    join(args, 0, "", false)
}

pub(crate) fn text_join(args: &Args<'_, '_>) -> Eval<Operand> {
    let delimiter = args.text(0)?;
    join(args, 2, &delimiter, args.flag_or(1, true)?)
}

pub(crate) fn repeat(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = args.text(0)?;
    let count = args.num(1)?.trunc();
    if count < 0.0 || count * count_units(&text) as f64 > MAX_TEXT as f64 {
        return fails(ExcelError::Value);
    }
    let count = if text.is_empty() { 0 } else { count as usize };
    args.env.text(text.repeat(count))
}

/// The characters 128 to 159 of the Windows code page 1252. A code with no
/// character stands for itself.
const WINDOWS_1252: [u16; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

pub(crate) fn char_of(args: &Args<'_, '_>) -> Eval<Operand> {
    let code = args.num(0)?.trunc();
    if !(1.0..256.0).contains(&code) {
        return fails(ExcelError::Value);
    }
    let code = code as u16;
    let mapped = code
        .checked_sub(128)
        .and_then(|at| WINDOWS_1252.get(usize::from(at)));
    slice(args, &[mapped.copied().unwrap_or(code)])
}

pub(crate) fn code(args: &Args<'_, '_>) -> Eval<Operand> {
    let text = args.text(0)?;
    let Some(first) = text.encode_utf16().next() else {
        return fails(ExcelError::Value);
    };
    let mapped = WINDOWS_1252.iter().position(|unit| *unit == first);
    number(match mapped {
        Some(at) => at as f64 + 128.0,
        None if first < 256 => f64::from(first),
        None => 63.0,
    })
}

pub(crate) fn value(args: &Args<'_, '_>) -> Eval<Operand> {
    match args.value(0) {
        Value::Bool(_) => fails(ExcelError::Value),
        value => number(to_number(value, args.env.dates())?),
    }
}

pub(crate) fn number_value(args: &Args<'_, '_>) -> Eval<Operand> {
    let separator = |index: usize, default: char| -> Eval<char> {
        if !args.given(index) {
            return Ok(default);
        }
        let first = args.text(index)?.chars().next();
        first.ok_or(Stop::Error(ExcelError::Value))
    };
    let (decimal, group) = (separator(1, '.')?, separator(2, ',')?);
    let text: String = args
        .text(0)?
        .chars()
        .filter(|symbol| !symbol.is_whitespace())
        .collect();
    if text.is_empty() {
        return number(0.0);
    }
    match parse_plain(&text, decimal, group) {
        Some(value) => number(value),
        None => fails(ExcelError::Value),
    }
}

pub(crate) fn text(args: &Args<'_, '_>) -> Eval<Operand> {
    let pattern = args.text(1)?;
    let format = Format::parse(&pattern).ok_or(Stop::Error(ExcelError::Value))?;
    let dates = args.env.dates();
    let value = match args.value(0) {
        Value::Empty => Value::Number(0.0),
        Value::Text(text) => match crate::coerce::parse_number(text, dates) {
            Some(number) => Value::Number(number),
            None => Value::Text(text.clone()),
        },
        other => other.clone(),
    };
    args.env.text(match value {
        Value::Number(number) => format
            .number(number, dates)
            .ok_or(Stop::Error(ExcelError::Value))?,
        Value::Text(text) => format.text(&text),
        other => crate::coerce::to_text(&other)?.into_owned(),
    })
}

pub(crate) fn fixed(args: &Args<'_, '_>) -> Eval<Operand> {
    let decimals = args.int_or(1, 2)?;
    if decimals > 127 {
        return fails(ExcelError::Value);
    }
    let rounded = round_to(args.num(0)?, decimals, Rounding::Nearest);
    let text = if decimals >= 0 {
        format!("{:.*}", decimals as usize, rounded.abs())
    } else {
        format!("{:.0}", rounded.abs())
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let whole = if args.flag_or(2, false)? {
        whole.to_owned()
    } else {
        group_digits(whole)
    };
    let sign = if rounded < 0.0 { "-" } else { "" };
    let point = if fraction.is_empty() { "" } else { "." };
    args.env.text(format!("{sign}{whole}{point}{fraction}"))
}

/// `T`. A value that is not a text becomes an empty text.
pub(crate) fn t(args: &Args<'_, '_>) -> Eval<Operand> {
    match args.value(0) {
        Value::Text(text) => args.env.text(text.clone()),
        _ => args.env.text(String::new()),
    }
}

/// `TEXTAFTER` with `after` set, and `TEXTBEFORE` without it.
fn split_at_delimiter(args: &Args<'_, '_>, after: bool) -> Eval<Operand> {
    let (text, delimiter) = (args.text(0)?, args.text(1)?);
    let instance = args.num_or(2, 1.0)?.trunc();
    let fold = args.num_or(3, 0.0)? != 0.0;
    let match_end = args.num_or(4, 0.0)? != 0.0;
    if instance == 0.0 {
        return fails(ExcelError::Value);
    }
    let folded = |text: &str| -> Vec<char> {
        if fold {
            Pattern::folded(text)
        } else {
            text.chars().collect()
        }
    };
    let (symbols, wanted) = (folded(&text), folded(&delimiter));
    args.env
        .spend(symbols.len() as u64 * (wanted.len() as u64 + 1))?;
    let mut hits = Vec::new();
    let mut at = 0;
    while !wanted.is_empty() && at + wanted.len() <= symbols.len() {
        if symbols[at..].starts_with(&wanted) {
            hits.push((at, at + wanted.len()));
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    if wanted.is_empty() {
        hits.push(if instance > 0.0 {
            (0, 0)
        } else {
            (symbols.len(), symbols.len())
        });
    } else if match_end && instance > 0.0 {
        hits.push((symbols.len(), symbols.len()));
    } else if match_end {
        hits.insert(0, (0, 0));
    }
    let position = if instance > 0.0 {
        instance - 1.0
    } else {
        hits.len() as f64 + instance
    };
    let hit = if position >= 0.0 {
        hits.get(position as usize)
    } else {
        None
    };
    match hit {
        Some((start, end)) => {
            let original = text.chars();
            args.env.text(if after {
                original.skip(*end).collect()
            } else {
                original.take(*start).collect()
            })
        }
        None if args.given(5) => Ok(args.operand(5).clone()),
        None => fails(ExcelError::Na),
    }
}

pub(crate) fn text_after(args: &Args<'_, '_>) -> Eval<Operand> {
    split_at_delimiter(args, true)
}

pub(crate) fn text_before(args: &Args<'_, '_>) -> Eval<Operand> {
    split_at_delimiter(args, false)
}
