use super::*;
pub(super) fn flatten_path_subpaths_mapped<F>(
    cmds: &[PathCmd],
    flat_tol: f64,
    map_pt: F,
    fuel: &mut Fuel,
) -> Result<Vec<Subpath>>
where
    F: Fn(Point2D) -> Result<(f64, f64)>,
{
    let mut subpaths: BoundedVec<Subpath> = BoundedVec::new();
    let mut current: BoundedVec<(f64, f64)> = BoundedVec::new();
    let mut cur_pt: Option<(f64, f64)> = None;
    let mut start_pt: Option<(f64, f64)> = None;

    for &cmd in cmds {
        fuel.step(1)?;
        match cmd {
            PathCmd::MoveTo(p) => {
                if !current.is_empty() {
                    let pts = core::mem::take(&mut current).into_vec();
                    subpaths.push(Subpath { pts, closed: false }, fuel)?;
                }
                let q = map_pt(p)?;
                current.push(q, fuel)?;
                cur_pt = Some(q);
                start_pt = Some(q);
            }
            PathCmd::LineTo(p) => {
                let q = map_pt(p)?;
                if current.is_empty() {
                    if let Some(prev) = cur_pt {
                        current.push(prev, fuel)?;
                        start_pt = Some(prev);
                    } else {
                        start_pt = Some(q);
                    }
                }
                current.push(q, fuel)?;
                cur_pt = Some(q);
            }
            PathCmd::QuadTo(c, p) => {
                let p1 = map_pt(c)?;
                let p2 = map_pt(p)?;
                let p0 = cur_pt.unwrap_or(p1);
                if current.is_empty() {
                    current.push(p0, fuel)?;
                    start_pt = Some(p0);
                }
                flatten_quad(p0, p1, p2, 0, flat_tol, &mut current, fuel)?;
                cur_pt = Some(p2);
            }
            PathCmd::CubicTo(c1, c2, p) => {
                let p1 = map_pt(c1)?;
                let p2 = map_pt(c2)?;
                let p3 = map_pt(p)?;
                let p0 = cur_pt.unwrap_or(p1);
                if current.is_empty() {
                    current.push(p0, fuel)?;
                    start_pt = Some(p0);
                }
                flatten_cubic([p0, p1, p2, p3], 0, flat_tol, &mut current, fuel)?;
                cur_pt = Some(p3);
            }
            PathCmd::Close => {
                if !current.is_empty() {
                    if let (Some(first), Some(last)) = (start_pt, cur_pt)
                        && (first.0 != last.0 || first.1 != last.1)
                    {
                        current.push(first, fuel)?;
                    }
                    let pts = core::mem::take(&mut current).into_vec();
                    subpaths.push(Subpath { pts, closed: true }, fuel)?;
                }
                cur_pt = start_pt;
            }
        }
    }
    if !current.is_empty() {
        subpaths.push(
            Subpath {
                pts: current.into_vec(),
                closed: false,
            },
            fuel,
        )?;
    }
    Ok(subpaths.into_vec())
}

pub(super) fn flatten_quad(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    depth: u8,
    flat_tol: f64,
    out: &mut BoundedVec<(f64, f64)>,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    let mx = 0.5 * (p0.0 + p2.0);
    let my = 0.5 * (p0.1 + p2.1);
    let err = hypot(p1.0 - mx, p1.1 - my);
    if err <= flat_tol || depth >= MAX_BEZIER_DEPTH {
        out.push(p2, fuel)?;
        return Ok(());
    }
    let q0 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
    let q1 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
    let mid = (0.5 * (q0.0 + q1.0), 0.5 * (q0.1 + q1.1));
    flatten_quad(p0, q0, mid, depth + 1, flat_tol, out, fuel)?;
    flatten_quad(mid, q1, p2, depth + 1, flat_tol, out, fuel)
}

pub(super) fn dist_point_to_segment(q: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-24 {
        return hypot(q.0 - a.0, q.1 - a.1);
    }
    let t = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    let px = a.0 + t * dx;
    let py = a.1 + t * dy;
    hypot(q.0 - px, q.1 - py)
}

