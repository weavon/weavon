//! Finds which columns a horizontal total adds up across rows.
//!
//! A column is checked as a horizontal total only when the header structure
//! proposes the grouping (a named `Total` column over its siblings, or the
//! leading/trailing group of a repeated leaf header across multi-column groups)
//! and at least two distinct rows confirm it with `chance <= MAX_CHANCE`.

use crate::classify::ColumnAdditivity;
use crate::number::CellValue;
use crate::period::is_only_a_period;
use crate::roles::{TotalKind, total_kind};
use crate::table::Grid;
use crate::totals::MAX_CHANCE;
use crate::verify::{Abstention, Outcome, SumCheck, check_row_sum};
use crate::words::words;

const MAX_CANDIDATES: usize = 24;

/// A confirmed horizontal total column, its addend columns, and one outcome per row.
#[derive(Debug, Clone)]
pub(crate) struct ColumnGroup {
    pub(crate) target: usize,
    pub(crate) terms: Vec<usize>,
    pub(crate) outcomes: Vec<Outcome>,
    pub(crate) chance: f64,
}

impl ColumnGroup {
    pub(crate) fn checks(&self) -> impl Iterator<Item = &SumCheck> {
        self.outcomes.iter().filter_map(|outcome| match outcome {
            Outcome::Checked(check) => Some(check),
            _ => None,
        })
    }

    pub(crate) fn tested_and_held(&self) -> (usize, usize) {
        let tested = self.checks().count();
        (tested, self.checks().filter(|check| check.holds).count())
    }

    fn support(&self) -> usize {
        self.checks()
            .filter(|check| check.holds && check.chance < 1.0)
            .count()
    }

    fn failures(&self) -> usize {
        self.checks().filter(|check| !check.holds).count()
    }

    fn misfit(&self) -> f64 {
        self.checks()
            .filter(|check| check.holds)
            .map(SumCheck::misfit)
            .sum()
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.terms.iter().any(|col| other.terms.contains(col))
    }
}

#[derive(Debug, Clone)]
struct ColumnCandidate {
    terms: Vec<usize>,
    is_named_total: bool,
}

/// Finds confirmed horizontal column totals in `grid`.
pub(crate) fn find_column_groups(grid: &Grid<'_>) -> Vec<ColumnGroup> {
    let width = grid.columns.len();
    if width < 3 {
        return Vec::new();
    }
    let mut kept: Vec<ColumnGroup> = Vec::new();
    for target in 0..width {
        if grid.columns[target].additivity != ColumnAdditivity::Additive {
            continue;
        }
        let candidates = candidates_for(grid, target);
        if candidates.is_empty() {
            continue;
        }
        let tried = f64::from(u32::try_from(candidates.len()).unwrap_or(u32::MAX));
        let mut confirmed: Vec<(ColumnGroup, bool)> = Vec::new();
        for cand in candidates {
            if repeats_a_column(grid, &cand.terms) {
                continue;
            }
            let group = evaluate(grid, target, cand.terms, tried);
            if is_confirmed(&group, cand.is_named_total) {
                confirmed.push((group, cand.is_named_total));
            }
        }
        weavon_base::sort::sort_by(&mut confirmed, |(left, _), (right, _)| {
            let rank = |group: &ColumnGroup| (group.failures(), usize::MAX - group.support());
            rank(left)
                .cmp(&rank(right))
                .then(left.misfit().total_cmp(&right.misfit()))
        });

        let mut for_target: Vec<ColumnGroup> = Vec::new();
        for (group, _) in confirmed {
            if let Some(index) = for_target.iter().position(|better| better.overlaps(&group)) {
                if disagrees(&for_target[index], &group) {
                    for_target.remove(index);
                }
                continue;
            }
            if is_one_column_off(grid, &group) || makes_cycle(&kept, &group) {
                continue;
            }
            for_target.push(group);
        }
        kept.extend(for_target);
    }
    kept
}

fn leaf_words(grid: &Grid<'_>, column: usize) -> Vec<String> {
    grid.columns
        .get(column)
        .and_then(|profile| profile.header.last())
        .map(|leaf| words(leaf))
        .unwrap_or_default()
}

fn parent_path<'g>(grid: &'g Grid<'_>, column: usize) -> &'g [String] {
    let Some(header) = grid
        .columns
        .get(column)
        .map(|profile| profile.header.as_slice())
    else {
        return &[];
    };
    header
        .len()
        .checked_sub(1)
        .and_then(|len| header.get(..len))
        .unwrap_or(&[])
}

