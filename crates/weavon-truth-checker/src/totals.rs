//! Finds which rows a total adds up.
//!
//! A row is a total only when its label says so, a line is drawn above it, or
//! indented rows follow it. The layout gives a short list of possible
//! groupings. A grouping counts when it holds in the other columns, or when it
//! is the only one that the layout allows.

use crate::fixed::Fixed;
use crate::number::CellValue;
use crate::roles::{Role, Side, TotalKind, is_contra, is_partial, role_of, side_of};
use crate::table::{Grid, Row, parent_of};
use crate::verify::{Abstention, Hint, Outcome, SumCheck, Term, check_sum, hint};

/// The largest accepted chance that a grouping holds by accident.
pub(crate) const MAX_CHANCE: f64 = 0.01;
const MAX_GROUPINGS: usize = 40;

/// How well a grouping is supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// It holds in the other columns, and not by chance.
    Confirmed,
    /// It is the only grouping that the layout allows.
    LayoutOnly,
    Unsettled,
}

/// A total, its addends, and the result in each column.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub(crate) target: usize,
    pub(crate) terms: Vec<Term>,
    pub(crate) outcomes: Vec<Outcome>,
    pub(crate) standing: Standing,
    /// The chance that a grouping this good exists by accident.
    pub(crate) chance: f64,
    /// The number of unproven columns in which the rows add up too.
    echoes: usize,
    /// The number of unproven columns in which the sum fails.
    doubts: usize,
}

impl Group {
    pub(crate) fn checks(&self) -> impl Iterator<Item = &SumCheck> {
        self.outcomes.iter().filter_map(|outcome| match outcome {
            Outcome::Checked(check) => Some(check),
            _ => None,
        })
    }

    /// The number of columns that were checked, and the number that hold.
    pub(crate) fn tested_and_held(&self) -> (usize, usize) {
        let tested = self.checks().count();
        (tested, self.checks().filter(|check| check.holds).count())
    }

    /// The number of columns that show that the rows belong together. Unproven
    /// columns count only when no more than one number can be wrong.
    fn support(&self) -> usize {
        self.checks()
            .filter(|check| check.holds && check.chance < 1.0)
            .count()
            + if self.failures() <= 1 { self.echoes } else { 0 }
    }

    fn failures(&self) -> usize {
        self.checks().filter(|check| !check.holds).count()
    }

    /// How far the sums that hold are from the totals, in printed steps.
    fn misfit(&self) -> f64 {
        self.checks()
            .filter(|check| check.holds)
            .map(SumCheck::misfit)
            .sum()
    }

    /// How far the sums are from the totals in all columns, in printed steps.
    fn distance(&self) -> f64 {
        self.checks().map(SumCheck::misfit).sum()
    }

    fn has_rows(&self, rows: &[usize]) -> bool {
        self.terms
            .iter()
            .map(|term| term.row)
            .eq(rows.iter().copied())
    }

    fn overlaps(&self, other: &Self) -> bool {
        let has = |row: usize| other.terms.iter().any(|term| term.row == row);
        self.terms.iter().any(|term| has(term.row))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Row(usize),
    Heading,
    Excluded,
}

/// The groupings that the layout allows for one total.
#[derive(Default)]
struct Layout {
    groupings: Vec<Vec<usize>>,
    /// The grouping that a reader sees first.
    natural: Vec<usize>,
    /// The number of layout rules that give a grouping.
    sources: usize,
    /// Whether a rate or an `of which` row is between the addends.
    has_excluded: bool,
    /// Whether the natural grouping is a flat list after the total. Such a list
    /// can go on with rows that are not parts.
    is_open_ended: bool,
}

impl Layout {
    fn add(&mut self, natural: Vec<usize>, groupings: impl IntoIterator<Item = Vec<usize>>) {
        let before = self.groupings.len();
        let others = groupings.into_iter().filter(|rows| *rows != natural);
        self.groupings.extend(
            std::iter::once(natural.clone())
                .chain(others)
                .filter(|rows| rows.len() >= 2)
                .take(MAX_GROUPINGS),
        );
        if self.groupings.len() > before {
            self.sources += 1;
            if self.natural.is_empty() {
                self.natural = natural;
            }
        }
    }
}

struct Finder<'g, 't> {
    grid: &'g Grid<'t>,
    roles: Vec<Role>,
    side: Side,
    open: Vec<Open>,
    is_covered: Vec<bool>,
    groups: Vec<Group>,
}

/// Finds the groups of a table, from top to bottom.
pub(crate) fn find_groups(grid: &Grid<'_>) -> Vec<Group> {
    let roles: Vec<Role> = grid
        .table
        .rows
        .iter()
        .zip(&grid.rows)
        .map(|(row, read)| {
            role_of(
                row,
                &read.label.words,
                read.has_values(),
                read.is_non_additive,
            )
        })
        .collect();
    let mut finder = Finder {
        grid,
        side: side_of(&roles),
        is_covered: vec![false; roles.len()],
        roles,
        open: Vec::new(),
        groups: Vec::new(),
    };
    for row in 0..finder.roles.len() {
        finder.visit(row);
    }
    finder.withdraw_unsafe_warnings();
    finder.groups
}

impl Finder<'_, '_> {
    fn role(&self, row: usize) -> Role {
        self.roles.get(row).copied().unwrap_or(Role::Break)
    }

