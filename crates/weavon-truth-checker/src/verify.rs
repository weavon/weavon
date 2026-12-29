//! Checks one sum in one column with exact rounding intervals.

use crate::classify::ColumnAdditivity;
use crate::fixed::{Fixed, Interval};
use crate::number::{CellValue, Mark};
use crate::table::{Grid, Reading};

/// Why the checker does not judge a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Abstention {
    /// The header, the cells or the unit line do not prove that the column can
    /// be added.
    NonAdditiveColumn,
    /// The numbers have different units or scales.
    IncompatibleUnits,
    /// The document does not show which rows make up the number. The row has no
    /// total label and no indented parts, an addend is not printed, or the
    /// possible groupings disagree.
    AmbiguousGrouping,
    /// The sum holds, but numbers this short agree by chance too often.
    ChanceMatch,
    /// The numbers do not fit in exact arithmetic.
    InsufficientPrecision,
}

impl Abstention {
    /// The `refusal_reason` of the relation in the JSON.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Abstention::NonAdditiveColumn => "non_additive_column",
            Abstention::IncompatibleUnits => "incompatible_units",
            Abstention::AmbiguousGrouping => "ambiguous_operands",
            Abstention::ChanceMatch => "chance_rate_too_high",
            Abstention::InsufficientPrecision => "insufficient_precision",
        }
    }
}

/// One row of a sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Term {
    pub(crate) row: usize,
    /// Whether the label subtracts the number, as in `Less: returns`.
    pub(crate) is_negated: bool,
}

/// The result of one sum in one column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Outcome {
    /// The total has no number in this column.
    Absent,
    Refused(Abstention),
    Checked(SumCheck),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SumCheck {
    pub(crate) stated: Fixed,
    pub(crate) expected: Fixed,
    /// `stated - expected`.
    pub(crate) residual: Fixed,
    /// The sum of the half steps of the total and of each addend.
    pub(crate) tolerance: Fixed,
    /// Half a printed step of the total.
    pub(crate) half_step: Fixed,
    pub(crate) holds: bool,
    /// The chance that a random number of this length would pass.
    pub(crate) chance: f64,
    /// Whether an addend is a dash, which the sum counts as zero.
    pub(crate) has_dash: bool,
}

impl SumCheck {
    /// The size of the residual in half steps of the total.
    pub(crate) fn misfit(&self) -> f64 {
        (approximate(self.residual) / approximate(self.half_step)).abs()
    }
}

/// Compares the stated total of `column` with the sum of `terms`.
///
/// Both sides are intervals. A total printed in steps of `u` with `k` addends
/// printed in the same steps can differ from their sum by `(k + 1) * u / 2`,
/// because the total is rounded too.
pub(crate) fn check_sum(grid: &Grid<'_>, target: usize, terms: &[Term], column: usize) -> Outcome {
    match (
        additivity(grid, column),
        add_up(grid, target, terms, column),
    ) {
        (ColumnAdditivity::Additive, outcome) => outcome,
        (_, Outcome::Absent) => Outcome::Absent,
        _ => Outcome::Refused(Abstention::NonAdditiveColumn),
    }
}

