use crate::VectorError;
use crate::scene::{PathSeg, Transform};

use super::FlattenBudget;

/// Flattened subpath in 2D space.
pub(super) struct Subpath {
    pub(super) pts: Vec<(f64, f64)>,
    pub(super) closed: bool,
}

/// Adaptive De Casteljau flattening of `segs` with tolerance `tol`, enforcing
/// `budget` before allocating flattened points.
pub(super) fn flatten_path(
    segs: &[PathSeg],
    xform: Transform,
    tol: f64,
    y_clip: Option<f64>,
    budget: &mut FlattenBudget<'_>,
) -> Result<Vec<Subpath>, VectorError> {
    let mut out = Vec::new();
    let mut cur_pts: Vec<(f64, f64)> = Vec::new();
    let mut cur = (0.0, 0.0);
    let mut start = (0.0, 0.0);

    for &seg in segs {
        if cur_pts.is_empty() && !matches!(seg, PathSeg::MoveTo(..) | PathSeg::Close) {
            budget.try_take(1)?;
            cur_pts.push(cur);
            start = cur;
        }
        match seg {
            PathSeg::MoveTo(x, y) => {
                if cur_pts.len() >= 2 {
                    out.push(Subpath {
                        pts: std::mem::take(&mut cur_pts),
                        closed: false,
                    });
                } else {
                    cur_pts.clear();
                }
                let p = xform.apply(x, y);
                cur = p;
                start = p;
                budget.try_take(1)?;
                cur_pts.push(p);
            }
            PathSeg::LineTo(x, y) => {
                let p = xform.apply(x, y);
                budget.try_take(1)?;
                cur_pts.push(p);
                cur = p;
            }
            PathSeg::QuadTo(x1, y1, x, y) => {
                let p1 = xform.apply(x1, y1);
                let p2 = xform.apply(x, y);
                flatten_quad(cur, p1, p2, tol, 0, y_clip, budget, &mut cur_pts)?;
                cur = p2;
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                let p1 = xform.apply(x1, y1);
                let p2 = xform.apply(x2, y2);
                let p3 = xform.apply(x, y);
                flatten_cubic(cur, p1, p2, p3, tol, 0, y_clip, budget, &mut cur_pts)?;
                cur = p3;
            }
            PathSeg::Close => {
                if !cur_pts.is_empty() {
                    out.push(Subpath {
                        pts: std::mem::take(&mut cur_pts),
                        closed: true,
                    });
                }
                cur = start;
            }
        }
    }
    if cur_pts.len() >= 2 {
        out.push(Subpath {
            pts: cur_pts,
            closed: false,
        });
    }
    Ok(out)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the recursive subdivision passes the control points, the depth, the clip, the budget and the output to each level"
)]
fn flatten_quad(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    tol: f64,
    depth: u8,
    y_clip: Option<f64>,
    budget: &mut FlattenBudget<'_>,
    out: &mut Vec<(f64, f64)>,
) -> Result<(), VectorError> {
    if !(p0.0.is_finite()
        && p0.1.is_finite()
        && p1.0.is_finite()
        && p1.1.is_finite()
        && p2.0.is_finite()
        && p2.1.is_finite())
    {
        return Ok(());
    }
    if let Some(max_y) = y_clip
        && ((p0.1 < 0.0 && p1.1 < 0.0 && p2.1 < 0.0)
            || (p0.1 > max_y && p1.1 > max_y && p2.1 > max_y))
    {
        budget.try_take(1)?;
        out.push(p2);
        return Ok(());
    }
    let dx = p0.0 - 2.0 * p1.0 + p2.0;
    let dy = p0.1 - 2.0 * p1.1 + p2.1;
    let err_sq = dx * dx + dy * dy;
    let limit = (4.0 * tol) * (4.0 * tol);
    if depth >= 10 || !err_sq.is_finite() || err_sq <= limit {
        budget.try_take(1)?;
        out.push(p2);
        return Ok(());
    }
    let q0 = ((p0.0 + p1.0) * 0.5, (p0.1 + p1.1) * 0.5);
    let q1 = ((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5);
    let mid = ((q0.0 + q1.0) * 0.5, (q0.1 + q1.1) * 0.5);
    flatten_quad(p0, q0, mid, tol, depth + 1, y_clip, budget, out)?;
    flatten_quad(mid, q1, p2, tol, depth + 1, y_clip, budget, out)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the recursive subdivision passes the control points, the depth, the clip, the budget and the output to each level"
)]
fn flatten_cubic(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    tol: f64,
    depth: u8,
    y_clip: Option<f64>,
    budget: &mut FlattenBudget<'_>,
    out: &mut Vec<(f64, f64)>,
) -> Result<(), VectorError> {
    if !(p0.0.is_finite()
        && p0.1.is_finite()
        && p1.0.is_finite()
        && p1.1.is_finite()
        && p2.0.is_finite()
        && p2.1.is_finite()
        && p3.0.is_finite()
        && p3.1.is_finite())
    {
        return Ok(());
    }
    if let Some(max_y) = y_clip
        && ((p0.1 < 0.0 && p1.1 < 0.0 && p2.1 < 0.0 && p3.1 < 0.0)
            || (p0.1 > max_y && p1.1 > max_y && p2.1 > max_y && p3.1 > max_y))
    {
        budget.try_take(1)?;
        out.push(p3);
        return Ok(());
    }
    let d1x = 3.0 * p1.0 - 2.0 * p0.0 - p3.0;
    let d1y = 3.0 * p1.1 - 2.0 * p0.1 - p3.1;
    let d2x = 3.0 * p2.0 - p0.0 - 2.0 * p3.0;
    let d2y = 3.0 * p2.1 - p0.1 - 2.0 * p3.1;
    let err1 = d1x * d1x + d1y * d1y;
    let err2 = d2x * d2x + d2y * d2y;
    let err_sq = err1.max(err2);
    let limit = 16.0 * tol * tol;
    if depth >= 10 || !err_sq.is_finite() || err_sq <= limit {
        budget.try_take(1)?;
        out.push(p3);
        return Ok(());
    }
    let m01 = ((p0.0 + p1.0) * 0.5, (p0.1 + p1.1) * 0.5);
    let m12 = ((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5);
    let m23 = ((p2.0 + p3.0) * 0.5, (p2.1 + p3.1) * 0.5);
    let q0 = ((m01.0 + m12.0) * 0.5, (m01.1 + m12.1) * 0.5);
    let q1 = ((m12.0 + m23.0) * 0.5, (m12.1 + m23.1) * 0.5);
    let mid = ((q0.0 + q1.0) * 0.5, (q0.1 + q1.1) * 0.5);
    flatten_cubic(p0, m01, q0, mid, tol, depth + 1, y_clip, budget, out)?;
    flatten_cubic(mid, q1, m23, p3, tol, depth + 1, y_clip, budget, out)
}

/// A directed edge sorted top-to-bottom for scanline accumulation.
#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) x0: f64,
    pub(super) y0: f64,
    pub(super) x1: f64,
    pub(super) y1: f64,
    pub(super) dir: f64,
}

