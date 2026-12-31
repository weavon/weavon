use super::{AmbiguousMarks, Key, NotChart, Path, Plot, Point, Rect, RefusalReason, Table, sample};
use crate::{Command, Scale};
fn roots(a: f64, b: f64, c: f64, t: &mut Vec<f64>) {
    if a.abs() < 1e-12 {
        if b.abs() > 1e-12 {
            t.push(-c / b)
        }
    } else {
        let d = b * b - 4. * a * c;
        if d >= 0. {
            t.extend([(-b - d.sqrt()) / (2. * a), (-b + d.sqrt()) / (2. * a)])
        }
    }
}
fn sort(t: &mut Vec<f64>) {
    t.retain(|v| (0.0..=1.).contains(v));
    t.sort_by(f64::total_cmp);
    t.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
}
fn knots(points: [Point; 4]) -> Vec<f64> {
    let [p, q, r, s] = points;
    let coeff = |x: bool| {
        let [p, q, r, s] = [p, q, r, s].map(|p| p.at(x));
        (s - 3. * r + 3. * q - p, 2. * (r - 2. * q + p), q - p)
    };
    let (a, b, c) = coeff(true);
    let (d, e, f) = coeff(false);
    let mut t = vec![0., 1.];
    roots(a, b, c, &mut t);
    roots(d, e, f, &mut t);
    roots(b * d - a * e, 2. * (c * d - a * f), c * e - b * f, &mut t);
    sort(&mut t);
    t
}

fn vertices(
    start: Point,
    end: Point,
    controls: Option<(Point, Point)>,
    clip: Rect,
) -> Vec<(Point, bool)> {
    let at = |t: f64| {
        let u = 1. - t;
        let coord = |x: bool| match controls {
            None => u * start.at(x) + t * end.at(x),
            Some((a, b)) => {
                u * u * u * start.at(x)
                    + 3. * t * u * u * a.at(x)
                    + 3. * t * t * u * b.at(x)
                    + t * t * t * end.at(x)
            }
        };
        Point::new(coord(true), coord(false))
    };
    let mut t = controls.map_or_else(|| vec![0., 1.], |(a, b)| knots([start, a, b, end]));
    for pair in t.clone().windows(2) {
        for x in [true, false] {
            let (lo, hi) = clip.range(x);
            for edge in [lo, hi] {
                let (mut l, mut r) = (pair[0], pair[1]);
                let (a, b) = (at(l).at(x), at(r).at(x));
                if edge <= a.min(b) || edge >= a.max(b) {
                    continue;
                }
                for _ in 0..48 {
                    let mid = (l + r) * 0.5;
                    if (at(mid).at(x) < edge) == (a < b) {
                        l = mid
                    } else {
                        r = mid
                    }
                }
                t.push((l + r) * 0.5);
            }
        }
    }
    sort(&mut t);
    t.into_iter()
        .filter_map(|t| {
            let p = at(t);
            let inside = p.x >= clip.left - 1e-7
                && p.x <= clip.right + 1e-7
                && p.y >= clip.bottom - 1e-7
                && p.y <= clip.top + 1e-7;
            let boundary = [true, false].iter().any(|&x| {
                let (lo, hi) = clip.range(x);
                (p.at(x) - lo).abs() < 1e-7 || (p.at(x) - hi).abs() < 1e-7
            });
            inside.then_some((p, boundary && t > 0. && t < 1.))
        })
        .collect()
}
pub(super) fn read(plot: &Plot, path: &Path, table: &mut Table) -> Result<(), RefusalReason> {
    if plot.y.scale == Scale::Categorical {
        return Err(NotChart);
    }
    let key = Key::stroke(path).ok_or(NotChart)?;
    let clip = path
        .clip
        .map_or(Some(plot.frame), |r| plot.frame.intersection(r))
        .ok_or(NotChart)?;
    let mut start = Point::default();
    let mut previous = None::<Point>;
    let mut count = 0;
    for cmd in &path.commands {
        let (end, controls) = match *cmd {
            Command::MoveTo(p) => {
                start = p;
                previous = None;
                continue;
            }
            Command::LineTo(p) => (p, None),
            Command::CurveTo(a, b, p) => (p, Some((a, b))),
            _ => return Err(NotChart),
        };
        for (p, clipped) in vertices(start, end, controls, clip) {
            if previous.is_some_and(|q| (q.x - p.x).abs() < 1e-8 && (q.y - p.y).abs() < 1e-8) {
                continue;
            }
            let mut pt = sample(plot, p, Rect::from_points(p, p))?;
            pt.clipped = clipped;
            table.insert(plot, key.clone(), pt)?;
            previous = Some(p);
            count += 1;
        }
        start = end;
    }
    if count < 2 {
        return Err(AmbiguousMarks);
    }
    Ok(())
}