/// Compares the stated horizontal total at `(row, target)` with the sum of
/// `terms` columns on the same row.
pub(crate) fn check_row_sum(
    grid: &Grid<'_>,
    row: usize,
    target: usize,
    terms: &[usize],
) -> Outcome {
    let Some(read) = grid.rows.get(row) else {
        return Outcome::Absent;
    };
    if read.is_non_additive {
        return Outcome::Absent;
    }
    let Some(stated) = grid.reading(row, target) else {
        return Outcome::Absent;
    };
    let all_additive = additivity(grid, target) == ColumnAdditivity::Additive
        && terms
            .iter()
            .all(|column| additivity(grid, *column) == ColumnAdditivity::Additive);
    if !all_additive || is_non_additive_mark(stated.printed.mark) {
        return Outcome::Refused(Abstention::NonAdditiveColumn);
    }
    let has_period_conflict = grid
        .columns
        .get(target)
        .is_some_and(|profile| profile.period.conflicts())
        || terms.iter().any(|column| {
            grid.columns
                .get(*column)
                .is_some_and(|profile| profile.period.conflicts())
        })
        || columns_name_other_years(grid, target, terms);
    if has_period_conflict {
        return Outcome::Refused(Abstention::AmbiguousGrouping);
    }
    let mut sum = Interval::ZERO;
    let mut nonzero = 0;
    let mut has_dash = false;
    let mut has_blank = false;
    for column in terms {
        let Some(reading) = grid.reading(row, *column) else {
            match read.value(*column) {
                CellValue::Dash => {
                    has_dash = true;
                    continue;
                }
                CellValue::Blank => {
                    has_blank = true;
                    continue;
                }
                _ => return Outcome::Refused(Abstention::AmbiguousGrouping),
            }
        };
        if is_non_additive_mark(reading.printed.mark) {
            return Outcome::Refused(Abstention::NonAdditiveColumn);
        }
        if reading.unit != stated.unit || reading.scale != stated.scale {
            return Outcome::Refused(Abstention::IncompatibleUnits);
        }
        nonzero += usize::from(!reading.interval.center.is_zero());
        let Some(total) = sum.checked_add(reading.interval) else {
            return Outcome::Refused(Abstention::InsufficientPrecision);
        };
        sum = total;
    }
    match compare(&stated, sum) {
        None => Outcome::Refused(Abstention::InsufficientPrecision),
        Some(check) if has_blank && !check.holds => Outcome::Refused(Abstention::AmbiguousGrouping),
        Some(check) if nonzero < 2 => Outcome::Checked(SumCheck {
            chance: 1.0,
            has_dash,
            ..check
        }),
        Some(check) => Outcome::Checked(SumCheck { has_dash, ..check }),
    }
}

fn is_non_additive_mark(mark: Option<Mark>) -> bool {
    matches!(
        mark,
        Some(Mark::Percent | Mark::PercentagePoints | Mark::BasisPoints | Mark::Multiple)
    )
}

fn columns_name_other_years(grid: &Grid<'_>, target: usize, terms: &[usize]) -> bool {
    let years = |column: usize| grid.columns.get(column).and_then(|c| c.period.years());
    let Some((first, last)) = years(target) else {
        return false;
    };
    terms
        .iter()
        .filter_map(|column| years(*column))
        .any(|(from, to)| from < first || to > last)
}

/// What a column that is not proven additive says about a grouping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Hint {
    /// The rows add up here too, with this chance of an accident.
    Supports(f64),
    /// The numbers look like levels, and the rows do not add up.
    Contradicts,
    Nothing,
}

/// Tries the sum in a column that is not proven additive.
///
/// Such a column can never raise an error, but it can show whether the rows
/// belong together. Shares of a total, for example, add up with it. Changes and
/// index levels say nothing, because they do not add up with their total.
pub(crate) fn hint(grid: &Grid<'_>, target: usize, terms: &[Term], column: usize) -> Hint {
    let Some(profile) = grid.columns.get(column) else {
        return Hint::Nothing;
    };
    if !matches!(
        profile.additivity,
        ColumnAdditivity::Unknown | ColumnAdditivity::Ratio
    ) {
        return Hint::Nothing;
    }
    match add_up(grid, target, terms, column) {
        Outcome::Checked(check) if check.holds && check.chance < 1.0 => {
            Hint::Supports(check.chance)
        }
        Outcome::Checked(check)
            if !check.holds
                && !check.has_dash
                && profile.has_level_form
                && profile.additivity == ColumnAdditivity::Unknown =>
        {
            Hint::Contradicts
        }
        _ => Hint::Nothing,
    }
}

fn additivity(grid: &Grid<'_>, column: usize) -> ColumnAdditivity {
    grid.columns
        .get(column)
        .map(|profile| profile.additivity)
        .unwrap_or_default()
}

