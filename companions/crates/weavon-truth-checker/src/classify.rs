//! Decides which columns can be added.
//!
//! A column is [`ColumnAdditivity::Additive`] only when its header, its cells
//! or the unit line of the table prove it. All other columns cannot be added,
//! and that includes a column with no evidence.

use crate::number::{CellValue, Mark, Printed};
use crate::period::{Mentions, is_only_a_period};
use crate::table::{HeaderCell, Table};
use crate::unit::{CURRENCY_SIGNS, Currency, Unit};
use crate::words::{Label, has_any, has_phrase, words};

/// Whether the numbers of a column can be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ColumnAdditivity {
    /// Levels, such as money or counts.
    Additive,
    /// Shares, rates and ratios.
    Ratio,
    /// Changes in percent.
    PercentChange,
    /// Index levels with a base period.
    Index,
    /// Averages, medians, prices and other numbers that do not add.
    NonAdditive,
    /// No evidence. The checker does not add these numbers.
    #[default]
    Unknown,
}

/// Where the scale of a number is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleSource {
    /// Next to the number.
    Cell,
    /// In the column header.
    ColumnHeader,
    /// In the caption or unit line of the table.
    TableHeader,
    /// Nowhere. The number is in base units.
    DocumentDefault,
}

/// What the checker knows about a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ColumnProfile {
    /// The header texts above the column, from top to bottom.
    pub(crate) header: Vec<String>,
    pub(crate) period: Mentions,
    /// Whether the numbers can be added.
    pub(crate) additivity: ColumnAdditivity,
    /// The unit of a number with no unit sign of its own.
    pub(crate) unit: Unit,
    /// The power of ten that multiplies each number, for example 6.
    pub(crate) scale: i32,
    /// Where the scale is printed.
    pub(crate) scale_source: ScaleSource,
    /// Whether the numbers look like those of the columns that can be added.
    pub(crate) has_level_form: bool,
}

const PERCENT_WORDS: &[&str] = &["%", "percent", "pct", "percentage", "percentages"];
const CHANGE_WORDS: &[&str] = &[
    "change",
    "changes",
    "chg",
    "chng",
    "increase",
    "decrease",
    "difference",
    "variance",
    "delta",
    "δ",
];
const GROWTH_WORDS: &[&str] = &["growth", "yoy", "mom", "qoq", "inflation"];
const GROWTH_PHRASES: &[&str] = &[
    "y y",
    "m m",
    "q q",
    "year over year",
    "month over month",
    "quarter over quarter",
    "year on year",
    "month on month",
    "quarter on quarter",
    "over the year",
    "over the month",
];
const RATIO_WORDS: &[&str] = &[
    "rate",
    "rates",
    "ratio",
    "ratios",
    "eps",
    "roe",
    "roi",
    "roa",
    "roic",
    "share",
    "proportion",
    "margin",
    "margins",
    "yield",
    "yields",
    "utilization",
    "utilisation",
    "importance",
    "weight",
    "weights",
    "per",
    "multiple",
    "density",
    "intensity",
    "productivity",
    "prevalence",
    "incidence",
    "probability",
    "elasticity",
];
const INDEX_WORDS: &[&str] = &["index", "indexes", "indices", "deflator", "deflators"];
const NON_ADDITIVE_WORDS: &[&str] = &[
    "average",
    "averages",
    "avg",
    "mean",
    "means",
    "median",
    "medians",
    "minimum",
    "maximum",
    "min",
    "max",
    "std",
    "stdev",
    "coefficient",
    "coefficients",
    "standard",
    "confidence",
    "percentile",
    "quartile",
    "rank",
    "ranking",
    "score",
    "price",
    "prices",
    "chained",
    "age",
    "duration",
    "temperature",
    "code",
    "id",
    "naics",
    "sic",
];
/// Headers of columns that hold dates, not amounts.
const DATE_HEADERS: &[&str] = &["year", "fiscal year", "date"];
const LEVEL_PHRASES: &[&str] = &[
    "annual rate",
    "annual rates",
    "annualized rate",
    "annualised rate",
    "current prices",
    "current price",
];
const SCALE_WORDS: &[(&str, i32)] = &[
    ("thousand", 3),
    ("thousands", 3),
    ("000s", 3),
    ("million", 6),
    ("millions", 6),
    ("mn", 6),
    ("billion", 9),
    ("billions", 9),
    ("bn", 9),
    ("trillion", 12),
    ("trillions", 12),
];
const COUNT_WORDS: &[&str] = &[
    "number",
    "count",
    "counts",
    "units",
    "quantity",
    "employees",
    "employment",
    "persons",
    "people",
    "households",
    "establishments",
    "jobs",
    "shipments",
    "tons",
    "tonnes",
    "barrels",
    "gallons",
    "acres",
    "hectares",
    "headcount",
    "population",
];
const AMOUNT_WORDS: &[&str] = &[
    "amount",
    "amounts",
    "revenue",
    "revenues",
    "sales",
    "cost",
    "costs",
    "expenses",
    "expenditure",
    "expenditures",
    "spending",
    "assets",
    "liabilities",
    "receipts",
    "outlays",
    "exports",
    "imports",
];