pub(super) fn flatten_cubic(
    pts: [(f64, f64); 4],
    depth: u8,
    flat_tol: f64,
    out: &mut BoundedVec<(f64, f64)>,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    let [p0, p1, p2, p3] = pts;
    let d1 = dist_point_to_segment(p1, p0, p3);
    let d2 = dist_point_to_segment(p2, p0, p3);
    let flat = d1.max(d2);
    if flat <= flat_tol || depth >= MAX_BEZIER_DEPTH {
        out.push(p3, fuel)?;
        return Ok(());
    }
    let m01 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
    let m12 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
    let m23 = (0.5 * (p2.0 + p3.0), 0.5 * (p2.1 + p3.1));
    let m012 = (0.5 * (m01.0 + m12.0), 0.5 * (m01.1 + m12.1));
    let m123 = (0.5 * (m12.0 + m23.0), 0.5 * (m12.1 + m23.1));
    let mid = (0.5 * (m012.0 + m123.0), 0.5 * (m012.1 + m123.1));
    flatten_cubic([p0, m01, m012, mid], depth + 1, flat_tol, out, fuel)?;
    flatten_cubic([mid, m123, m23, p3], depth + 1, flat_tol, out, fuel)
}

pub(super) fn flatten_path_to_edges(
    cmds: &[PathCmd],
    transform: Matrix2D,
    viewport: PageViewport,
    fuel: &mut Fuel,
) -> Result<Vec<Edge>> {
    let subpaths = flatten_path_subpaths_mapped(
        cmds,
        FLATNESS_TOL_PX,
        |p| map_pt_checked(p, transform, viewport),
        fuel,
    )?;
    let mut edges: BoundedVec<Edge> = BoundedVec::new();
    for sp in subpaths {
        if sp.pts.len() < 2 {
            continue;
        }
        for w in sp.pts.windows(2) {
            if w[0].1 != w[1].1 {
                edges.push(
                    Edge {
                        x0: w[0].0,
                        y0: w[0].1,
                        x1: w[1].0,
                        y1: w[1].1,
                    },
                    fuel,
                )?;
            }
        }
        let first = sp.pts[0];
        let last = sp.pts[sp.pts.len() - 1];
        if first.1 != last.1 {
            edges.push(
                Edge {
                    x0: last.0,
                    y0: last.1,
                    x1: first.0,
                    y1: first.1,
                },
                fuel,
            )?;
        }
    }
    Ok(edges.into_vec())
}

#[derive(Clone, Copy)]
pub(super) struct StrokeExpandStyle {
    pub(super) half_width: f64,
    pub(super) px_radius: f64,
    pub(super) line_cap: LineCap,
    pub(super) line_join: LineJoin,
    pub(super) miter_limit: f64,
}

pub(super) fn round_sides_for_radius(px_radius: f64) -> usize {
    let r = px_radius.max(0.5);
    ((sqrt(r) * 16.0).ceil() as usize).clamp(16, 256)
}

