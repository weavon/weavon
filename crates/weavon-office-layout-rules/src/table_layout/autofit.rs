//! Column widths of a table that fits its content (`w:tblLayout` absent or `autofit`).
//!
//! 1. Each cell of one column sets the least width, the widest line and the preferred width of
//!    its column.
//! 2. Cells over several columns add what their columns lack, the narrowest span first.
//! 3. The preferred width of the table, or the sum of its columns, sets the target.
//! 4. The columns widen or narrow to the target, never below their least widths.

use super::{ContentWidth, FULL_PERCENT, Part, PreferredWidth, TableSpec, share};
use crate::units::Twips;

/// The content width that Word keeps in a cell without content.
const LEAST_CONTENT: Twips = Twips(6);

/// The widest line that counts, 22 inches, which is also the largest page of Word.
const WIDEST_LINE: Twips = Twips(31_680);

/// What the cells of one column ask for.
#[derive(Clone, Copy, Debug, Default)]
struct Column {
    /// The least width that holds the widest unbreakable part.
    least: Twips,
    /// The width of the widest line that does not wrap.
    widest: Twips,
    /// The widest line of the cells without a preferred width.
    widest_auto: Twips,
    asked: Asked,
}

/// The preferred width of a column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Asked {
    #[default]
    Nothing,
    Width(Twips),
    /// Fiftieths of a percent, and the width that they give when the table's width is known.
    Share(i64, Twips),
}

impl Asked {
    fn width(self) -> Option<Twips> {
        match self {
            Self::Nothing => None,
            Self::Width(width) | Self::Share(_, width) => Some(width),
        }
    }
}

impl Column {
    /// The width of the column when the table has all the room that it needs.
    fn wanted(&self) -> Twips {
        let width = match self.asked {
            Asked::Nothing => self.widest,
            Asked::Width(width) => width.max(self.widest_auto),
            Asked::Share(_, width) => width,
        };
        width.max(self.least)
    }
}

/// A cell over several columns.
struct Spanning {
    first: usize,
    span: usize,
    width: PreferredWidth,
    least: Twips,
    widest: Twips,
}

#[inline(never)]
pub(super) fn column_widths(table: &TableSpec<'_>, available: Twips) -> Vec<Twips> {
    let count = table.column_count();
    if count == 0 {
        return Vec::new();
    }
    let room = table.room(available);
    let (mut columns, spanning) = collect(table, count);
    spread_preferred(&mut columns, &spanning);
    let whole = table.asked_width(available);
    if let Some(whole) = whole {
        resolve_shares(&mut columns, whole);
    }
    spread_content(&mut columns, &spanning, table.grid);

    let target = whole.or_else(|| implied_width(&columns).map(|width| width.min(room)));
    if let Some(target) = target {
        resolve_shares(&mut columns, target);
    }
    let wanted: Twips = columns.iter().map(Column::wanted).sum();
    let target = target.unwrap_or_else(|| wanted.min(room));
    fit(&columns, target)
}

/// The least width and the wanted width of all columns together, without a text column to fit.
#[inline(never)]
pub(super) fn content_width(table: &TableSpec<'_>) -> ContentWidth {
    let (mut columns, spanning) = collect(table, table.column_count());
    spread_preferred(&mut columns, &spanning);
    spread_content(&mut columns, &spanning, table.grid);
    ContentWidth {
        min: columns.iter().map(|column| column.least).sum(),
        max: columns.iter().map(Column::wanted).sum(),
    }
}

/// The columns after the cells of one column, and the cells over several columns with the
/// narrowest span first.
#[inline(never)]
fn collect(table: &TableSpec<'_>, count: usize) -> (Vec<Column>, Vec<Spanning>) {
    let mut columns = vec![Column::default(); count];
    let mut spanning = Vec::new();
    for part in table.rows.iter().flat_map(|row| row.parts()) {
        let spacing = spacing_of(table, &part, count);
        let (least, widest) = part.cell.map_or((Twips::ZERO, Twips::ZERO), |cell| {
            let around = cell.padding() + spacing;
            let least = match (cell.no_wrap, cell.width) {
                (true, PreferredWidth::Fixed(width)) => {
                    cell.content.min.max(width - cell.padding())
                }
                (true, _) => cell.content.max,
                (false, _) => cell.content.min,
            };
            let least = least.max(LEAST_CONTENT);
            let widest = (cell.content.max.max(least) + cell.padding()).min(WIDEST_LINE);
            (least + around, widest.max(least + cell.padding()) + spacing)
        });
        let width = match part.width {
            PreferredWidth::Fixed(width) if width > Twips::ZERO => {
                PreferredWidth::Fixed(width + spacing)
            }
            other => other,
        };
        if part.span > 1 {
            let item = Spanning {
                first: part.first,
                span: part.span,
                width,
                least,
                widest,
            };
            let pos = spanning.partition_point(|cell: &Spanning| {
                (cell.span, cell.first) <= (item.span, item.first)
            });
            spanning.insert(pos, item);
        } else if let Some(column) = columns.get_mut(part.first) {
            column.least = column.least.max(least);
            column.widest = column.widest.max(widest);
            merge_preferred(column, width, widest);
        }
    }
    (columns, spanning)
}