fn point_unit(words: &[String]) -> Option<Unit> {
    if has_any(words, &["bp", "bps"]) || has_phrase(words, &["basis point", "basis points"]) {
        Some(Unit::BasisPoints)
    } else if has_any(words, &["pp", "ppt", "ppts"])
        || has_phrase(
            words,
            &[
                "percentage point",
                "percentage points",
                "percent point",
                "percent points",
            ],
        )
    {
        Some(Unit::PercentagePoints)
    } else {
        None
    }
}

/// Whether a row label names a rate, an average or an index.
pub(crate) fn is_non_additive_label(words: &[String]) -> bool {
    if point_unit(words).is_some() {
        return true;
    }
    let averages = &["average", "averages", "mean", "median", "medians", "avg"];
    [
        PERCENT_WORDS,
        RATIO_WORDS,
        INDEX_WORDS,
        GROWTH_WORDS,
        averages,
    ]
    .iter()
    .any(|list| has_any(words, list))
}

/// The unit in brackets at the end of a row label, such as `(thousands)`.
pub(crate) fn unit_in_label(label: &str) -> Option<String> {
    let (_, inside) = label.strip_suffix(')')?.rsplit_once('(')?;
    let level = read_level(inside, &words(inside))?;
    level.is_explicit.then(|| inside.trim().to_lowercase())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Level {
    unit: Option<Unit>,
    scale: Option<i32>,
    /// A currency or a scale word, not only a noun such as `sales`.
    is_explicit: bool,
}

/// The evidence in one text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Evidence {
    refusal: Option<ColumnAdditivity>,
    says_change: bool,
    says_percent: bool,
    points: Option<Unit>,
    base: Option<String>,
    level: Option<Level>,
}

impl Evidence {
    fn read(text: &str) -> Self {
        let mut words = words(text);
        for phrase in LEVEL_PHRASES {
            remove_phrase(&mut words, phrase);
        }
        let says_percent = has_any(&words, PERCENT_WORDS) || has_phrase(&words, &["per cent"]);
        let says_change = has_any(&words, CHANGE_WORDS);
        let says_growth = has_any(&words, GROWTH_WORDS) || has_phrase(&words, GROWTH_PHRASES);
        let base = index_base(text);
        let points = point_unit(&words);
        let refusal = if points.is_some() {
            Some(ColumnAdditivity::NonAdditive)
        } else if base.is_some() || has_any(&words, INDEX_WORDS) {
            Some(ColumnAdditivity::Index)
        } else if says_growth || says_percent && (says_change || has_any(&words, &["from"])) {
            Some(ColumnAdditivity::PercentChange)
        } else if has_any(&words, NON_ADDITIVE_WORDS)
            || has_phrase(&words, &["unit cost", "unit value"])
            || DATE_HEADERS.contains(&words.join(" ").as_str())
        {
            Some(ColumnAdditivity::NonAdditive)
        } else if says_percent
            || has_any(&words, RATIO_WORDS)
            || has_phrase(
                &words,
                &[
                    "p e",
                    "p b",
                    "return on equity",
                    "return on assets",
                    "return on investment",
                ],
            )
            || text.split_once('/').is_some_and(|(_, divisor)| {
                has_any(
                    &crate::words::words(divisor),
                    &["employee", "person", "unit", "customer", "share"],
                )
            })
        {
            Some(ColumnAdditivity::Ratio)
        } else {
            None
        };
        Self {
            refusal,
            says_change,
            says_percent,
            points,
            base,
            level: read_level(text, &words),
        }
    }
}