    fn indent(&self, row: usize) -> usize {
        self.grid.table.rows.get(row).map_or(0, |row| row.indent)
    }

    fn visit(&mut self, row: usize) {
        match self.role(row) {
            Role::Break => {}
            Role::Heading => self.open.push(Open::Heading),
            Role::Excluded => self.open.push(Open::Excluded),
            Role::Item => {
                let mut layout = Layout::default();
                self.add_children(row, &mut layout);
                self.settle(row, None, &layout);
                if !self.is_part_of_open_row(row) {
                    self.open.push(Open::Row(row));
                }
            }
            Role::Total(kind) => self.visit_total(row, kind),
        }
    }

    fn is_part_of_open_row(&self, row: usize) -> bool {
        let mut parent = parent_of(&self.grid.table.rows, row);
        while let Some(above) = parent {
            if self.role(above) == Role::Item {
                return true;
            }
            parent = parent_of(&self.grid.table.rows, above);
        }
        self.is_covered.get(row).copied().unwrap_or(false)
    }

    fn visit_total(&mut self, row: usize, kind: TotalKind) {
        let mut layout = Layout::default();
        if kind != TotalKind::Named || self.side != Side::Below {
            self.add_children(row, &mut layout);
        }
        let has_children = layout.sources > 0;
        if kind == TotalKind::Named && self.side != Side::Below {
            if !has_children {
                self.add_following(row, &mut layout);
            }
            self.add_later_totals(row, &mut layout);
        }
        let above = self.open_rows_since_heading();
        if kind != TotalKind::Named || self.side != Side::Above {
            self.add_preceding(&above, &mut layout);
        }
        let first_group = self.groups.len();
        self.settle(row, Some(kind), &layout);

        let confirmed: Vec<usize> = self
            .groups
            .iter()
            .skip(first_group)
            .filter(|group| group.standing == Standing::Confirmed)
            .flat_map(|group| group.terms.iter().map(|term| term.row))
            .collect();
        let used = if !confirmed.is_empty() {
            confirmed
        } else if kind == TotalKind::Named && (has_children || self.has_no_block(row)) {
            layout.natural
        } else {
            Vec::new()
        };
        if kind == TotalKind::Named || !used.is_empty() {
            self.close(&used);
        }
        for part in used {
            if let Some(covered) = self.is_covered.get_mut(part) {
                *covered = true;
            }
        }
        self.open.push(Open::Row(row));
    }

    /// Removes `rows` from the open rows, with the headings among them.
    fn close(&mut self, rows: &[usize]) {
        let is_used = |entry: &Open| matches!(entry, Open::Row(row) if rows.contains(row));
        let Some(first) = self.open.iter().position(is_used) else {
            return;
        };
        let start = match first.checked_sub(1).and_then(|index| self.open.get(index)) {
            Some(Open::Heading) => first - 1,
            _ => first,
        };
        let tail = self.open.split_off(start);
        self.open.extend(
            tail.into_iter()
                .filter(|entry| matches!(entry, Open::Row(row) if !rows.contains(row))),
        );
    }

