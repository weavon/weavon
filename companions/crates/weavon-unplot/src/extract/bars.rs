use super::{
    AmbiguousMarks, Coordinate, Key, Path, Plot, Point, Rect, RefusalReason, Scale, Table, sample,
};
use crate::{ChartKind, Estimate, Stack, Unit, axes::parse_tick, geometry::EPS};
use std::collections::BTreeSet;

type Bar<'a> = (&'a Path, Rect);
fn touches(plot: &Plot, bars: &[Bar], x: bool) -> bool {
    let Some(zero) = plot.axis(x).zero() else {
        return false;
    };
    bars.iter().any(|(_, r)| {
        let (a, b) = r.range(x);
        (a - zero).abs() <= EPS || (b - zero).abs() <= EPS
    })
}
pub(super) fn supported(plot: &Plot, bars: &[Bar]) -> bool {
    plot.x.scale == Scale::Categorical
        || plot.y.scale == Scale::Categorical
        || (bars
            .iter()
            .any(|(_, r)| (r.width() - r.height()).abs() > EPS)
            && (touches(plot, bars, false) || touches(plot, bars, true)))
}

struct Segment<'a> {
    path: &'a Path,
    r: Rect,
    near: f64,
    far: f64,
    category: usize,
    side: bool,
}

fn measure(plot: &Plot, b: &Segment, x: bool, previous: f64) -> Result<Estimate, RefusalReason> {
    let axis = plot.axis(x);
    let end = axis.estimate(b.far).ok_or(AmbiguousMarks)?;
    if axis.zero() == Some(previous) {
        return Ok(end);
    }
    let base = axis.estimate(previous).ok_or(AmbiguousMarks)?;
    Ok(Estimate {
        value: end.value - base.value,
        low: end.low - base.high,
        high: end.high - base.low,
    })
}
fn total_label(
    plot: &Plot,
    p: Point,
    total: Estimate,
    x: bool,
    side: bool,
) -> Result<Option<String>, RefusalReason> {
    let mut found = None;
    for t in &plot.fig.text {
        let c = t.bounds.center();
        let distance = (c.at(x) - p.at(x)) * if side { 1. } else { -1. };
        if !(0.0..=15.).contains(&distance) || (p.at(!x) - c.at(!x)).abs() > 3. {
            continue;
        }
        let Some((v, unit)) = parse_tick(&t.text) else {
            continue;
        };
        if unit != plot.axis(x).unit && unit != Unit::Plain || found.is_some() {
            return Err(AmbiguousMarks);
        }
        if !(total.low..=total.high).contains(&v) {
            return Err(RefusalReason::InconsistentTotal);
        }
        found = Some(t.text.clone());
    }
    Ok(found)
}