fn remove_phrase(words: &mut Vec<String>, phrase: &str) {
    let phrase: Vec<&str> = phrase.split(' ').collect();
    while let Some(start) = crate::words::find_phrase(words, &phrase).first().copied() {
        words.drain(start..start + phrase.len());
    }
}

/// Finds `1982-84` in `1982-84=100`.
fn index_base(text: &str) -> Option<String> {
    let (before, after) = text.split_once('=')?;
    let value: String = after
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let before = before.trim_end();
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit() || matches!(c, '-' | '–' | '/'))
        .last()?
        .0;
    let base = before.get(start..)?;
    (value == "100" && base.len() >= 4).then(|| base.to_owned())
}

fn read_level(text: &str, words: &[String]) -> Option<Level> {
    let currency = read_currency(text, words);
    let scale = read_scale(words).or_else(|| {
        (currency.is_some()
            && has_phrase(words, &["in dollars", "in euros", "in pounds", "in yen"]))
        .then_some(0)
    });
    let count = words
        .iter()
        .find(|word| COUNT_WORDS.contains(&word.as_str()));
    let amount = words
        .iter()
        .find(|word| AMOUNT_WORDS.contains(&word.as_str()));
    let unit = if let Some(currency) = currency {
        Some(Unit::Currency(currency))
    } else if let Some(label) = count {
        Some(Unit::Count {
            label: label.clone(),
        })
    } else {
        amount.map(|label| Unit::Other {
            label: label.clone(),
        })
    };
    if unit.is_none() && scale.is_none() {
        return None;
    }
    Some(Level {
        unit,
        scale,
        is_explicit: currency.is_some() || scale.is_some(),
    })
}

fn read_scale(words: &[String]) -> Option<i32> {
    let word = SCALE_WORDS
        .iter()
        .find(|(word, _)| words.iter().any(|other| other == word))
        .map(|(_, scale)| *scale);
    let is_thousands =
        |index: usize| match index.checked_sub(1).and_then(|before| words.get(before)) {
            None => true,
            Some(before) => before == "1" || !before.starts_with(|c: char| c.is_ascii_digit()),
        };
    word.or_else(|| {
        let index = words.iter().position(|word| word == "000")?;
        is_thousands(index).then_some(3)
    })
}

fn read_currency(text: &str, words: &[String]) -> Option<Currency> {
    let named = |word: &str| words.iter().any(|other| other == word);
    let us_dollars = has_phrase(words, &["u s dollars", "us dollars"]);
    let sign = CURRENCY_SIGNS.iter().find(|(sign, _)| {
        if sign.chars().all(|c| c.is_ascii_alphabetic()) {
            named(&sign.to_lowercase())
        } else {
            text.contains(sign)
        }
    });
    let bare = |symbol: &'static str| Currency { code: None, symbol };
    if us_dollars {
        return Some(Currency {
            code: Some("USD"),
            symbol: "$",
        });
    }
    if let Some((_, currency)) = sign {
        return Some(*currency);
    }
    if named("dollars") || named("dollar") {
        Some(bare("$"))
    } else if named("euros") || named("euro") {
        Some(bare("€"))
    } else if named("sterling") {
        Some(bare("£"))
    } else if named("yen") {
        Some(bare("¥"))
    } else {
        None
    }
}