/// The cell spacing that a part of a row holds: one distance at each side, and one more at each
/// end of the table.
fn spacing_of(table: &TableSpec<'_>, part: &Part<'_>, count: usize) -> Twips {
    let ends = i64::from(part.first == 0) + i64::from(part.first + part.span >= count);
    Twips(table.spacing().0.saturating_mul(2 + ends))
}

fn merge_preferred(column: &mut Column, width: PreferredWidth, widest: Twips) {
    column.asked = match (width, column.asked) {
        (PreferredWidth::Fixed(new), Asked::Width(old)) => Asked::Width(new.max(old)),
        (PreferredWidth::Fixed(new), Asked::Nothing) if new > Twips::ZERO => Asked::Width(new),
        (PreferredWidth::Percent(new), Asked::Share(old, _)) => {
            Asked::Share(new.max(old), Twips::ZERO)
        }
        (PreferredWidth::Percent(new), _) if new > 0 => Asked::Share(new, Twips::ZERO),
        (_, old) => {
            if width == PreferredWidth::Auto {
                column.widest_auto = column.widest_auto.max(widest);
            }
            old
        }
    };
}

/// Gives the preferred width of each spanning cell to the columns that ask for nothing. When
/// all its columns ask for a width, the last one takes what is missing.
#[inline(never)]
fn spread_preferred(columns: &mut [Column], spanning: &[Spanning]) {
    for cell in spanning {
        let Some(slice) = columns.get_mut(cell.first..cell.first + cell.span) else {
            continue;
        };
        match cell.width {
            PreferredWidth::Fixed(width) if width > Twips::ZERO => {
                let known: Twips = slice.iter().filter_map(|column| column.asked.width()).sum();
                let rest = width - known;
                if rest > Twips::ZERO {
                    give_width(slice, rest);
                }
            }
            PreferredWidth::Percent(share) if share > 0 => give_share(slice, share),
            _ => {}
        }
    }
}

fn give_width(slice: &mut [Column], rest: Twips) {
    if slice
        .iter()
        .any(|column| matches!(column.asked, Asked::Share(..)))
    {
        return;
    }
    let weights: Vec<Twips> = open(slice).map(|column| column.widest).collect();
    if weights.is_empty() {
        if let Some(Asked::Width(width)) = slice.last_mut().map(|column| &mut column.asked) {
            *width += rest;
        }
        return;
    }
    let shares = share(rest, &weights);
    for (column, width) in open(slice).zip(shares) {
        column.asked = Asked::Width(width);
    }
}

fn give_share(slice: &mut [Column], share_of_table: i64) {
    let known: i64 = slice
        .iter()
        .map(|column| match column.asked {
            Asked::Share(share, _) => share,
            _ => 0,
        })
        .fold(0, i64::saturating_add);
    let rest = share_of_table - known;
    let weights: Vec<Twips> = open(slice).map(|column| column.widest).collect();
    if rest <= 0 || weights.is_empty() {
        return;
    }
    let shares = share(Twips(rest), &weights);
    for (column, share) in open(slice).zip(shares) {
        column.asked = Asked::Share(share.0, Twips::ZERO);
    }
}

fn open(slice: &mut [Column]) -> impl Iterator<Item = &mut Column> {
    slice
        .iter_mut()
        .filter(|column| column.asked == Asked::Nothing)
}

/// Widens the least widths and the widest lines of the columns under each spanning cell until
/// they hold its content.
#[inline(never)]
fn spread_content(columns: &mut [Column], spanning: &[Spanning], grid: &[Twips]) {
    for cell in spanning {
        let Some(slice) = columns.get_mut(cell.first..cell.first + cell.span) else {
            continue;
        };
        let least: Twips = slice.iter().map(|column| column.least).sum();
        if cell.least > least
            && let Some(saved) = grid.get(cell.first..cell.first + cell.span)
            && saved.iter().copied().sum::<Twips>() == cell.least
            && slice
                .iter()
                .zip(saved)
                .all(|(column, width)| *width >= column.wanted())
        {
            for (column, width) in slice.iter_mut().zip(saved) {
                column.least = *width;
            }
        } else if cell.least > least {
            let weights: Vec<Twips> = slice
                .iter()
                .map(|column| (column.wanted() - column.least).at_least_zero())
                .collect();
            let shares = share(cell.least - least, &weights);
            for (column, extra) in slice.iter_mut().zip(shares) {
                column.least += extra;
            }
        }
        let widest: Twips = slice.iter().map(|column| column.widest).sum();
        let asks = slice.iter().any(|column| column.asked != Asked::Nothing);
        if cell.widest > widest && !asks {
            let weights: Vec<Twips> = slice.iter().map(|column| column.widest).collect();
            let shares = share(cell.widest - widest, &weights);
            for (column, extra) in slice.iter_mut().zip(shares) {
                column.widest += extra;
            }
        }
    }
}

