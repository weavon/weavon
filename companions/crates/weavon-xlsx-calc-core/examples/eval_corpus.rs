//! Evaluates each formula of real workbooks and compares it with the value that
//! Excel saved for the cell.
//!
//! `tools/dump_workbooks_tsv.py` makes the input files. Run it with:
//!
//! ```text
//! eval_corpus [--jobs N] [--show N] [--control] DUMP.tsv...
//! ```
//!
//! Two passes run for each workbook. The isolated pass gives each formula the
//! values that Excel saved for its precedents. The recalculation pass starts
//! from the constants alone. `--control` changes each saved value first, so a
//! correct comparison reports no agreement at all.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use weavon_xlsx_calc_core::{
    ArrayKind, CalcRefusal, CellPos, DateSystem, Engine, ExcelError, FormulaId, FormulaProbe,
    HiddenBy, SheetId, Value, Workbook,
};

const TOLERANCE: f64 = 1e-9;

/// A formula of the workbook and the values that Excel saved for its cells.
struct Expected {
    sheet: SheetId,
    cell: CellPos,
    /// The rows of an array formula. Another formula has one row with one cell.
    saved: Vec<Vec<Option<Value>>>,
    is_array: bool,
    /// The formula is in the part of the workbook that an earlier audit read.
    prior: bool,
    text: String,
}

struct Case {
    book: Workbook,
    sheets: Vec<String>,
    formulas: Vec<Expected>,
}

#[derive(Default)]
struct Tally {
    counts: BTreeMap<String, u64>,
    examples: BTreeMap<String, Vec<String>>,
}

impl Tally {
    fn add(&mut self, key: &str, count: u64) {
        *self.counts.entry(key.to_owned()).or_default() += count;
    }

    fn merge(&mut self, other: Self, show: usize) {
        for (key, count) in other.counts {
            self.add(&key, count);
        }
        for (key, lines) in other.examples {
            let kept = self.examples.entry(key).or_default();
            kept.extend(lines);
            kept.truncate(show);
        }
    }
}

fn unescape(field: &str) -> String {
    let mut text = String::with_capacity(field.len());
    let mut symbols = field.chars();
    while let Some(symbol) = symbols.next() {
        text.push(match symbol {
            '\\' => match symbols.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                _ => '\\',
            },
            other => other,
        });
    }
    text
}

fn read_value(kind: &str, text: &str) -> Result<Option<Value>, Box<dyn Error>> {
    Ok(Some(match kind {
        "-" => return Ok(None),
        "n" => Value::Number(text.parse()?),
        "b" => Value::Bool(text == "1"),
        "e" => Value::Error(ExcelError::from_code(text).ok_or("unknown error value")?),
        _ => Value::Text(unescape(text)),
    }))
}