/// Marks rows whose label or enclosing section heading names rates, percent
/// changes, averages, indices, or error margins rather than additive levels.
pub(crate) fn non_additive_rows(table: &Table, values: &[Vec<CellValue>]) -> Vec<bool> {
    let mut flags = Vec::with_capacity(table.rows.len());
    let mut in_section = false;
    let mut saw_value_in_section = false;
    for (row, cells) in table.rows.iter().zip(values) {
        let label = Label::parse(&row.label);
        let has_values = cells.iter().any(|value| !matches!(value, CellValue::Blank));
        if !has_values {
            if label.words.is_empty() {
                if saw_value_in_section {
                    in_section = false;
                    saw_value_in_section = false;
                }
            } else {
                in_section = is_non_additive_label(&label.words)
                    || has_any(&label.words, CHANGE_WORDS)
                    || has_phrase(&label.words, &["confidence interval", "margin of error"]);
                saw_value_in_section = false;
            }
            flags.push(false);
            continue;
        }
        let own = is_non_additive_label(&label.words)
            || has_phrase(&label.words, &["confidence interval", "margin of error"]);
        if in_section {
            saw_value_in_section = true;
        }
        flags.push(own || in_section);
    }
    flags
}

/// The printed form of the numbers of a column.
#[derive(Debug, Clone, Default)]
struct Form {
    numbers: usize,
    percent: bool,
    multiple: bool,
    currency: Option<Currency>,
    decimals: u32,
    has_wide: bool,
    mostly_wide: bool,
    has_negative: bool,
}

impl Form {
    fn read(values: &[Vec<CellValue>], non_additive: &[bool], column: usize) -> Self {
        let collect = |skip_excluded: bool| -> Vec<Printed> {
            values
                .iter()
                .enumerate()
                .filter(|(row, _)| {
                    !skip_excluded || !non_additive.get(*row).copied().unwrap_or(false)
                })
                .filter_map(|(_, row)| row.get(column).copied().and_then(CellValue::number))
                .collect()
        };
        let filtered = collect(true);
        let numbers = if filtered.is_empty() {
            collect(false)
        } else {
            filtered
        };
        let wide = numbers.iter().filter(|number| is_wide(number)).count();
        let marks = || numbers.iter().filter_map(|number| number.mark);
        Self {
            numbers: numbers.len(),
            percent: marks().any(|mark| {
                matches!(
                    mark,
                    Mark::Percent | Mark::PercentagePoints | Mark::BasisPoints
                )
            }),
            multiple: marks().any(|mark| mark == Mark::Multiple),
            currency: marks().find_map(|mark| match mark {
                Mark::Currency(currency) => Some(currency),
                _ => None,
            }),
            decimals: most_common(numbers.iter().map(|number| number.decimals)),
            has_wide: wide > 0,
            mostly_wide: wide * 2 > numbers.len(),
            has_negative: numbers.iter().any(|number| number.value.units() < 0),
        }
    }
}

/// Whether the number is 1,000 or more in the units that are printed.
fn is_wide(number: &Printed) -> bool {
    let whole_digits = number.value.units().unsigned_abs().to_string().len();
    number.grouped || whole_digits > number.decimals as usize + 3
}