    fn open_rows_since_heading(&self) -> Vec<usize> {
        let start = self
            .open
            .iter()
            .rposition(|entry| *entry == Open::Heading)
            .map_or(0, |index| index + 1);
        self.open
            .iter()
            .skip(start)
            .filter_map(|entry| match entry {
                Open::Row(row) => Some(*row),
                _ => None,
            })
            .collect()
    }

    /// The rows one level below `row`.
    fn add_children(&self, row: usize, layout: &mut Layout) {
        let rows = &self.grid.table.rows;
        let block = (row + 1..rows.len()).take_while(|below| {
            self.role(*below) == Role::Break || self.indent(*below) > self.indent(row)
        });
        let direct: Vec<usize> = block
            .filter(|below| parent_of(rows, *below) == Some(row))
            .collect();
        let is_plain = |below: &usize| match self.role(*below) {
            Role::Item | Role::Excluded | Role::Break => true,
            Role::Heading => self.is_wrapped_label(*below),
            Role::Total(_) => false,
        };
        if !direct.iter().all(is_plain) {
            return;
        }
        layout.has_excluded |= direct
            .iter()
            .any(|below| self.role(*below) == Role::Excluded);
        let items: Vec<usize> = direct
            .into_iter()
            .filter(|below| self.role(*below) == Role::Item)
            .collect();
        layout.add(items, []);
    }

    /// Whether a line with no numbers is the second line of the label above it.
    fn is_wrapped_label(&self, row: usize) -> bool {
        let rows = &self.grid.table.rows;
        let has_digit = |row: &Row| row.label.contains(|sign: char| sign.is_ascii_digit());
        rows.get(row).is_some_and(|row| !has_digit(row))
            && self.has_no_block(row)
            && row
                .checked_sub(1)
                .is_some_and(|above| self.role(above) == Role::Item)
    }

    /// Whether no indented row follows `row`.
    fn has_no_block(&self, row: usize) -> bool {
        (row + 1..self.roles.len())
            .find(|below| self.role(*below) != Role::Break)
            .is_none_or(|below| self.indent(below) <= self.indent(row))
    }

    /// The rows after a leading total, at its own level.
    fn add_following(&self, row: usize, layout: &mut Layout) {
        let mut items = Vec::new();
        let mut natural = None;
        for below in row + 1..self.roles.len() {
            match self.role(below) {
                Role::Break if !items.is_empty() && natural.is_none() => {
                    natural = Some(items.clone())
                }
                Role::Break => {}
                _ if self.indent(below) > self.indent(row) => {}
                Role::Item if self.indent(below) == self.indent(row) => items.push(below),
                Role::Excluded if self.indent(below) == self.indent(row) => {
                    layout.has_excluded = true
                }
                _ => break,
            }
        }
        let natural = natural.unwrap_or_else(|| items.clone());
        layout.is_open_ended = layout.sources == 0;
        layout.add(natural, prefixes(&items));
    }

    /// The named totals after a grand total, at its own level.
    fn add_later_totals(&self, row: usize, layout: &mut Layout) {
        let later: Vec<usize> = (row + 1..self.roles.len())
            .filter(|below| {
                self.role(*below) == Role::Total(TotalKind::Named)
                    && self.indent(*below) == self.indent(row)
            })
            .collect();
        let groupings = prefixes(&later);
        layout.add(later, groupings);
    }

    /// The open rows above a trailing total.
    fn add_preceding(&self, since_heading: &[usize], layout: &mut Layout) {
        let open: Vec<usize> = self
            .open
            .iter()
            .filter_map(|entry| match entry {
                Open::Row(row) => Some(*row),
                _ => None,
            })
            .collect();
        layout.has_excluded |= self.open.contains(&Open::Excluded);
        let suffixes = (0..open.len())
            .rev()
            .filter_map(|start| open.get(start..).map(<[usize]>::to_vec));
        let is_named = |row: &usize| self.role(*row) == Role::Total(TotalKind::Named);
        let totals: Vec<usize> = open.iter().copied().filter(is_named).collect();
        layout.add(since_heading.to_vec(), suffixes.chain([totals]));
    }