pub(super) fn expand_stroke_to_edges<F>(
    subpaths: &[Subpath],
    style: StrokeExpandStyle,
    map_out: F,
    fuel: &mut Fuel,
) -> Result<Vec<Edge>>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let hw = style.half_width;
    let sides = round_sides_for_radius(style.px_radius);
    let mut edges: BoundedVec<Edge> = BoundedVec::new();

    for sp in subpaths {
        if sp.pts.is_empty() {
            continue;
        }
        let had_motion = sp.pts.len() >= 2 || sp.closed;

        let mut clean: BoundedVec<(f64, f64)> = BoundedVec::new();
        for &pt in &sp.pts {
            fuel.step(1)?;
            let keep = match clean.last() {
                None => true,
                Some(&prev) => hypot(pt.0 - prev.0, pt.1 - prev.1) > 1e-12,
            };
            if keep {
                clean.push(pt, fuel)?;
            }
        }
        if sp.closed && clean.len() > 1 {
            let first = clean[0];
            let last = clean[clean.len() - 1];
            if hypot(last.0 - first.0, last.1 - first.1) <= 1e-12 {
                let _ = clean.pop();
            }
        }

        if clean.len() == 1 {
            if had_motion {
                let c = clean[0];
                match style.line_cap {
                    LineCap::Round => {
                        push_disk_mapped(c, hw, sides, &map_out, &mut edges, fuel)?;
                    }
                    LineCap::Square => {
                        let sq = [
                            (c.0 - hw, c.1 - hw),
                            (c.0 + hw, c.1 - hw),
                            (c.0 + hw, c.1 + hw),
                            (c.0 - hw, c.1 + hw),
                        ];
                        push_ccw_polygon_mapped(&sq, &map_out, &mut edges, fuel)?;
                    }
                    LineCap::Butt => {}
                }
            }
            continue;
        }

        let seg_count = if sp.closed {
            clean.len()
        } else {
            clean.len() - 1
        };
        let mut tangents: BoundedVec<(f64, f64)> = BoundedVec::new();
        tangents.try_reserve_exact(seg_count, fuel)?;
        for i in 0..seg_count {
            let p0 = clean[i];
            let p1 = clean[(i + 1) % clean.len()];
            let dx = p1.0 - p0.0;
            let dy = p1.1 - p0.1;
            let len = hypot(dx, dy);
            tangents.push((dx / len, dy / len), fuel)?;
        }

        for i in 0..seg_count {
            fuel.step(1)?;
            let p0 = clean[i];
            let p1 = clean[(i + 1) % clean.len()];
            let (tx, ty) = tangents[i];
            let nx = -ty * hw;
            let ny = tx * hw;

            let mut a = p0;
            let mut b = p1;
            if !sp.closed && style.line_cap == LineCap::Square {
                if i == 0 {
                    a = (p0.0 - tx * hw, p0.1 - ty * hw);
                }
                if i + 1 == seg_count {
                    b = (p1.0 + tx * hw, p1.1 + ty * hw);
                }
            }

            let quad = [
                (a.0 + nx, a.1 + ny),
                (b.0 + nx, b.1 + ny),
                (b.0 - nx, b.1 - ny),
                (a.0 - nx, a.1 - ny),
            ];
            push_ccw_polygon_mapped(&quad, &map_out, &mut edges, fuel)?;

            if !sp.closed && style.line_cap == LineCap::Round {
                if i == 0 {
                    push_disk_mapped(p0, hw, sides, &map_out, &mut edges, fuel)?;
                }
                if i + 1 == seg_count {
                    push_disk_mapped(p1, hw, sides, &map_out, &mut edges, fuel)?;
                }
            }

            let has_join = i + 1 < seg_count || sp.closed;
            if has_join {
                let next_i = (i + 1) % seg_count;
                let t0 = tangents[i];
                let t1 = tangents[next_i];
                emit_join(
                    JoinCorner { vertex: p1, t0, t1 },
                    style,
                    sides,
                    &map_out,
                    &mut edges,
                    fuel,
                )?;
            }
        }
    }
    Ok(edges.into_vec())
}

#[derive(Debug, Clone, Copy)]
pub(super) struct JoinCorner {
    pub(super) vertex: (f64, f64),
    t0: (f64, f64),
    t1: (f64, f64),
}

