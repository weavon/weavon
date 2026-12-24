use std::f64::consts::PI;

use crate::VectorError;
use crate::scene::{LineCap, LineJoin, PathSeg, Stroke, Transform};

use super::FlattenBudget;
use super::dash::apply_dash_pattern;
use super::flatten::{Subpath, flatten_path};

/// Converts a stroked path into filled offset polygons in local user space.
pub(super) fn stroke_to_polygons(
    segs: &[PathSeg],
    stroke: &Stroke,
    tol: f64,
    full_xform: Transform,
    width: u32,
    height: u32,
    budget: &mut FlattenBudget<'_>,
) -> Result<Vec<Vec<(f64, f64)>>, VectorError> {
    let hw = stroke.width * 0.5;
    if !(hw > 0.0 && hw.is_finite()) {
        return Ok(Vec::new());
    }
    let raw_subpaths = flatten_path(segs, Transform::identity(), tol, None, budget)?;
    let subpaths = if !stroke.dash_array.is_empty() {
        apply_dash_pattern(
            raw_subpaths,
            &stroke.dash_array,
            stroke.dash_offset,
            hw,
            stroke.miter_limit,
            full_xform,
            width,
            height,
        )
    } else {
        raw_subpaths
    };

    let mut out = Vec::new();
    for sp in subpaths {
        stroke_subpath(
            &sp,
            hw,
            stroke.cap,
            stroke.join,
            stroke.miter_limit,
            budget,
            &mut out,
        )?;
    }
    Ok(out)
}

/// Liang-Barsky parametric clipping of segment `(a, b)` against axis-aligned
/// `rect = (min_x, min_y, max_x, max_y)`, returning `Some((t0, t1))` with
/// `0.0 <= t0 <= t1 <= 1.0`, or `None` if completely outside.
pub(super) fn clip_segment_liang_barsky(
    a: (f64, f64),
    b: (f64, f64),
    rect: (f64, f64, f64, f64),
) -> Option<(f64, f64)> {
    if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
        return None;
    }
    let (min_x, min_y, max_x, max_y) = rect;
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    for (p, q) in [
        (-dx, a.0 - min_x),
        (dx, max_x - a.0),
        (-dy, a.1 - min_y),
        (dy, max_y - a.1),
    ] {
        if p.abs() <= 1e-18 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    (t0 <= t1 && t0.is_finite() && t1.is_finite()).then_some((t0, t1))
}

fn stroke_subpath(
    sp: &Subpath,
    hw: f64,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f64,
    budget: &mut FlattenBudget<'_>,
    out: &mut Vec<Vec<(f64, f64)>>,
) -> Result<(), VectorError> {
    // Deduplicate consecutive identical points.
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(sp.pts.len());
    for &p in &sp.pts {
        if pts
            .last()
            .is_none_or(|&prev| (p.0 - prev.0).hypot(p.1 - prev.1) > 1e-9)
        {
            pts.push(p);
        }
    }
    if sp.closed
        && pts.len() > 2
        && let (Some(&first), Some(&last)) = (pts.first(), pts.last())
        && (first.0 - last.0).hypot(first.1 - last.1) <= 1e-9
    {
        pts.pop();
    }
    let Some(&p0) = pts.first() else {
        return Ok(());
    };
    if pts.len() == 1 {
        // Zero-length subpath: draw cap only for Round/Square.
        let p = p0;
        match cap {
            LineCap::Butt => {}
            LineCap::Square => {
                budget.try_take(4)?;
                out.push(vec![
                    (p.0 - hw, p.1 - hw),
                    (p.0 + hw, p.1 - hw),
                    (p.0 + hw, p.1 + hw),
                    (p.0 - hw, p.1 + hw),
                ]);
            }
            LineCap::Round => {
                budget.try_take(16)?;
                let mut ring = vec![(p.0 + hw, p.1)];
                push_arc(&mut ring, p, hw, 0.0, 2.0 * PI, 16);
                out.push(ring);
            }
        }
        return Ok(());
    }
    budget.try_take(pts.len())?;

    // Build segment tangent and left-normal vectors.
    let seg_count = if sp.closed { pts.len() } else { pts.len() - 1 };
    let mut normals = Vec::with_capacity(seg_count);
    let mut tangents = Vec::with_capacity(seg_count);
    let pt_at = |s: &[(f64, f64)], i: usize| s.get(i).copied().unwrap_or((0.0, 0.0));
    for i in 0..seg_count {
        let a = pt_at(&pts, i);
        let next_i = if i + 1 >= pts.len() { 0 } else { i + 1 };
        let b = pt_at(&pts, next_i);
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = dx.hypot(dy).max(1e-12);
        let tx = dx / len;
        let ty = dy / len;
        tangents.push((tx, ty));
        normals.push((-ty, tx));
    }

    let mut left: Vec<(f64, f64)> = Vec::new();
    let mut right: Vec<(f64, f64)> = Vec::new();

    let n_start = pt_at(&normals, 0);
    if !sp.closed {
        left.push((p0.0 + n_start.0 * hw, p0.1 + n_start.1 * hw));
        right.push((p0.0 - n_start.0 * hw, p0.1 - n_start.1 * hw));
    }
    // A closed contour also has a join at its first point.
    for i in usize::from(!sp.closed)..seg_count {
        let prev = if i == 0 { seg_count - 1 } else { i - 1 };
        let p = pt_at(&pts, i);
        let n1 = pt_at(&normals, prev);
        let n2 = pt_at(&normals, i);
        let t1 = pt_at(&tangents, prev);
        let t2 = pt_at(&tangents, i);
        let cross = t1.0 * t2.1 - t1.1 * t2.0;
        for (contour, side) in [(&mut left, 1.0), (&mut right, -1.0)] {
            add_join(
                contour,
                p,
                (n1.0 * side, n1.1 * side),
                (n2.0 * side, n2.1 * side),
                hw,
                join,
                miter_limit,
                cross * side < 0.0,
            );
        }
    }
    if sp.closed {
        right.reverse();
        out.push(left);
        out.push(right);
        return Ok(());
    }

    // Close an open subpath as left forward, end cap, right backward, start cap.
    let p_end = pts.last().copied().unwrap_or(p0);
    let n_end = normals.last().copied().unwrap_or(n_start);
    let t_end = tangents.last().copied().unwrap_or((1.0, 0.0));
    left.push((p_end.0 + n_end.0 * hw, p_end.1 + n_end.1 * hw));
    right.push((p_end.0 - n_end.0 * hw, p_end.1 - n_end.1 * hw));
    add_cap(&mut left, p_end, n_end, t_end, hw, cap);
    left.extend(right.iter().rev());
    let t_start = pt_at(&tangents, 0);
    add_cap(
        &mut left,
        p0,
        (-n_start.0, -n_start.1),
        (-t_start.0, -t_start.1),
        hw,
        cap,
    );
    out.push(left);
    Ok(())
}