fn add_up(grid: &Grid<'_>, target: usize, terms: &[Term], column: usize) -> Outcome {
    let Some(stated) = grid.reading(target, column) else {
        return Outcome::Absent;
    };
    let Some(profile) = grid.columns.get(column) else {
        return Outcome::Absent;
    };
    if profile.period.conflicts() || names_other_years(grid, target, terms) {
        return Outcome::Refused(Abstention::AmbiguousGrouping);
    }
    let mut sum = Interval::ZERO;
    let mut nonzero = 0;
    let mut has_dash = false;
    let mut has_blank = false;
    for term in terms {
        let Some(reading) = grid.reading(term.row, column) else {
            match grid.rows.get(term.row).map(|row| row.value(column)) {
                Some(CellValue::Dash) => {
                    has_dash = true;
                    continue;
                }
                Some(CellValue::Blank) => {
                    has_blank = true;
                    continue;
                }
                _ => return Outcome::Refused(Abstention::AmbiguousGrouping),
            }
        };
        if !are_compatible(grid, target, &stated, term.row, &reading) {
            return Outcome::Refused(Abstention::IncompatibleUnits);
        }
        nonzero += usize::from(!reading.interval.center.is_zero());
        let signed = if term.is_negated {
            reading.interval.checked_neg()
        } else {
            Some(reading.interval)
        };
        let Some(total) = signed.and_then(|interval| sum.checked_add(interval)) else {
            return Outcome::Refused(Abstention::InsufficientPrecision);
        };
        sum = total;
    }
    match compare(&stated, sum) {
        None => Outcome::Refused(Abstention::InsufficientPrecision),
        Some(check) if has_blank && !check.holds => Outcome::Refused(Abstention::AmbiguousGrouping),
        Some(check) if nonzero < 2 => Outcome::Checked(SumCheck {
            chance: 1.0,
            has_dash,
            ..check
        }),
        Some(check) => Outcome::Checked(SumCheck { has_dash, ..check }),
    }
}

/// Whether the total names its years and an addend names a year outside them,
/// as in `North 2025` under `Total 2026`.
fn names_other_years(grid: &Grid<'_>, target: usize, terms: &[Term]) -> bool {
    let years = |row: usize| grid.rows.get(row).and_then(|row| row.period.years());
    let Some((first, last)) = years(target) else {
        return false;
    };
    terms
        .iter()
        .filter_map(|term| years(term.row))
        .any(|(from, to)| from < first || to > last)
}

fn are_compatible(
    grid: &Grid<'_>,
    target: usize,
    stated: &Reading,
    row: usize,
    reading: &Reading,
) -> bool {
    let own_unit = |row: usize| grid.rows.get(row).and_then(|row| row.own_unit.as_ref());
    reading.unit == stated.unit
        && reading.scale == stated.scale
        && own_unit(target) == own_unit(row)
}

/// Compares a stated number with an expected interval.
pub(crate) fn compare(stated: &Reading, expected: Interval) -> Option<SumCheck> {
    let residual = stated.interval.center.checked_sub(expected.center)?;
    let tolerance = stated.interval.radius.checked_add(expected.radius)?;
    Some(SumCheck {
        stated: stated.interval.center,
        expected: expected.center,
        residual,
        tolerance,
        half_step: stated.interval.radius,
        holds: stated.interval.overlaps(expected)?,
        chance: chance_match(stated.interval, tolerance),
        has_dash: false,
    })
}

/// The share of all numbers with as many digits as `stated` that lie within
/// `tolerance` of the expected value.
fn chance_match(stated: Interval, tolerance: Fixed) -> f64 {
    let half_steps = approximate(tolerance) / approximate(stated.radius);
    let accepted = 2.0 * (half_steps / 2.0 + 1e-9).floor() + 1.0;
    let digits = stated.center.units().unsigned_abs().checked_ilog10();
    let possible = digits.map_or(1.0, |digits| 10_f64.powi(digits.cast_signed() + 1));
    (accepted / possible).min(1.0)
}

#[allow(
    clippy::cast_precision_loss,
    reason = "Only the probability estimate uses floating point"
)]
fn approximate(value: Fixed) -> f64 {
    value.units() as f64 * 10_f64.powi(value.exponent())
}