/// The width that a table without a preferred width takes when some columns ask for a share:
/// wide enough for the widest line of each column at its share.
fn implied_width(columns: &[Column]) -> Option<Twips> {
    let mut left = FULL_PERCENT;
    let mut others = Twips::ZERO;
    let mut widest = Twips::ZERO;
    let mut any = false;
    for column in columns {
        if let Asked::Share(share, _) = column.asked {
            any = true;
            let share = share.min(left.max(1)).max(1);
            left -= share;
            widest = widest.max(column.widest.max(column.least).scale(FULL_PERCENT, share));
        } else {
            others += column.wanted();
        }
    }
    if any && others > Twips::ZERO && left > 0 {
        widest = widest.max(others.scale(FULL_PERCENT, left));
    }
    any.then_some(widest)
}

/// Turns the shares into widths of a table that is `whole` wide. Shares above the whole together
/// lose what is too much, the last columns first.
fn resolve_shares(columns: &mut [Column], whole: Twips) {
    let mut left = FULL_PERCENT;
    for column in columns {
        if let Asked::Share(share, width) = &mut column.asked {
            *share = (*share).min(left);
            left -= *share;
            *width = whole.scale(*share, FULL_PERCENT);
        }
    }
}

/// Fits the columns to `target`.
#[inline(never)]
fn fit(columns: &[Column], target: Twips) -> Vec<Twips> {
    let wanted: Vec<Twips> = columns.iter().map(Column::wanted).collect();
    let least: Vec<Twips> = columns.iter().map(|column| column.least).collect();
    let sum = |widths: &[Twips]| widths.iter().copied().sum::<Twips>();
    if sum(&least) >= target {
        return least;
    }
    let flexible = |column: &Column| column.asked == Asked::Nothing;
    let kept: Twips = columns
        .iter()
        .zip(&wanted)
        .filter(|(column, _)| !flexible(column))
        .map(|(_, width)| *width)
        .sum();
    let flexible_least: Twips = columns
        .iter()
        .filter(|column| flexible(column))
        .map(|column| column.least)
        .sum();
    if columns.iter().any(flexible) && kept + flexible_least <= target {
        return fit_part(columns, &wanted, target - kept, flexible);
    }
    fit_part(columns, &wanted, target, |_| true)
}

/// Fits the columns that `moves` names to `target` together. The others keep their width.
#[inline(never)]
fn fit_part(
    columns: &[Column],
    wanted: &[Twips],
    target: Twips,
    moves: impl Fn(&Column) -> bool,
) -> Vec<Twips> {
    let moving: Vec<usize> = (0..columns.len())
        .filter(|&index| columns.get(index).is_some_and(&moves))
        .collect();
    let pick = |widths: &[Twips]| -> Vec<Twips> {
        moving
            .iter()
            .filter_map(|&index| widths.get(index).copied())
            .collect()
    };
    let least: Vec<Twips> = columns.iter().map(|column| column.least).collect();
    let (asks, floors) = (pick(wanted), pick(&least));
    let asked: i128 = asks.iter().map(|width| i128::from(width.0)).sum();
    let fitted: Vec<Twips> = if i128::from(target.0) >= asked {
        let extra = share(target - Twips(asked as i64), &asks);
        asks.iter()
            .zip(extra)
            .map(|(width, extra)| *width + extra)
            .collect()
    } else {
        let floor: Twips = floors.iter().copied().sum();
        let slack: Vec<Twips> = asks
            .iter()
            .zip(&floors)
            .map(|(ask, low)| *ask - *low)
            .collect();
        let shares = share(target - floor, &slack);
        floors
            .iter()
            .zip(shares)
            .map(|(low, extra)| *low + extra)
            .collect()
    };
    let mut widths = wanted.to_vec();
    for (index, width) in moving.into_iter().zip(fitted) {
        if let Some(slot) = widths.get_mut(index) {
            *slot = width;
        }
    }
    widths
}