fn load(path: &PathBuf) -> Result<Case, Box<dyn Error>> {
    let source = fs::read_to_string(path)?;
    let mut book = Workbook::new();
    let mut sheets = Vec::new();
    let mut sheet = None;
    let mut formulas: Vec<Expected> = Vec::new();
    let mut shared: HashMap<String, FormulaId> = HashMap::new();
    let mut saved: HashMap<(SheetId, CellPos), Value> = HashMap::new();
    for line in source.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let field = |index: usize| fields.get(index).copied().ok_or("short record");
        let cell = || -> Result<CellPos, Box<dyn Error>> {
            Ok(CellPos::new(field(1)?.parse()?, field(2)?.parse()?))
        };
        match field(0)? {
            "W" if field(1)? == "1" => book.set_date_system(DateSystem::Excel1904),
            "S" => {
                let name = unescape(field(1)?);
                sheet = Some(book.add_sheet(&name));
                sheets.push(name);
                shared.clear();
            }
            "H" => {
                let by = if field(2)? == "filter" {
                    HiddenBy::Filter
                } else {
                    HiddenBy::User
                };
                book.hide_row(sheet.ok_or("no sheet")?, field(1)?.parse()?, by);
            }
            "V" => {
                let sheet = sheet.ok_or("no sheet")?;
                if let Some(value) = read_value(field(3)?, field(4)?)? {
                    saved.insert((sheet, cell()?), value.clone());
                    book.set_value(sheet, cell()?, value);
                }
            }
            "F" => {
                let (sheet, cell) = (sheet.ok_or("no sheet")?, cell()?);
                let value = read_value(field(4)?, field(5)?)?;
                if let Some(value) = &value {
                    saved.insert((sheet, cell), value.clone());
                }
                let mut size = CellPos::new(0, 0);
                let mut text = unescape(fields.last().copied().unwrap_or(""));
                match field(6)? {
                    "N" => {
                        book.set_formula(sheet, cell, &text);
                    }
                    "M" => {
                        let id = book.set_formula(sheet, cell, &text);
                        shared.insert(field(7)?.to_owned(), id);
                    }
                    "C" => {
                        let id = shared
                            .get(field(7)?)
                            .ok_or("shared formula with no master")?;
                        book.share_formula(sheet, cell, *id);
                        text = format!("shared formula {}", field(7)?);
                    }
                    "A" | "X" => {
                        let (first, last) =
                            field(7)?.split_once(':').unwrap_or((field(7)?, field(7)?));
                        let first = CellPos::parse(first).ok_or("bad range")?;
                        let last = CellPos::parse(last).ok_or("bad range")?;
                        if first != cell || last.row < first.row || last.col < first.col {
                            return Err("invalid array bounds".into());
                        }
                        size = CellPos::new(last.row - first.row, last.col - first.col);
                        let dynamic = field(6)? == "X";
                        let kind = if dynamic {
                            ArrayKind::Dynamic
                        } else {
                            ArrayKind::Fixed
                        };
                        book.set_array_formula(sheet, first, last, &text, kind)?;
                    }
                    _ => return Err("unknown formula kind".into()),
                }
                formulas.push(Expected {
                    sheet,
                    cell,
                    saved: vec![vec![None; size.col as usize + 1]; size.row as usize + 1],
                    is_array: matches!(field(6)?, "A" | "X"),
                    prior: field(3)? == "1",
                    text,
                });
            }
            "N" => {
                let index: Option<usize> = field(1)?.parse().ok();
                let scope = index.and_then(|index| book.sheet_id(index));
                book.define_name(&unescape(field(2)?), scope, &unescape(field(3)?));
            }
            _ => {}
        }
    }
    if formulas.is_empty() {
        return Err("no formulas to compare".into());
    }
    for formula in &mut formulas {
        for (row, cells) in (formula.cell.row..).zip(&mut formula.saved) {
            for (col, value) in (formula.cell.col..).zip(cells) {
                let pos = CellPos::new(row, col);
                *value = saved.get(&(formula.sheet, pos)).cloned();
                if value.is_none() {
                    return Err(format!("missing comparison value at {pos}").into());
                }
            }
        }
    }
    Ok(Case {
        book,
        sheets,
        formulas,
    })
}

/// Changes a value so that no correct result can agree with it.
fn corrupt(value: &Value) -> Value {
    match value {
        Value::Number(number) => Value::Number(number + number.abs() * 1e-6 + 1.0),
        Value::Bool(flag) => Value::Bool(!flag),
        Value::Error(ExcelError::Null) => Value::Error(ExcelError::Num),
        Value::Error(_) => Value::Error(ExcelError::Null),
        other => Value::Text(format!("{other:?}!")),
    }
}

/// Names the way in which two values agree, or the way in which they differ.
fn compare(actual: &Value, saved: &Value) -> (bool, &'static str) {
    match (actual, saved) {
        (Value::Number(a), Value::Number(b)) => {
            let distance = (a - b).abs();
            if a == b {
                (true, "number, all bits")
            } else if distance <= b.abs() * TOLERANCE {
                (true, "number, relative 1e-9")
            } else if distance <= TOLERANCE {
                (true, "number, absolute 1e-9")
            } else {
                (false, "number")
            }
        }
        (Value::Text(a), Value::Text(b)) => (a == b, "text"),
        (Value::Bool(a), Value::Bool(b)) => (a == b, "truth value"),
        (Value::Error(a), Value::Error(b)) => (a == b, "error value"),
        (Value::Error(_), _) => (false, "error instead of a value"),
        (_, Value::Error(_)) => (false, "value instead of an error"),
        _ => (false, "type"),
    }
}

