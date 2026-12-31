use crate::{
    BoundedVec, EffectKind, EvaluatedPath, Fuel, PaintItem, PathOp, Result,
    units::{Point, Rect, div_round},
};

fn cross((a, b): Point, (c, d): Point, (x, y): Point) -> i64 {
    (c - a) * (y - b) - (d - b) * (x - a)
}
fn add(poly: &mut BoundedVec<Point>, p: Point, f: &mut Fuel) -> Result<()> {
    f.step(1)?;
    if poly.last() != Some(&p) {
        poly.push(p, f)?
    }
    Ok(())
}
fn middle((a, b): Point, (c, d): Point) -> Point {
    ((a + c) / 2, (b + d) / 2)
}
fn flatten(
    [a, b, c, d]: [Point; 4],
    poly: &mut BoundedVec<Point>,
    depth: u8,
    f: &mut Fuel,
) -> Result<()> {
    f.step(1)?;
    let bend =
        |a: Point, b: Point, c: Point| (a.0 - 2 * b.0 + c.0).abs().max((a.1 - 2 * b.1 + c.1).abs());
    if depth == 0 || bend(a, b, c).max(bend(b, c, d)) <= 4 {
        return add(poly, d, f);
    }
    let (ab, bc, cd) = (middle(a, b), middle(b, c), middle(c, d));
    let (abc, bcd) = (middle(ab, bc), middle(bc, cd));
    let mid = middle(abc, bcd);
    flatten([a, ab, abc, mid], poly, depth - 1, f)?;
    flatten([mid, bcd, cd, d], poly, depth - 1, f)
}
fn contains(contour: &[Point], p: Point, f: &mut Fuel) -> Result<bool> {
    let mut inside = false;
    for pair in contour.windows(2) {
        f.step(1)?;
        let twice = |(x, y): Point| (2 * x, 2 * y);
        let (a, b) = (twice(pair[0]), twice(pair[1]));
        let det = cross(a, b, p);
        if det == 0
            && (a.0.min(b.0)..=a.0.max(b.0)).contains(&p.0)
            && (a.1.min(b.1)..=a.1.max(b.1)).contains(&p.1)
        {
            return Ok(true);
        }
        if (a.1 > p.1) != (b.1 > p.1) && (det > 0) == (b.1 > a.1) {
            inside = !inside
        }
    }
    Ok(inside)
}
fn enclosed(boundary: &[Point], line: &[Point], f: &mut Fuel) -> Result<bool> {
    let Some(&(x, y)) = line.first() else {
        return Ok(true);
    };
    if !contains(boundary, (2 * x, 2 * y), f)? {
        return Ok(false);
    }
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut cuts = BoundedVec::new();
        for edge in boundary.windows(2) {
            f.step(1)?;
            let (p, q) = (edge[0], edge[1]);
            let side = cross(a, b, p);
            if side.signum() * cross(a, b, q).signum() < 0
                && cross(p, q, a).signum() * cross(p, q, b).signum() < 0
            {
                return Ok(false);
            }
            if side == 0 && a.min(b) < p && p < a.max(b) {
                cuts.push(p, f)?
            }
        }
        f.step(
            cuts.len()
                .saturating_mul(cuts.len().max(1).ilog2() as usize + 1),
        )?;
        cuts.sort_unstable();
        let mut prev = a.min(b);
        for &p in cuts.iter().chain(core::iter::once(&a.max(b))) {
            if !contains(boundary, (prev.0 + p.0, prev.1 + p.1), f)? {
                return Ok(false);
            }
            prev = p;
        }
    }
    Ok(true)
}
fn outer(poly: &[Point], starts: &[usize], f: &mut Fuel) -> Result<Option<BoundedVec<Point>>> {
    let mut best = 0..0;
    let mut area = 0;
    for ends in starts.windows(2) {
        let range = ends[0]..ends[1];
        f.step(1 + range.len())?;
        let points = &poly[range.clone()];
        if points.len() < 4 || points.first() != points.last() {
            continue;
        }
        let twice = points
            .windows(2)
            .map(|p| cross((0, 0), p[0], p[1]) as i128)
            .sum::<i128>()
            .abs();
        if twice > area {
            best = range;
            area = twice
        }
    }
    if best.is_empty() {
        return Ok(None);
    }
    let boundary = &poly[best.clone()];
    for ends in starts.windows(2) {
        if ends[0] != best.start && !enclosed(boundary, &poly[ends[0]..ends[1]], f)? {
            return Ok(None);
        }
    }
    let mut result = BoundedVec::new();
    result.extend_from_slice(boundary, f)?;
    Ok(Some(result))
}
fn hull(points: &mut [Point], f: &mut Fuel) -> Result<BoundedVec<Point>> {
    let mut out = BoundedVec::new();
    if points.is_empty() {
        return Ok(out);
    }
    f.step(
        points
            .len()
            .saturating_mul(points.len().ilog2() as usize + 1),
    )?;
    points.sort_unstable();
    if points.first() == points.last() {
        out.push(points[0], f)?;
        return Ok(out);
    }
    for rev in [false, true] {
        let end = out.len() + 2;
        for i in 0..points.len() {
            f.step(1)?;
            let p = points[if rev { points.len() - 1 - i } else { i }];
            while out.len() >= end && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0 {
                f.step(1)?;
                out.pop();
            }
            add(&mut out, p, f)?;
        }
        out.pop();
    }
    if let Some(&p) = out.first() {
        add(&mut out, p, f)?
    }
    Ok(out)
}
pub fn wrap_polygon_21600(
    paths: &[EvaluatedPath],
    bounds: Rect,
    f: &mut Fuel,
) -> Result<BoundedVec<Point>> {
    outline(paths, bounds, &[], f)
}
pub(crate) fn outline(
    paths: &[EvaluatedPath],
    [x, y, w, h]: Rect,
    effects: &[PaintItem],
    f: &mut Fuel,
) -> Result<BoundedVec<Point>> {
    let axis = |v: i64, o: i64, s: i64| {
        if s <= 0 {
            0
        } else {
            div_round((v as i128 - o as i128) * 21600, s as i128).clamp(0, 21600) as i64
        }
    };
    let pt = |a, b| (axis(a, x, w), axis(b, y, h));
    let mut poly = BoundedVec::new();

    let mut starts = BoundedVec::new();

    for path in paths {
        f.step(1)?;
        let mut first = poly.len();
        let mut current = pt(0, 0);
        if path
            .ops
            .first()
            .is_some_and(|op| !matches!(op, PathOp::MoveTo(..)))
        {
            starts.push(first, f)?;
            poly.push(current, f)?;
        }
        for &op in path.ops.iter() {
            f.step(1)?;
            match op {
                PathOp::MoveTo(a, b) => {
                    first = poly.len();
                    starts.push(first, f)?;
                    poly.push(pt(a, b), f)?;
                }
                PathOp::LineTo(a, b) => add(&mut poly, pt(a, b), f)?,
                PathOp::QuadTo(a, b, c, d) => {
                    let q = pt(a, b);
                    let p = pt(c, d);
                    let mix = |r: Point| ((r.0 + 2 * q.0) / 3, (r.1 + 2 * q.1) / 3);
                    flatten([current, mix(current), mix(p), p], &mut poly, 9, f)?
                }
                PathOp::CubicTo(a, b, c, d, e, g) => {
                    flatten([current, pt(a, b), pt(c, d), pt(e, g)], &mut poly, 9, f)?
                }
                PathOp::Close => {
                    if let Some(&p) = poly.get(first) {
                        add(&mut poly, p, f)?
                    }
                }
            }
            current = poly.last().copied().unwrap_or_default();
        }
    }
    for effect in effects {
        f.step(1)?;
        if effect.kind == EffectKind::InnerShadow {
            continue;
        }
        let [l, t, a, b] = effect.bounds_emu;
        poly.extend_from_slice(&[pt(l, t), pt(l + a, t), pt(l + a, t + b), pt(l, t + b)], f)?;
        starts.push(poly.len() - 4, f)?;
    }
    if starts.len() > 1 {
        starts.push(poly.len(), f)?;
        if let Some(boundary) = outer(&poly, &starts, f)? {
            return Ok(boundary);
        }
        return hull(&mut poly, f);
    }
    if let Some(&p) = poly.first() {
        add(&mut poly, p, f)?
    }
    Ok(poly)
}
