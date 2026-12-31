use crate::{Command::*, Marker, Path, Point, geometry::EPS};

pub(crate) fn marker(p: &Path) -> Option<(Marker, Point, f64)> {
    let b = p.bounds()?;
    let size = b.width().max(b.height());
    let c = b.center();
    if !(0.2..=22.).contains(&size) || b.height().min(b.width()) < size * 0.4 {
        return None;
    }
    if p.rectangle().is_some() && (b.width() - b.height()).abs() <= EPS {
        return Some((Marker::Square, c, size));
    }
    let cmds = p.commands.strip_suffix(&[Close]).unwrap_or(&p.commands);
    let [MoveTo(start), rest @ ..] = cmds else {
        return None;
    };
    if let [LineTo(a), MoveTo(d), LineTo(e)] = rest {
        let mid = |a: Point, b: Point| Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        if !mid(*start, *a).near(c) || !mid(*d, *e).near(c) {
            return None;
        }
        let dot = (a.x - start.x) * (d.x - e.x) + (a.y - start.y) * (d.y - e.y);
        if dot.abs() > size * EPS {
            return None;
        }
        let marker = if (a.x - start.x).abs() <= EPS || (a.y - start.y).abs() <= EPS {
            Marker::Plus
        } else {
            Marker::Cross
        };
        return Some((marker, c, size));
    }
    if matches!(rest.len(), 4 | 8)
        && rest.iter().all(|cmd| matches!(cmd, CurveTo(..)))
        && matches!(rest.last(),Some(CurveTo(_,_,end)) if start.near(*end))
        && (b.width() - b.height()).abs() < size * 0.15
    {
        let radius = size / 2.;
        let on_circle = |cmd: &crate::Command| match cmd {
            CurveTo(_, _, end) => {
                ((end.x - c.x).hypot(end.y - c.y) - radius).abs() <= radius * 0.12
            }
            _ => false,
        };
        if rest.iter().all(on_circle) {
            return Some((Marker::Circle, c, size));
        }
    }
    let rest = match rest {
        [body @ .., LineTo(end)] if end.near(*start) => body,
        _ if p.fill.is_some() || p.commands.last() == Some(&Close) => rest,
        _ => return None,
    };
    match rest {
        [LineTo(a), LineTo(d)] => Some((
            Marker::Triangle,
            Point::new((start.x + a.x + d.x) / 3., (start.y + a.y + d.y) / 3.),
            size,
        )),
        [LineTo(a), LineTo(d), LineTo(e)]
            if [*start, *a, *d, *e]
                .iter()
                .all(|p| (p.x - c.x).abs() <= EPS || (p.y - c.y).abs() <= EPS) =>
        {
            Some((Marker::Diamond, c, size))
        }
        _ => None,
    }
}

pub(super) fn check_box(
    path: &Path,
    rect: crate::Rect,
    lines: &[crate::Rect],
) -> Result<(), crate::RefusalReason> {
    for x in [true, false] {
        let (lo, hi) = rect.range(x);
        let (left, right) = rect.range(!x);
        let mut median = false;
        let mut lower = false;
        let mut upper = false;
        let mut through = None;
        let mut at_lower_edge = false;
        let mut at_upper_edge = false;
        for line in lines {
            let (a, b) = line.range(x);
            let (s, e) = line.range(!x);
            median |= (s - left).abs() <= EPS && (e - right).abs() <= EPS && a > lo && b < hi;
            if e - s <= EPS && (s - rect.center().at(!x)).abs() <= EPS {
                if a < lo - EPS && b > hi + EPS {
                    through = Some([a, b]);
                }
                at_lower_edge |= a < lo - EPS && (b - lo).abs() <= EPS;
                at_upper_edge |= b > hi + EPS && (a - hi).abs() <= EPS;
                lower |= a < lo - EPS && b >= lo - EPS;
                upper |= b > hi + EPS && a <= hi + EPS;
            }
        }
        if (median && lower && upper) || (at_lower_edge && at_upper_edge) {
            return Err(crate::RefusalReason::NotChart);
        }
        if path.fill.is_none()
            && let Some(ends) = through
            && ends.iter().all(|end| {
                lines.iter().any(|cap| {
                    let (s, e) = cap.range(!x);
                    e - s > EPS
                        && e - s < right - left - EPS
                        && (cap.center().at(x) - end).abs() <= EPS
                        && (cap.center().at(!x) - rect.center().at(!x)).abs() <= EPS
                })
            })
        {
            return Err(crate::RefusalReason::AmbiguousMarks);
        }
    }
    Ok(())
}
