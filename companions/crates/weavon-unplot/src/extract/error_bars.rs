use super::{AmbiguousMarks, Plot, Rect, RefusalReason, Table};
use crate::{ErrorBar, geometry::EPS};

pub(super) fn pair(
    plot: &Plot,
    table: &mut Table,
    stacks: &mut [crate::Stack],
    horizontal: bool,
    lines: &[Rect],
) -> Result<(), RefusalReason> {
    if lines.len().saturating_mul(table.count + lines.len()) > 8_000_000 {
        return Err(RefusalReason::BudgetExceeded);
    }
    let mut used = vec![false; lines.len()];
    for (i, b) in lines.iter().enumerate() {
        let x = b.width() > b.height();
        let (lo, hi) = b.range(x);
        let fixed = b.center().at(!x);
        let mut hits = table
            .series
            .iter_mut()
            .flat_map(|s| &mut s.points)
            .filter(|p| {
                let v = p.position.at(x);
                (p.position.at(!x) - fixed).abs() <= EPS && v > lo + EPS && v < hi - EPS
            });
        let Some(point) = hits.next() else { continue };
        if hits.next().is_some() {
            return Err(AmbiguousMarks);
        }
        let axis = plot.axis(x);
        let a = axis.estimate(lo).ok_or(AmbiguousMarks)?;
        let b = axis.estimate(hi).ok_or(AmbiguousMarks)?;
        let (low, high) = if a.value < b.value { (a, b) } else { (b, a) };
        let center = axis
            .estimate(point.position.at(x))
            .ok_or(AmbiguousMarks)?
            .value;
        let slot = if let Some(index) = point.stack {
            let stack = stacks.get_mut(index).ok_or(AmbiguousMarks)?;
            if x != horizontal || center != stack.total.value {
                return Err(AmbiguousMarks);
            }
            &mut stack.error
        } else if x {
            &mut point.x_error
        } else {
            &mut point.y_error
        };
        if slot.is_some() {
            return Err(AmbiguousMarks);
        }
        *slot = Some(ErrorBar {
            minus: center - low.value,
            plus: high.value - center,
            low,
            high,
        });
        used[i] = true;
        for (j, cap) in lines.iter().enumerate() {
            let p = cap.center();
            let (s, e) = cap.range(!x);
            if e - s > EPS
                && e - s <= 24.
                && (p.at(!x) - fixed).abs() <= EPS
                && ((p.at(x) - lo).abs() <= EPS || (p.at(x) - hi).abs() <= EPS)
            {
                used[j] = true
            }
        }
    }
    if used.contains(&false) {
        return Err(AmbiguousMarks);
    }
    Ok(())
}