pub(super) fn read(
    plot: &Plot,
    bars: Vec<Bar>,
    table: &mut Table,
) -> Result<(ChartKind, bool, Vec<Stack>), RefusalReason> {
    let x = match (plot.x.scale, plot.y.scale) {
        (Scale::Categorical, Scale::Linear) => false,
        (Scale::Linear, Scale::Categorical) => true,
        (Scale::Linear, Scale::Linear)
            if touches(plot, &bars, false) != touches(plot, &bars, true) =>
        {
            touches(plot, &bars, true)
        }
        _ => return Err(AmbiguousMarks),
    };
    let axis = plot.axis(x);
    let category = plot.axis(!x);
    let zero = axis.zero().ok_or(AmbiguousMarks)?;
    if zero < axis.range.0 - EPS || zero > axis.range.1 + EPS || axis.unit == Unit::Date {
        return Err(RefusalReason::BrokenAxis);
    }
    let mut segments = Vec::new();
    for (path, r) in bars {
        if !r.corners().iter().all(|p| plot.frame.contains(*p))
            || path
                .clip
                .is_some_and(|clip| !r.corners().iter().all(|p| clip.contains(*p)))
        {
            return Err(AmbiguousMarks);
        }
        let (a, b) = r.range(x);
        if a < zero - EPS && b > zero + EPS {
            return Err(AmbiguousMarks);
        }
        let side = a + b >= 2. * zero;
        let (near, far) = if side { (a, b) } else { (b, a) };
        let center = r.center().at(!x);
        let index = if category.scale == Scale::Categorical {
            let t = category.closest(center).ok_or(AmbiguousMarks)?;
            category
                .ticks
                .partition_point(|other| other.position < t.position)
        } else {
            segments.len()
        };
        segments.push(Segment {
            path,
            r,
            near,
            far,
            side,
            category: index,
        });
    }
    segments.sort_by(|a, b| {
        a.r.center()
            .at(!x)
            .total_cmp(&b.r.center().at(!x))
            .then(a.side.cmp(&b.side))
            .then_with(|| (a.near - zero).abs().total_cmp(&(b.near - zero).abs()))
    });
    let mut stacks = Vec::new();
    let mut categories = BTreeSet::new();
    let mut grouped = false;
    let mut remaining = segments.as_slice();
    let mut previous = None::<(f64, f64, bool)>;
    let mut tiled = true;
    let mut grid_edges = Vec::<f64>::new();
    while let Some(first) = remaining.first() {
        let (start, end) = first.r.range(!x);
        if let Some((left, right, side)) = previous
            && start < right - EPS
            && ((left - start).abs() > EPS || (right - end).abs() > EPS || side == first.side)
        {
            return Err(AmbiguousMarks);
        }
        if let Some((_, right, _)) = previous {
            tiled &= (start - right).abs() <= EPS;
        }
        previous = Some((start, end, first.side));
        let count = remaining
            .iter()
            .take_while(|b| {
                let (s, e) = b.r.range(!x);
                (s - start).abs() <= EPS && (e - end).abs() <= EPS && first.side == b.side
            })
            .count();
        let (parts, rest) = remaining.split_at(count);
        remaining = rest;
        grouped |= !categories.insert(first.category);
        let mut edge = zero;
        let mut seen = BTreeSet::new();
        let mut sum = 0.;
        for b in parts {
            if (b.near - edge).abs() > axis.quantum / 2. + axis.residual + 1e-7 {
                return Err(AmbiguousMarks);
            }
            let value = measure(plot, b, x, edge)?;
            edge = b.far;
            sum += value.value;
            let key = Key::paint(b.path, None, 0.).ok_or(AmbiguousMarks)?;
            if !seen.insert(key.clone()) {
                return Err(AmbiguousMarks);
            }
            let mut pos = b.r.center();
            if x {
                pos.x = edge
            } else {
                pos.y = edge
            }
            let mut point = sample(plot, pos, b.r)?;
            if x {
                point.x = Coordinate::Number(value)
            } else {
                point.y = Coordinate::Number(value)
            }
            if parts.len() > 1 {
                point.stack = Some(stacks.len())
            }
            table.insert(plot, key, point)?;
        }
        if grid_edges.is_empty() {
            grid_edges.extend(parts.iter().map(|p| p.far));
        }
        tiled &= parts.len() > 1
            && parts.len() == grid_edges.len()
            && parts
                .iter()
                .zip(&grid_edges)
                .all(|(p, edge)| (p.far - edge).abs() <= EPS);
        if parts.len() > 1 {
            let total = axis.estimate(edge).ok_or(AmbiguousMarks)?;
            if !(total.low..=total.high).contains(&sum) {
                return Err(RefusalReason::InconsistentTotal);
            }
            let (lo, hi) = (edge.min(zero), edge.max(zero));
            let bounds = if x {
                Rect::new(lo, start, hi, end)
            } else {
                Rect::new(start, lo, end, hi)
            };
            let mut tip = bounds.center();
            if x {
                tip.x = edge
            } else {
                tip.y = edge
            }
            let label = total_label(plot, tip, total, x, first.side)?;
            stacks.push(Stack {
                bounds,
                total,
                error: None,
                label,
            });
        }
    }
    if tiled && stacks.len() >= 2 {
        return Err(RefusalReason::NotChart);
    }
    let kind = if !stacks.is_empty() {
        ChartKind::StackedBar
    } else if grouped {
        ChartKind::GroupedBar
    } else {
        ChartKind::Bar
    };
    Ok((kind, x, stacks))
}