fn most_common(values: impl Iterator<Item = u32>) -> u32 {
    let mut counts = std::collections::BTreeMap::new();
    for value in values {
        *counts.entry(value).or_insert(0_usize) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map_or(0, |(value, _)| value)
}

/// The header texts of one column.
#[derive(Debug, Clone, Default)]
struct HeaderPath {
    certain: Vec<String>,
    /// Texts next to the column that can also cover it, because their span is
    /// not known.
    possible: Vec<String>,
}

fn header_paths(header: &[Vec<HeaderCell>], width: usize) -> Vec<HeaderPath> {
    let mut paths = vec![HeaderPath::default(); width];
    for cells in header {
        let is_covered = |column: usize| {
            cells.iter().any(|cell| {
                let end = cell.first_column + cell.span.unwrap_or(1);
                (cell.first_column..end).contains(&column)
            })
        };
        for cell in cells {
            if cell.first_column > width || cell.text.trim().is_empty() {
                continue;
            }
            let end = (cell.first_column + cell.span.unwrap_or(1)).min(width + 1);
            for column in cell.first_column..end {
                if let Some(path) = column.checked_sub(1).and_then(|index| paths.get_mut(index)) {
                    path.certain.push(cell.text.clone());
                }
            }
            if cell.span.is_some() {
                continue;
            }
            let left = (1..cell.first_column).rev();
            let right = end..=width;
            let nearby = left
                .take_while(|column| !is_covered(*column))
                .chain(right.take_while(|column| !is_covered(*column)));
            for column in nearby {
                if let Some(path) = paths.get_mut(column - 1) {
                    path.possible.push(cell.text.clone());
                }
            }
        }
    }
    paths
}

/// Classifies each number column of a table.
pub(crate) fn classify_columns(
    table: &Table,
    values: &[Vec<CellValue>],
    non_additive: &[bool],
) -> Vec<ColumnProfile> {
    let width = values.first().map_or(0, Vec::len);
    let caption = Evidence::read(&table.title);
    let paths = header_paths(&table.header, width);
    let headers: Vec<Evidence> = paths
        .iter()
        .map(|path| Evidence::read(&path.certain.join(" ")))
        .collect();
    let forms: Vec<Form> = (0..width)
        .map(|column| Form::read(values, non_additive, column))
        .collect();
    let agreement = FormAgreement::read(&headers, &forms);

    paths
        .into_iter()
        .zip(&headers)
        .zip(&forms)
        .map(|((path, header), form)| {
            let possible = Evidence::read(&path.possible.join(" "));
            let header_words = words(&path.certain.join(" "));
            let is_category_header = !header_words.is_empty() && !is_only_a_period(&header_words);
            let additivity = decide(
                header,
                &possible,
                &caption,
                form,
                agreement,
                is_category_header,
            );
            ColumnProfile {
                has_level_form: agreement.accepts(form, is_category_header),
                ..profile(path.certain, additivity, header, &caption, form)
            }
        })
        .collect()
}

/// The form that a column needs before the unit line of the table applies.
///
/// A unit line such as `(Millions of dollars)` does not say that two of the
/// columns are percent changes. Their form shows it: `1.7` next to
/// `2,215,704`.
#[derive(Debug, Clone, Copy)]
enum FormAgreement {
    Wide {
        decimals: u32,
        all_non_negative: bool,
    },
    Uniform,
    Mixed,
}

impl FormAgreement {
    fn read(headers: &[Evidence], forms: &[Form]) -> Self {
        let open: Vec<&Form> = headers
            .iter()
            .zip(forms)
            .filter(|(header, form)| {
                header.refusal.is_none() && !header.says_change && !form.percent && form.numbers > 0
            })
            .map(|(_, form)| form)
            .collect();
        let first = open.first().map(|form| form.decimals);
        if open.iter().any(|form| form.has_wide) {
            let wide: Vec<&Form> = open.iter().copied().filter(|form| form.has_wide).collect();
            Self::Wide {
                decimals: most_common(wide.iter().map(|form| form.decimals)),
                all_non_negative: wide.iter().all(|form| !form.has_negative),
            }
        } else if open.iter().all(|form| Some(form.decimals) == first) {
            Self::Uniform
        } else {
            Self::Mixed
        }
    }

    fn accepts(self, form: &Form, is_category_header: bool) -> bool {
        match self {
            Self::Wide {
                decimals,
                all_non_negative,
            } => {
                form.decimals == decimals
                    && (form.has_wide
                        || (is_category_header && (!all_non_negative || !form.has_negative)))
            }
            Self::Uniform => true,
            Self::Mixed => false,
        }
    }
}

fn decide(
    header: &Evidence,
    possible: &Evidence,
    caption: &Evidence,
    form: &Form,
    agreement: FormAgreement,
    is_category_header: bool,
) -> ColumnAdditivity {
    let has_own_unit = header.level.as_ref().is_some_and(|level| level.is_explicit);
    if form.percent || form.multiple {
        return match header.refusal {
            Some(refusal) => refusal,
            None if header.says_change => ColumnAdditivity::PercentChange,
            None => ColumnAdditivity::Ratio,
        };
    }
    if let Some(refusal) = header.refusal {
        return refusal;
    }
    if caption.refusal == Some(ColumnAdditivity::NonAdditive) {
        return ColumnAdditivity::NonAdditive;
    }
    if header.says_change {
        return if has_own_unit || form.currency.is_some() {
            ColumnAdditivity::Additive
        } else if caption.says_percent {
            ColumnAdditivity::PercentChange
        } else {
            ColumnAdditivity::NonAdditive
        };
    }
    if (possible.refusal.is_some() || possible.says_change) && !form.mostly_wide {
        return ColumnAdditivity::Unknown;
    }
    if has_own_unit {
        return ColumnAdditivity::Additive;
    }
    if let Some(refusal) = caption.refusal {
        return if caption.level.is_some() {
            ColumnAdditivity::Unknown
        } else {
            refusal
        };
    }
    let has_level = form.currency.is_some() || header.level.is_some() || caption.level.is_some();
    if has_level && (form.currency.is_some() || agreement.accepts(form, is_category_header)) {
        ColumnAdditivity::Additive
    } else {
        ColumnAdditivity::Unknown
    }
}

fn profile(
    path: Vec<String>,
    additivity: ColumnAdditivity,
    header: &Evidence,
    caption: &Evidence,
    form: &Form,
) -> ColumnProfile {
    let own_scale = header.level.as_ref().and_then(|level| level.scale);
    let table_scale = caption.level.as_ref().and_then(|level| level.scale);
    let (scale, scale_source) = match (additivity, own_scale, table_scale) {
        (_, Some(scale), _) if header.points.is_none() && !header.says_percent => {
            (scale, ScaleSource::ColumnHeader)
        }
        (ColumnAdditivity::Additive, None, Some(scale)) => (scale, ScaleSource::TableHeader),
        _ => (0, ScaleSource::DocumentDefault),
    };
    let unspecified = || Unit::Other {
        label: "unspecified".to_owned(),
    };
    let own_unit = header.level.as_ref().and_then(|level| level.unit.as_ref());
    let points = header.points.as_ref().or(caption.points.as_ref());
    let unit = match (additivity, points, own_unit) {
        (ColumnAdditivity::NonAdditive, Some(points), _) => points.clone(),
        (
            ColumnAdditivity::Ratio | ColumnAdditivity::NonAdditive,
            _,
            Some(Unit::Currency(currency)),
        ) if !form.percent && !header.says_percent => Unit::Currency(*currency),
        (ColumnAdditivity::Additive, _, _) => {
            level_unit(header, caption, form.currency).unwrap_or_else(unspecified)
        }
        (ColumnAdditivity::PercentChange, _, _) => Unit::Percent,
        (ColumnAdditivity::Ratio, _, _)
            if form.percent || header.says_percent || caption.says_percent =>
        {
            Unit::Percent
        }
        (ColumnAdditivity::Ratio, _, _) => Unit::Dimensionless,
        (ColumnAdditivity::Index, _, _) => Unit::Index {
            base: header.base.clone().or_else(|| caption.base.clone()),
        },
        (ColumnAdditivity::NonAdditive | ColumnAdditivity::Unknown, _, _) => {
            form.currency.map_or_else(unspecified, Unit::Currency)
        }
    };
    ColumnProfile {
        period: Mentions::find(&path.join(" ")),
        header: path,
        additivity,
        unit,
        scale,
        scale_source,
        has_level_form: false,
    }
}

/// The unit of a column of levels, from the nearest text that names one.
fn level_unit(header: &Evidence, caption: &Evidence, cells: Option<Currency>) -> Option<Unit> {
    let of = |evidence: &Evidence| evidence.level.as_ref().and_then(|level| level.unit.clone());
    let own = of(header);
    let table = of(caption);
    match (&own, &table) {
        (Some(Unit::Currency(_) | Unit::Count { .. }), _) => own,
        (_, Some(Unit::Currency(_))) => table,
        _ => cells.map(Unit::Currency).or(table).or(own),
    }
}