fn cause(refusal: &CalcRefusal) -> String {
    let own = matches!(refusal, CalcRefusal::Precedent { .. });
    let kind = match refusal.root_cause() {
        CalcRefusal::UnsupportedFunction { name } | CalcRefusal::Volatile { name } => name.clone(),
        CalcRefusal::StructuredReference { .. } => "table reference".to_owned(),
        CalcRefusal::R1c1Reference => "INDIRECT with R1C1".to_owned(),
        CalcRefusal::ExternalReference => "external workbook".to_owned(),
        CalcRefusal::Malformed { .. } => "syntax".to_owned(),
        other => format!("{other:?}"),
    };
    let place = if own { "precedent" } else { "formula" };
    format!("refused, {place}: {kind}")
}

/// Adds the result of one formula to the tally.
fn record(
    tally: &mut Tally,
    case: &Case,
    formula: &Expected,
    result: Result<Value, CalcRefusal>,
    control: bool,
) {
    let (key, detail) = match result {
        Err(refusal) => (cause(&refusal), refusal.to_string()),
        Ok(value) => {
            let rows = match value {
                Value::Array(rows) => rows,
                single => vec![vec![single]],
            };
            let same_shape = rows.len() == formula.saved.len()
                && rows
                    .iter()
                    .zip(&formula.saved)
                    .all(|(a, b)| a.len() == b.len());
            let mut key = (!same_shape).then_some((false, "array dimensions"));
            let mut detail = String::new();
            for (actual, saved) in rows.iter().flatten().zip(formula.saved.iter().flatten()) {
                let Some(saved) = saved else {
                    key = Some((false, "no saved value"));
                    break;
                };
                let changed;
                let saved = if control {
                    changed = corrupt(saved);
                    &changed
                } else {
                    saved
                };
                let (same, kind) = compare(actual, saved);
                if key.is_none_or(|(agrees, _)| agrees) {
                    key = Some((same, kind));
                    detail = format!("got {actual:?}, saved {saved:?}");
                }
            }
            let (same, kind) = key.unwrap_or((false, "no result"));
            (
                format!("{}: {kind}", if same { "agrees" } else { "DIFFERS" }),
                detail,
            )
        }
    };
    tally.add(&key, 1);
    if !key.starts_with("agrees") && tally.examples.get(&key).is_none_or(|lines| lines.len() < 2) {
        let sheet = &case.sheets[case.sheet_index(formula.sheet)];
        let mut line = format!("{sheet}!{}  {detail}  =", formula.cell);
        line.extend(
            formula
                .text
                .chars()
                .take(160)
                .map(|c| if c == '\n' { ' ' } else { c }),
        );
        tally.examples.entry(key).or_default().push(line);
    }
}

impl Case {
    fn sheet_index(&self, sheet: SheetId) -> usize {
        (0..self.sheets.len())
            .find(|index| self.book.sheet_id(*index) == Some(sheet))
            .unwrap_or(0)
    }
}

/// Runs both passes. The results are the isolated pass over all formulas and
/// over the part of the earlier audit, and the same for the recalculation.
fn run(case: &Case, control: bool) -> [Tally; 4] {
    let mut tallies = <[Tally; 4]>::default();
    let mut isolated = FormulaProbe::new(case.book.clone());
    for formula in &case.formulas {
        let blank = |value: &Option<Value>| value.clone().unwrap_or(Value::Empty);
        let rows: Vec<Vec<Value>> = formula
            .saved
            .iter()
            .map(|row| row.iter().map(blank).collect())
            .collect();
        let single = rows.first().and_then(|row| row.first()).cloned();
        let value = match single {
            Some(value) if !formula.is_array => value,
            _ => Value::Array(rows),
        };
        isolated.assume(formula.sheet, formula.cell, value);
    }
    let mut full = Engine::new(case.book.clone());
    for formula in &case.formulas {
        let alone = isolated
            .evaluate_again(formula.sheet, formula.cell)
            .unwrap_or(Err(CalcRefusal::Cycle));
        let last = CellPos::new(
            formula.cell.row + formula.saved.len() as u32 - 1,
            formula.cell.col + formula.saved[0].len() as u32 - 1,
        );
        let cells = (formula.cell.row..=last.row).map(|row| {
            let row = (formula.cell.col..=last.col).map(|col| CellPos::new(row, col));
            row.map(|cell| full.value(formula.sheet, cell)).collect()
        });
        let recalculated = cells.collect::<Result<Vec<_>, _>>().map(Value::Array);
        for (pass, result) in [alone, recalculated].into_iter().enumerate() {
            if formula.prior {
                record(
                    &mut tallies[pass * 2 + 1],
                    case,
                    formula,
                    result.clone(),
                    control,
                );
            }
            record(&mut tallies[pass * 2], case, formula, result, control);
        }
    }
    tallies
}