    /// Checks the groupings of one total and keeps those that count.
    fn settle(&mut self, target: usize, kind: Option<TotalKind>, layout: &Layout) {
        if self.repeats_a_row(&layout.natural) {
            return;
        }
        let candidates: Vec<Vec<Term>> = layout
            .groupings
            .iter()
            .flat_map(|rows| self.signed(rows, kind))
            .collect();
        let tried = f64::from(u32::try_from(candidates.len()).unwrap_or(u32::MAX));
        let mut evaluated: Vec<Group> = candidates
            .into_iter()
            .map(|terms| self.evaluate(target, terms, tried))
            .collect();
        let is_partial = is_partial(self.grid, target);
        let is_supported = |group: &Group| {
            let (support, failures) = (group.support(), group.failures());
            let needed = match kind {
                Some(_) if is_partial => failures + group.doubts + 1,
                Some(_) => failures + group.doubts,
                None => (3 * failures).max(group.doubts),
            };
            support >= needed.max(1) && group.chance <= MAX_CHANCE
        };
        let mut confirmed: Vec<Group> = evaluated
            .iter()
            .filter(|group| is_supported(group))
            .cloned()
            .collect();
        // A grouping with more rows has a wider rounding interval. That alone is
        // no reason to prefer it to the grouping that a reader sees first.
        let natural_distance = confirmed
            .iter()
            .find(|group| group.has_rows(&layout.natural))
            .map(Group::distance);
        let only_widens = |group: &Group| {
            !group.has_rows(&layout.natural)
                && natural_distance.is_some_and(|natural| group.distance() >= natural)
        };
        weavon_base::sort::sort_by(&mut confirmed, |left, right| {
            let rank = |group: &Group| {
                (
                    only_widens(group),
                    group.failures(),
                    usize::MAX - group.support(),
                )
            };
            rank(left)
                .cmp(&rank(right))
                .then(left.misfit().total_cmp(&right.misfit()))
        });

        let mut kept: Vec<Group> = Vec::new();
        for mut group in confirmed {
            if let Some(better) = kept.iter_mut().find(|better| better.overlaps(&group)) {
                if disagrees(better, &group) {
                    better.standing = Standing::Unsettled;
                }
                continue;
            }
            group.standing = if self.makes_cycle(&group) || self.is_one_row_off(&group) {
                Standing::Unsettled
            } else {
                Standing::Confirmed
            };
            kept.push(group);
        }
        if kept.is_empty() {
            let natural = evaluated
                .iter()
                .position(|group| group.has_rows(&layout.natural));
            let Some(mut group) = natural.map(|index| evaluated.swap_remove(index)) else {
                return;
            };
            let is_only_reading = kind == Some(TotalKind::Named)
                && layout.sources == 1
                && !layout.has_excluded
                && !layout.is_open_ended
                && !is_partial
                && group.doubts == 0
                && !self.has_nested_total(&group);
            let (tested, held) = group.tested_and_held();
            if is_only_reading
                && (tested == 1 || held * 2 >= tested)
                && !self.makes_cycle(&group)
                && !self.is_one_row_off(&group)
            {
                group.standing = Standing::LayoutOnly;
            }
            kept.push(group);
        }
        self.groups.extend(kept);
    }

    /// Whether two of the rows have the same label and the same numbers. One of
    /// them can be a copy.
    fn repeats_a_row(&self, rows: &[usize]) -> bool {
        let mut seen: Vec<(&[String], &[String])> = Vec::new();
        rows.iter()
            .filter_map(|row| self.grid.rows.get(*row).zip(self.grid.table.rows.get(*row)))
            .filter(|(row, _)| {
                let mut numbers = row.values.iter().filter_map(|value| value.number());
                numbers.any(|number| !number.value.is_zero())
            })
            .any(|(row, source)| {
                let key = (row.path.as_slice(), source.cells.as_slice());
                if seen.contains(&key) {
                    true
                } else {
                    seen.push(key);
                    false
                }
            })
    }