pub(super) fn emit_join<F>(
    corner: JoinCorner,
    style: StrokeExpandStyle,
    sides: usize,
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let JoinCorner { vertex: v, t0, t1 } = corner;
    let hw = style.half_width;
    let cross = t0.0 * t1.1 - t0.1 * t1.0;
    let dot = t0.0 * t1.0 + t0.1 * t1.1;

    if cross.abs() <= 1e-12 {
        if dot < 0.0 && style.line_join == LineJoin::Round {
            push_disk_mapped(v, hw, sides, map_out, edges, fuel)?;
        }
        return Ok(());
    }

    let sign = if cross > 0.0 { -1.0 } else { 1.0 };
    let o0 = (sign * (-t0.1) * hw, sign * t0.0 * hw);
    let o1 = (sign * (-t1.1) * hw, sign * t1.0 * hw);
    let p0 = (v.0 + o0.0, v.1 + o0.1);
    let p1 = (v.0 + o1.0, v.1 + o1.1);

    match style.line_join {
        LineJoin::Bevel => {
            push_ccw_polygon_mapped(&[v, p0, p1], map_out, edges, fuel)?;
        }
        LineJoin::Miter => {
            let s = ((o1.0 - o0.0) * t1.1 - (o1.1 - o0.1) * t1.0) / cross;
            let miter = (p0.0 + s * t0.0, p0.1 + s * t0.1);
            let miter_len = hypot(miter.0 - v.0, miter.1 - v.1);
            if miter_len.is_finite() && miter_len <= style.miter_limit * hw + 1e-9 {
                push_ccw_polygon_mapped(&[v, p0, miter, p1], map_out, edges, fuel)?;
            } else {
                push_ccw_polygon_mapped(&[v, p0, p1], map_out, edges, fuel)?;
            }
        }
        LineJoin::Round => {
            let ang0 = atan2(o0.1, o0.0);
            let ang1 = atan2(o1.1, o1.0);
            let mut delta = ang1 - ang0;
            if cross > 0.0 {
                while delta <= 0.0 {
                    delta += TAU;
                }
            } else {
                while delta >= 0.0 {
                    delta -= TAU;
                }
            }
            let arc_steps = ((delta.abs() / TAU) * sides as f64).ceil().max(2.0) as usize;
            let mut prev = p0;
            for step in 1..=arc_steps {
                fuel.step(1)?;
                let next = if step == arc_steps {
                    p1
                } else {
                    let ang = ang0 + delta * (step as f64 / arc_steps as f64);
                    let (sa, ca) = sin_cos(ang);
                    (v.0 + hw * ca, v.1 + hw * sa)
                };
                push_ccw_polygon_mapped(&[v, prev, next], map_out, edges, fuel)?;
                prev = next;
            }
        }
    }
    Ok(())
}

pub(super) fn push_ccw_polygon_mapped<F>(
    pts: &[(f64, f64)],
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    if pts.len() < 3 {
        return Ok(());
    }
    let mut mapped: BoundedVec<(f64, f64)> = BoundedVec::new();
    mapped.try_reserve_exact(pts.len(), fuel)?;
    for &p in pts {
        mapped.push(map_out(p)?, fuel)?;
    }

    let mut area2 = 0.0f64;
    for i in 0..mapped.len() {
        let a = mapped[i];
        let b = mapped[(i + 1) % mapped.len()];
        area2 += a.0 * b.1 - b.0 * a.1;
    }
    if area2.abs() <= 1e-18 {
        return Ok(());
    }
    let reverse = area2 < 0.0;
    for i in 0..mapped.len() {
        let (a, b) = if reverse {
            (mapped[(i + 1) % mapped.len()], mapped[i])
        } else {
            (mapped[i], mapped[(i + 1) % mapped.len()])
        };
        if a.1 != b.1 {
            edges.push(
                Edge {
                    x0: a.0,
                    y0: a.1,
                    x1: b.0,
                    y1: b.1,
                },
                fuel,
            )?;
        }
    }
    Ok(())
}

pub(super) fn push_disk_mapped<F>(
    center: (f64, f64),
    radius: f64,
    sides: usize,
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let n = sides.clamp(8, 256);
    let mut poly: BoundedVec<(f64, f64)> = BoundedVec::new();
    poly.try_reserve_exact(n, fuel)?;
    let step = TAU / n as f64;
    for i in 0..n {
        let ang = i as f64 * step;
        let (sa, ca) = sin_cos(ang);
        poly.push((center.0 + radius * ca, center.1 + radius * sa), fuel)?;
    }
    push_ccw_polygon_mapped(&poly, map_out, edges, fuel)
}