fn share(tally: &Tally, prefix: &str) -> u64 {
    let counts = tally.counts.iter();
    counts
        .filter(|(key, _)| key.starts_with(prefix))
        .map(|(_, count)| count)
        .sum()
}

fn main() -> Result<(), Box<dyn Error>> {
    let (mut jobs, mut show, mut control) = (2, 6, false);
    let mut paths = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--jobs" => jobs = arguments.next().ok_or("--jobs needs a number")?.parse()?,
            "--show" => show = arguments.next().ok_or("--show needs a number")?.parse()?,
            "--control" => control = true,
            _ => paths.push(PathBuf::from(argument)),
        }
    }
    if jobs == 0 || paths.is_empty() {
        return Err("supply a workbook and a positive job count".into());
    }
    let queue = Mutex::new(paths.iter().collect::<Vec<_>>());
    let totals = Mutex::new((<[Tally; 4]>::default(), BTreeMap::new(), Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(paths.len()) {
            scope.spawn(|| {
                while let Some(path) = queue.lock().ok().and_then(|mut queue| queue.pop()) {
                    let name = path.file_stem().unwrap_or_default().to_string_lossy();
                    let outcome = load(path).map(|case| run(&case, control));
                    let Ok(mut totals) = totals.lock() else {
                        return;
                    };
                    match outcome {
                        Ok(tallies) => {
                            let mut line = String::new();
                            for tally in [&tallies[0], &tallies[2]] {
                                for prefix in ["", "agrees", "DIFFERS", "refused"] {
                                    let _ = write!(line, "{:>8}", share(tally, prefix));
                                }
                                line.push_str("  |");
                            }
                            totals.1.insert(name.to_string(), line);
                            let sums = totals.0.iter_mut();
                            for (sum, mut tally) in sums.zip(tallies) {
                                for lines in tally.examples.values_mut() {
                                    lines
                                        .iter_mut()
                                        .for_each(|line| *line = format!("{name} {line}"));
                                }
                                sum.merge(tally, show);
                            }
                        }
                        Err(error) => totals.2.push(format!("{name}: {error}")),
                    }
                }
            });
        }
    });
    let (tallies, workbooks, failures) = totals.into_inner()?;
    if !failures.is_empty() {
        return Err(failures.join("; ").into());
    }
    if workbooks.len() != paths.len() {
        return Err("duplicate or missing workbook".into());
    }
    println!("workbook: formulas, agrees, differs, refused (isolated | recalculated)");
    for (name, line) in &workbooks {
        println!("{name:<40}{line}");
    }
    let titles = [
        "isolated, all formulas",
        "isolated, first 400,000 cells of each sheet",
        "recalculated, all formulas",
        "recalculated, first 400,000 cells of each sheet",
    ];
    for (title, tally) in titles.iter().zip(&tallies) {
        println!(
            "\n== {title}: {} formulas, {} workbooks",
            share(tally, ""),
            workbooks.len()
        );
        println!(
            "  {:>8}  evaluated",
            share(tally, "agrees") + share(tally, "DIFFERS")
        );
        for prefix in ["agrees", "DIFFERS", "refused"] {
            println!("  {:>8}  {prefix}", share(tally, prefix));
        }
        for (key, count) in &tally.counts {
            println!("    {count:>8}  {key}");
        }
    }
    for (title, tally) in [("isolated", &tallies[0]), ("recalculated", &tallies[2])] {
        for (key, lines) in &tally.examples {
            println!("\n-- {title}, {key}");
            lines.iter().for_each(|line| println!("   {line}"));
        }
    }
    if control && tallies.iter().any(|tally| share(tally, "agrees") != 0) {
        return Err("a changed comparison value still matched".into());
    }
    Ok(())
}
