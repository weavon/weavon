//! Column widths of a table with `w:tblLayout w:type="fixed"`.

use super::{FULL_PERCENT, PreferredWidth, TableSpec, share};
use crate::units::Twips;

/// The widths that the rows ask for, from the first column to the last, scaled to the preferred
/// width of the table. Word keeps the saved grid when the shares of a row are above the whole.
#[inline(never)]
pub(super) fn column_widths(table: &TableSpec<'_>, available: Option<Twips>) -> Vec<Twips> {
    let count = table.column_count();
    let whole = match (available, table.width) {
        (Some(width), _) => table.asked_width(width),
        (None, PreferredWidth::Fixed(width)) if width > Twips::ZERO => Some(width),
        _ => None,
    };
    let percent_base = whole.or(available);
    let shares_fit = table.rows.iter().all(|row| {
        let shares = row.parts().map(|part| match part.width {
            PreferredWidth::Percent(share) => share.max(0),
            _ => 0,
        });
        shares.fold(0, i64::saturating_add) <= FULL_PERCENT
    });
    let mut requests = vec![Vec::new(); count];
    if shares_fit {
        for part in table.rows.iter().flat_map(|row| row.parts()) {
            if part.cell.is_some_and(|cell| cell.continues_merge)
                || (percent_base.is_none() && matches!(part.width, PreferredWidth::Percent(_)))
            {
                continue;
            }
            if let Some(width) = part.width.resolve(percent_base.unwrap_or_default()) {
                requests[part.first + part.span - 1].push((part.first, width));
            }
        }
    }
    let mut widths: Vec<Twips> = Vec::with_capacity(count);
    for (column, requests) in requests.into_iter().enumerate() {
        let needed = requests
            .into_iter()
            .map(|(first, asked)| {
                let before: Twips = widths[first..].iter().copied().sum();
                (asked - before).at_least_zero()
            })
            .max();
        let saved = table.grid.get(column).copied().unwrap_or_default();
        widths.push(needed.unwrap_or(saved).at_least_zero());
    }
    if let Some(whole) = whole {
        let sum: i128 = widths.iter().map(|width| i128::from(width.0)).sum();
        if sum > i128::from(whole.0) {
            return share(whole, &widths);
        }
        if sum < i128::from(whole.0) {
            let empty = widths.iter().filter(|width| **width == Twips::ZERO).count();
            if empty == 0 {
                return share(whole, &widths);
            }
            let extra = share(whole - Twips(sum as i64), &vec![Twips(1); empty]);
            for (slot, width) in widths
                .iter_mut()
                .filter(|width| **width == Twips::ZERO)
                .zip(extra)
            {
                *slot = width;
            }
        }
    }
    widths
}