/// Adds the `steps - 1` inner points of an arc around `center`.
fn push_arc(
    contour: &mut Vec<(f64, f64)>,
    center: (f64, f64),
    radius: f64,
    start: f64,
    sweep: f64,
    steps: usize,
) {
    for k in 1..steps {
        let angle = start + sweep * (k as f64 / steps as f64);
        contour.push((
            center.0 + radius * angle.cos(),
            center.1 + radius * angle.sin(),
        ));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "a line join needs the point, the two normals, the half width, the join kind and the miter limit"
)]
fn add_join(
    contour: &mut Vec<(f64, f64)>,
    p: (f64, f64),
    n1: (f64, f64),
    n2: (f64, f64),
    hw: f64,
    join: LineJoin,
    miter_limit: f64,
    is_outer: bool,
) {
    let p1 = (p.0 + n1.0 * hw, p.1 + n1.1 * hw);
    let p2 = (p.0 + n2.0 * hw, p.1 + n2.1 * hw);
    let dot = (n1.0 * n2.0 + n1.1 * n2.1).clamp(-1.0, 1.0);
    if dot > 0.9999 {
        contour.push(p2);
        return;
    }
    if !is_outer {
        // Inner side of bend: bevel through the vertex to avoid loops.
        contour.push(p1);
        contour.push(p);
        contour.push(p2);
        return;
    }
    contour.push(p1);
    match join {
        LineJoin::Bevel => {
            contour.push(p2);
        }
        LineJoin::Miter => {
            let denom = 1.0 + dot;
            let ratio_sq = if denom > 1e-12 {
                2.0 / denom
            } else {
                f64::INFINITY
            };
            if ratio_sq <= miter_limit * miter_limit {
                let scale = hw / denom;
                contour.push((p.0 + (n1.0 + n2.0) * scale, p.1 + (n1.1 + n2.1) * scale));
            }
            contour.push(p2);
        }
        LineJoin::Round => {
            let a1 = n1.1.atan2(n1.0);
            let a2 = n2.1.atan2(n2.0);
            let mut delta = a2 - a1;
            if delta > PI {
                delta -= 2.0 * PI;
            } else if delta < -PI {
                delta += 2.0 * PI;
            }
            let steps = ((delta.abs() / (PI / 8.0)).ceil() as usize).clamp(2, 16);
            push_arc(contour, p, hw, a1, delta, steps);
            contour.push(p2);
        }
    }
}

fn add_cap(
    contour: &mut Vec<(f64, f64)>,
    p: (f64, f64),
    normal: (f64, f64),
    tangent: (f64, f64),
    hw: f64,
    cap: LineCap,
) {
    match cap {
        LineCap::Butt => {}
        LineCap::Square => {
            let ext_x = tangent.0 * hw;
            let ext_y = tangent.1 * hw;
            contour.push((p.0 + normal.0 * hw + ext_x, p.1 + normal.1 * hw + ext_y));
            contour.push((p.0 - normal.0 * hw + ext_x, p.1 - normal.1 * hw + ext_y));
        }
        LineCap::Round => {
            let start = normal.1.atan2(normal.0);
            // Sweep toward `tangent` by pi radians.
            let cross = normal.0 * tangent.1 - normal.1 * tangent.0;
            let dir = if cross >= 0.0 { 1.0 } else { -1.0 };
            push_arc(contour, p, hw, start, dir * PI, 8);
        }
    }
}