    /// Takes the evidence from each column that repeats the numbers of an
    /// earlier one.
    fn without_copies(
        &self,
        target: usize,
        terms: &[Term],
        outcomes: Vec<Outcome>,
    ) -> Vec<Outcome> {
        let mut seen: Vec<Vec<CellValue>> = Vec::new();
        outcomes
            .into_iter()
            .enumerate()
            .map(|(column, outcome)| {
                let Outcome::Checked(check) = outcome else {
                    return outcome;
                };
                let rows = std::iter::once(target).chain(terms.iter().map(|term| term.row));
                let values: Vec<CellValue> = rows
                    .filter_map(|row| Some(self.grid.rows.get(row)?.value(column)))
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

    /// Keeps a warning only when the other totals of the table add up. When
    /// they do not, the checker has misread the layout.
    fn withdraw_unsafe_warnings(&mut self) {
        let is_wrong =
            |group: &Group| group.standing != Standing::Confirmed && group.failures() > 0;
        let wrong_totals: Vec<Group> = self
            .groups
            .iter()
            .filter(|group| self.role(group.target) == Role::Total(TotalKind::Named))
            .filter(|group| is_wrong(group))
            .cloned()
            .collect();
        for group in &mut self.groups {
            let is_isolated = wrong_totals
                .iter()
                .filter(|other| other.target != group.target)
                .all(|other| shares_one_error(group, other));
            if group.standing == Standing::LayoutOnly && is_wrong(group) && !is_isolated {
                group.standing = Standing::Unsettled;
            }
        }
    }

    /// The grouping as printed, and with its costs and taxes subtracted when
    /// the label of the total asks for that.
    fn signed(&self, rows: &[usize], kind: Option<TotalKind>) -> Vec<Vec<Term>> {
        let is_contra_row = |row: usize| {
            let words = self
                .grid
                .rows
                .get(row)
                .map(|row| row.label.words.as_slice());
            words.is_some_and(|words| match kind {
                Some(TotalKind::Net | TotalKind::Ruled) => is_contra(words),
                _ => words.first().is_some_and(|word| word == "less"),
            })
        };
        let plain: Vec<Term> = rows
            .iter()
            .map(|row| Term {
                row: *row,
                is_negated: false,
            })
            .collect();
        let signed: Vec<Term> = rows
            .iter()
            .map(|row| Term {
                row: *row,
                is_negated: is_contra_row(*row),
            })
            .collect();
        let negated = signed.iter().filter(|term| term.is_negated).count();
        if negated == 0 || negated == signed.len() {
            vec![plain]
        } else {
            vec![plain, signed]
        }
    }

    fn evaluate(&self, target: usize, terms: Vec<Term>, tried: f64) -> Group {
        let outcomes: Vec<Outcome> = (0..self.grid.columns.len())
            .map(|column| check_sum(self.grid, target, &terms, column))
            .collect();
        let outcomes = self.without_unproven_dashes(&terms, outcomes);
        let outcomes = self.without_copies(target, &terms, outcomes);
        let hints: Vec<Hint> = (0..self.grid.columns.len())
            .map(|column| hint(self.grid, target, &terms, column))
            .collect();
        let echoes = hints.iter().filter_map(|hint| match hint {
            Hint::Supports(chance) => Some(*chance),
            _ => None,
        });
        let mut group = Group {
            target,
            terms,
            outcomes,
            standing: Standing::Unsettled,
            chance: 1.0,
            echoes: echoes.clone().count(),
            doubts: hints
                .iter()
                .filter(|hint| **hint == Hint::Contradicts)
                .count(),
        };
        let by_accident: f64 = group
            .checks()
            .filter(|check| check.holds)
            .map(|check| check.chance)
            .chain(echoes)
            .product();
        group.chance = (by_accident * tried).min(1.0);
        group
    }

    /// Refuses each failed sum with a dash that can stand for a missing number.
    ///
    /// A dash stands for zero when the same row has a dash in a column that
    /// adds up.
    fn without_unproven_dashes(&self, terms: &[Term], outcomes: Vec<Outcome>) -> Vec<Outcome> {
        let has_dash = |row: usize, column: usize| {
            let row = self.grid.rows.get(row);
            row.is_some_and(|row| row.value(column) == CellValue::Dash)
        };
        let proving: Vec<usize> = outcomes
            .iter()
            .enumerate()
            .filter(|(_, outcome)| {
                matches!(outcome, Outcome::Checked(check) if check.holds && check.chance < 1.0)
            })
            .map(|(column, _)| column)
            .collect();
        let is_zero = |row: usize| proving.iter().any(|column| has_dash(row, *column));
        let is_proven = |column: usize| {
            let mut dashes = terms.iter().filter(|term| has_dash(term.row, column));
            dashes.all(|term| is_zero(term.row))
        };
        outcomes
            .iter()
            .enumerate()
            .map(|(column, outcome)| match outcome {
                Outcome::Checked(check) if check.has_dash && !check.holds && !is_proven(column) => {
                    Outcome::Refused(Abstention::AmbiguousGrouping)
                }
                _ => *outcome,
            })
            .collect()
    }

    /// Whether an addend is itself the sum of the rows after it, up to the
    /// total. The layout then lost its levels, and the plain sum counts rows
    /// twice.
    fn has_nested_total(&self, group: &Group) -> bool {
        let mut rows = group.terms.clone();
        rows.push(Term {
            row: group.target,
            is_negated: false,
        });
        (0..rows.len()).any(|index| {
            let Some((parent, after)) = rows.get(index..).and_then(<[Term]>::split_first) else {
                return false;
            };
            (2..=after.len()).any(|count| {
                let inner = after.get(..count).unwrap_or_default();
                (0..self.grid.columns.len()).any(|column| {
                    matches!(
                        check_sum(self.grid, parent.row, inner, column),
                        Outcome::Checked(check) if check.holds && check.chance < 1.0
                    )
                })
            })
        })
    }

    /// Whether one row of the table, added or left out, makes the sum hold in
    /// every column and makes no column worse. The layout was then misread, and
    /// no number is wrong.
    fn is_one_row_off(&self, group: &Group) -> bool {
        if group.failures() == 0 {
            return false;
        }
        let is_better = |terms: &[Term]| {
            group.outcomes.iter().enumerate().all(|(column, outcome)| {
                let Outcome::Checked(before) = outcome else {
                    return true;
                };
                match check_sum(self.grid, group.target, terms, column) {
                    Outcome::Checked(after) if after.holds => {
                        let (before_size, after_size) = (before.misfit(), after.misfit());
                        after_size < before_size || before.holds && after_size <= before_size
                    }
                    _ => false,
                }
            })
        };
        (0..self.roles.len())
            .filter(|row| *row != group.target)
            .any(|row| {
                let mut terms = group.terms.clone();
                terms.retain(|term| term.row != row);
                if terms.len() == group.terms.len() {
                    terms.push(Term {
                        row,
                        is_negated: false,
                    });
                }
                is_better(&terms)
            })
    }

    /// Whether an addend of `group` already depends on its total.
    fn makes_cycle(&self, group: &Group) -> bool {
        let mut reached = vec![group.target];
        let mut next = 0;
        while let Some(row) = reached.get(next).copied() {
            next += 1;
            let outputs = self
                .groups
                .iter()
                .filter(|other| other.standing != Standing::Unsettled)
                .filter(|other| other.terms.iter().any(|term| term.row == row))
                .map(|other| other.target);
            for output in outputs {
                if !reached.contains(&output) {
                    reached.push(output);
                }
            }
        }
        group.terms.iter().any(|term| reached.contains(&term.row))
    }
}

/// Whether two equally good groupings give different totals for a failed check.
fn disagrees(better: &Group, other: &Group) -> bool {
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

/// Whether one wrong subtotal explains both failures. It makes its own sum and
/// the sum above it wrong by the same amount in opposite directions.
fn shares_one_error(left: &Group, right: &Group) -> bool {
    let adds = |group: &Group, row: usize| group.terms.iter().any(|term| term.row == row);
    (adds(left, right.target) || adds(right, left.target))
        && left
            .outcomes
            .iter()
            .zip(&right.outcomes)
            .all(|pair| match pair {
                (Outcome::Checked(left), Outcome::Checked(right))
                    if !left.holds || !right.holds =>
                {
                    left.residual
                        .checked_add(right.residual)
                        .is_some_and(Fixed::is_zero)
                }
                _ => true,
            })
}

fn prefixes(rows: &[usize]) -> Vec<Vec<usize>> {
    (2..=rows.len())
        .filter_map(|count| rows.get(..count).map(<[usize]>::to_vec))
        .collect()
}