fn push_edge(edges: &mut Vec<Edge>, a: (f64, f64), b: (f64, f64)) {
    if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
        return;
    }
    let dy = b.1 - a.1;
    if dy.abs() <= 1e-12 {
        return;
    }
    if dy > 0.0 {
        edges.push(Edge {
            x0: a.0,
            y0: a.1,
            x1: b.0,
            y1: b.1,
            dir: 1.0,
        });
    } else {
        edges.push(Edge {
            x0: b.0,
            y0: b.1,
            x1: a.0,
            y1: a.1,
            dir: -1.0,
        });
    }
}

pub(super) fn flatten_to_edges(
    segs: &[PathSeg],
    xform: Transform,
    close_open: bool,
    y_clip: Option<f64>,
    budget: &mut FlattenBudget<'_>,
) -> Result<Vec<Edge>, VectorError> {
    let subpaths = flatten_path(segs, xform, 0.2, y_clip, budget)?;
    let mut edges = Vec::new();
    for sp in subpaths {
        if sp.pts.len() < 2 {
            continue;
        }
        for w in sp.pts.windows(2) {
            let &[a, b] = w else { continue };
            push_edge(&mut edges, a, b);
        }
        if (sp.closed || close_open)
            && let (Some(&first), Some(&last)) = (sp.pts.first(), sp.pts.last())
        {
            push_edge(&mut edges, last, first);
        }
    }
    Ok(edges)
}

pub(super) fn polygons_to_edges(polys: &[Vec<(f64, f64)>], xform: Transform) -> Vec<Edge> {
    let mut edges = Vec::new();
    for poly in polys {
        let Some((&(x0, y0), rest)) = poly.split_first() else {
            continue;
        };
        if rest.len() < 2 {
            continue;
        }
        let first = xform.apply(x0, y0);
        let mut prev = first;
        for &pt in rest {
            let cur = xform.apply(pt.0, pt.1);
            push_edge(&mut edges, prev, cur);
            prev = cur;
        }
        push_edge(&mut edges, prev, first);
    }
    edges
}