fn is_named_total_column(grid: &Grid<'_>, column: usize) -> bool {
    let leaf = leaf_words(grid, column);
    total_kind(&leaf) == Some(TotalKind::Named)
}

fn candidates_for(grid: &Grid<'_>, target: usize) -> Vec<ColumnCandidate> {
    let width = grid.columns.len();
    let is_additive = |col: usize| {
        grid.columns
            .get(col)
            .is_some_and(|profile| profile.additivity == ColumnAdditivity::Additive)
    };
    let mut found: Vec<ColumnCandidate> = Vec::new();
    let mut push = |terms: Vec<usize>, is_named_total: bool| {
        if terms.len() >= 2
            && !terms.contains(&target)
            && found.len() < MAX_CANDIDATES
            && !found.iter().any(|existing| existing.terms == terms)
        {
            found.push(ColumnCandidate {
                terms,
                is_named_total,
            });
        }
    };

    let target_is_total = is_named_total_column(grid, target);
    let target_parent = parent_path(grid, target);

    if target_is_total {
        if !target_parent.is_empty() {
            let siblings: Vec<usize> = (0..width)
                .filter(|col| {
                    *col != target
                        && parent_path(grid, *col) == target_parent
                        && !is_named_total_column(grid, *col)
                })
                .collect();
            if siblings.iter().all(|col| is_additive(*col)) {
                push(siblings, true);
            }
        } else {
            let left: Vec<usize> = (0..target)
                .rev()
                .take_while(|col| is_additive(*col) && !is_named_total_column(grid, *col))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            for start in 0..left.len() {
                if let Some(slice) = left.get(start..) {
                    push(slice.to_vec(), true);
                }
            }
            let right: Vec<usize> = (target + 1..width)
                .take_while(|col| is_additive(*col) && !is_named_total_column(grid, *col))
                .collect();
            for end in 2..=right.len() {
                if let Some(slice) = right.get(..end) {
                    push(slice.to_vec(), true);
                }
            }
            let other_totals: Vec<usize> = (0..width)
                .filter(|col| {
                    *col != target && is_additive(*col) && is_named_total_column(grid, *col)
                })
                .collect();
            if other_totals.len() >= 2
                && (other_totals.iter().all(|col| *col < target)
                    || other_totals.iter().all(|col| *col > target))
            {
                push(other_totals, true);
            }
        }
    }

    let target_leaf = leaf_words(grid, target);
    if !target_leaf.is_empty() && !is_only_a_period(&target_leaf) {
        let matching: Vec<usize> = (0..width)
            .filter(|col| is_additive(*col) && leaf_words(grid, *col) == target_leaf)
            .collect();
        let distinct_parents = target_parent.is_empty()
            || !matching.iter().enumerate().any(|(idx, &col)| {
                let parent = parent_path(grid, col);
                matching[idx + 1..]
                    .iter()
                    .any(|&other| parent_path(grid, other) == parent)
            });
        if matching.len() >= 3
            && distinct_parents
            && (matching.first() == Some(&target) || matching.last() == Some(&target))
        {
            let siblings: Vec<usize> = matching.into_iter().filter(|col| *col != target).collect();
            push(siblings, target_is_total);
        }
    }

    found
}

fn evaluate(grid: &Grid<'_>, target: usize, terms: Vec<usize>, tried: f64) -> ColumnGroup {
    let outcomes: Vec<Outcome> = (0..grid.rows.len())
        .map(|row| check_row_sum(grid, row, target, &terms))
        .collect();
    let outcomes = without_unproven_dashes(grid, &terms, outcomes);
    let outcomes = without_copy_rows(grid, target, &terms, outcomes);
    let mut group = ColumnGroup {
        target,
        terms,
        outcomes,
        chance: 1.0,
    };
    let by_accident: f64 = group
        .checks()
        .filter(|check| check.holds)
        .map(|check| check.chance)
        .product();
    group.chance = (by_accident * tried).min(1.0);
    group
}

fn is_confirmed(group: &ColumnGroup, is_named_total: bool) -> bool {
    let (support, failures) = (group.support(), group.failures());
    let needed = if is_named_total {
        failures.max(2)
    } else {
        (3 * failures).max(2)
    };
    support >= needed && group.chance <= MAX_CHANCE
}

fn repeats_a_column(grid: &Grid<'_>, columns: &[usize]) -> bool {
    let mut seen: Vec<(&[String], Vec<&str>)> = Vec::new();
    columns.iter().any(|column| {
        let Some(profile) = grid.columns.get(*column) else {
            return false;
        };
        let cells: Vec<&str> = grid
            .table
            .rows
            .iter()
            .map(|row| row.cells.get(*column).map_or("", String::as_str))
            .collect();
        let has_nonzero = grid
            .rows
            .iter()
            .filter_map(|row| row.value(*column).number())
            .any(|number| !number.value.is_zero());
        if !has_nonzero {
            return false;
        }
        let key = (profile.header.as_slice(), cells);
        if seen.contains(&key) {
            true
        } else {
            seen.push(key);
            false
        }
    })
}

fn without_copy_rows(
    grid: &Grid<'_>,
    target: usize,
    terms: &[usize],
    outcomes: Vec<Outcome>,
) -> Vec<Outcome> {
    let mut seen: Vec<Vec<CellValue>> = Vec::new();
    outcomes
        .into_iter()
        .enumerate()
        .map(|(row, outcome)| {
            let Outcome::Checked(check) = outcome else {
                return outcome;
            };
            let cols = std::iter::once(target).chain(terms.iter().copied());
            let values: Vec<CellValue> = cols
                .filter_map(|col| Some(grid.rows.get(row)?.value(col)))
                .collect();
            if seen.contains(&values) {
                return Outcome::Checked(SumCheck {
                    chance: 1.0,
                    ..check
                });
            }
            seen.push(values);
            outcome
        })
        .collect()
}

fn without_unproven_dashes(
    grid: &Grid<'_>,
    terms: &[usize],
    outcomes: Vec<Outcome>,
) -> Vec<Outcome> {
    let has_dash = |row: usize, column: usize| {
        grid.rows
            .get(row)
            .is_some_and(|row| row.value(column) == CellValue::Dash)
    };
    let proving: Vec<usize> = outcomes
        .iter()
        .enumerate()
        .filter(|(_, outcome)| {
            matches!(outcome, Outcome::Checked(check) if check.holds && check.chance < 1.0)
        })
        .map(|(row, _)| row)
        .collect();
    let is_zero = |column: usize| proving.iter().any(|row| has_dash(*row, column));
    let is_proven = |row: usize| {
        terms
            .iter()
            .filter(|column| has_dash(row, **column))
            .all(|column| is_zero(*column))
    };
    outcomes
        .iter()
        .enumerate()
        .map(|(row, outcome)| match outcome {
            Outcome::Checked(check) if check.has_dash && !check.holds && !is_proven(row) => {
                Outcome::Refused(Abstention::AmbiguousGrouping)
            }
            _ => *outcome,
        })
        .collect()
}

fn is_one_column_off(grid: &Grid<'_>, group: &ColumnGroup) -> bool {
    if group.failures() == 0 {
        return false;
    }
    let is_better = |terms: &[usize]| {
        group.outcomes.iter().enumerate().all(|(row, outcome)| {
            let Outcome::Checked(before) = outcome else {
                return true;
            };
            match check_row_sum(grid, row, group.target, terms) {
                Outcome::Checked(after) if after.holds => {
                    let (before_size, after_size) = (before.misfit(), after.misfit());
                    after_size < before_size || before.holds && after_size <= before_size
                }
                _ => false,
            }
        })
    };
    (0..grid.columns.len())
        .filter(|column| *column != group.target)
        .any(|column| {
            let mut terms = group.terms.clone();
            terms.retain(|col| *col != column);
            if terms.len() == group.terms.len() {
                terms.push(column);
            }
            terms.len() >= 2 && is_better(&terms)
        })
}

fn makes_cycle(kept: &[ColumnGroup], group: &ColumnGroup) -> bool {
    let mut reached = vec![group.target];
    let mut next = 0;
    while let Some(col) = reached.get(next).copied() {
        next += 1;
        for other in kept.iter().filter(|other| other.terms.contains(&col)) {
            if !reached.contains(&other.target) {
                reached.push(other.target);
            }
        }
    }
    group.terms.iter().any(|col| reached.contains(col))
}

fn disagrees(better: &ColumnGroup, other: &ColumnGroup) -> bool {
    better.failures() == other.failures()
        && better.support() == other.support()
        && better
            .outcomes
            .iter()
            .zip(&other.outcomes)
            .any(|pair| match pair {
                (Outcome::Checked(left), Outcome::Checked(right)) => {
                    !left.holds && left.expected != right.expected
                }
                _ => false,
            })
}
