use super::*;
#[derive(Debug, Clone, Copy)]
pub(super) struct RowSpanEdge {
    pub(super) row: u32,
    pub(super) ax: f64,
    pub(super) ay: f64,
    pub(super) bx: f64,
    pub(super) by: f64,
}

pub(super) fn clip_edges_to_rows(
    edges: &[Edge],
    height: usize,
    fuel: &mut Fuel,
) -> Result<BoundedVec<RowSpanEdge>> {
    let h_f = height as f64;
    let mut spans: BoundedVec<RowSpanEdge> = BoundedVec::new();
    for &e in edges {
        fuel.step(1)?;
        let (top_x, top_y, bot_x, bot_y, downward) = if e.y1 >= e.y0 {
            (e.x0, e.y0, e.x1, e.y1, true)
        } else {
            (e.x1, e.y1, e.x0, e.y0, false)
        };
        let dy_full = bot_y - top_y;
        if bot_y <= 0.0 || top_y >= h_f || dy_full <= 1e-15 {
            continue;
        }
        let clipped_lo = top_y.max(0.0);
        let clipped_hi = bot_y.min(h_f);
        let first_row = clipped_lo.floor() as usize;
        let last_row = ((clipped_hi - 1e-12).floor().max(0.0) as usize).min(height - 1);
        let dx_full = bot_x - top_x;
        let is_vertical = dx_full == 0.0;

        for row in first_row..=last_row {
            let r0 = row as f64;
            let r1 = (row + 1) as f64;
            let ya = top_y.max(r0);
            let yb = bot_y.min(r1);
            if yb - ya <= 1e-15 {
                continue;
            }
            let (xa, xb) = if is_vertical {
                (top_x, top_x)
            } else {
                let ta = (ya - top_y) / dy_full;
                let tb = (yb - top_y) / dy_full;
                (top_x + dx_full * ta, top_x + dx_full * tb)
            };
            let (ax, ay, bx, by) = if downward {
                (xa, ya, xb, yb)
            } else {
                (xb, yb, xa, ya)
            };
            spans.push(
                RowSpanEdge {
                    row: row as u32,
                    ax,
                    ay,
                    bx,
                    by,
                },
                fuel,
            )?;
        }
    }
    if spans.len() > 1 {
        charge_sort_steps(spans.len(), fuel)?;
        weavon_base::sort::sort_unstable_by_key(&mut spans, |s| s.row);
    }
    Ok(spans)
}

#[inline]
pub(super) fn winding_is_inside(w: i32, rule: ClipRule) -> bool {
    match rule {
        ClipRule::NonZero => w != 0,
        ClipRule::EvenOdd => (w & 1) != 0,
    }
}

pub(super) fn charge_row_span_columns(
    row_spans: &[RowSpanEdge],
    width: usize,
    fuel: &mut Fuel,
) -> Result<()> {
    let w_f = width as f64;
    for &span in row_spans {
        let x_lo = span.ax.min(span.bx).max(0.0);
        let x_hi = span.ax.max(span.bx).min(w_f);
        if x_hi > x_lo {
            let first_col = (x_lo.floor() as usize).min(width - 1);
            let last_col = ((x_hi - 1e-12).floor().max(0.0) as usize).min(width - 1);
            fuel.step(last_col.saturating_sub(first_col) + 1)?;
        } else {
            fuel.step(1)?;
        }
    }
    Ok(())
}

pub(super) struct RowScratch {
    pub(super) cov: BoundedVec<f64>,
    pub(super) diff: BoundedVec<f64>,
    pub(super) area: BoundedVec<f64>,
    pub(super) winding: BoundedVec<f64>,
    pub(super) edge_hits: BoundedVec<u16>,
}

impl RowScratch {
    fn new(width: usize, fuel: &mut Fuel) -> Result<Self> {
        let mut cov = BoundedVec::new();
        cov.try_reserve_exact(width, fuel)?;
        let mut diff = BoundedVec::new();
        diff.try_reserve_exact(width + 1, fuel)?;
        let mut area = BoundedVec::new();
        area.try_reserve_exact(width, fuel)?;
        let mut winding = BoundedVec::new();
        winding.try_reserve_exact(width, fuel)?;
        let mut edge_hits = BoundedVec::new();
        edge_hits.try_reserve_exact(width, fuel)?;
        for _ in 0..width {
            cov.push(0.0, fuel)?;
            diff.push(0.0, fuel)?;
            area.push(0.0, fuel)?;
            winding.push(0.0, fuel)?;
            edge_hits.push(0, fuel)?;
        }
        diff.push(0.0, fuel)?;
        Ok(Self {
            cov,
            diff,
            area,
            winding,
            edge_hits,
        })
    }
}

pub(super) fn try_fast_single_edge_row(
    row: usize,
    row_spans: &[RowSpanEdge],
    width: usize,
    rule: ClipRule,
    scratch: &mut RowScratch,
) -> bool {
    let row_f = row as f64;
    let w_f = width as f64;
    for &s in row_spans {
        let y_lo = s.ay.min(s.by);
        let y_hi = s.ay.max(s.by);
        if y_lo > row_f + 1e-12 || y_hi < row_f + 1.0 - 1e-12 {
            return false;
        }
    }

    scratch.area.fill(0.0);
    scratch.winding.fill(0.0);
    scratch.edge_hits.fill(0);

    for &span in row_spans {
        let dy = span.by - span.ay;
        let dx = span.bx - span.ax;
        if dx.abs() <= 1e-15 {
            if span.ax <= 0.0 {
                scratch.winding[0] += dy;
            } else if span.ax < w_f {
                let px = span.ax.floor() as usize;
                scratch.edge_hits[px] = scratch.edge_hits[px].saturating_add(1);
                if scratch.edge_hits[px] > 1 {
                    return false;
                }
                let frac = (span.ax - px as f64).clamp(0.0, 1.0);
                scratch.area[px] += dy * (1.0 - frac);
                if px + 1 < width {
                    scratch.winding[px + 1] += dy;
                }
            }
            continue;
        }
        if span.ax <= 0.0 && span.bx <= 0.0 {
            scratch.winding[0] += dy;
            continue;
        }
        if span.ax >= w_f && span.bx >= w_f {
            continue;
        }
        if span.ax < 0.0 && span.bx > 0.0 {
            let t_zero = -span.ax / dx;
            scratch.winding[0] += dy * t_zero;
        } else if span.ax > 0.0 && span.bx < 0.0 {
            let t_zero = -span.ax / dx;
            scratch.winding[0] += dy * (1.0 - t_zero);
        }
        let x_lo = span.ax.min(span.bx).max(0.0);
        let x_hi = span.ax.max(span.bx).min(w_f);
        if x_hi <= x_lo {
            continue;
        }
        let first_col = (x_lo.floor() as usize).min(width - 1);
        let last_col = ((x_hi - 1e-12).floor().max(0.0) as usize).min(width - 1);
        let inv_dx = 1.0 / dx;
        for col in first_col..=last_col {
            scratch.edge_hits[col] = scratch.edge_hits[col].saturating_add(1);
            if scratch.edge_hits[col] > 1 {
                return false;
            }
            let c0 = col as f64;
            let c1 = (col + 1) as f64;
            let t0 = ((c0 - span.ax) * inv_dx).clamp(0.0, 1.0);
            let t1 = ((c1 - span.ax) * inv_dx).clamp(0.0, 1.0);
            let (ta, tb) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
            let sdy = dy * (tb - ta);
            if sdy.abs() <= 1e-15 {
                continue;
            }
            let sx0 = span.ax + dx * ta;
            let sx1 = span.ax + dx * tb;
            let mid_x = (0.5 * (sx0 + sx1) - c0).clamp(0.0, 1.0);
            scratch.area[col] += sdy * (1.0 - mid_x);
            if col + 1 < width {
                scratch.winding[col + 1] += sdy;
            }
        }
    }

    let mut acc = 0.0f64;
    for x in 0..width {
        acc += scratch.winding[x];
        if scratch.edge_hits[x] == 0 {
            let w_int = acc.round() as i32;
            scratch.cov[x] = if winding_is_inside(w_int, rule) {
                1.0
            } else {
                0.0
            };
        } else {
            let val = acc + scratch.area[x];
            let next_acc = if x + 1 < width {
                acc + scratch.winding[x + 1]
            } else {
                acc
            };
            if acc.abs() > 1.0 + 1e-9 || next_acc.abs() > 1.0 + 1e-9 || acc * next_acc < -1e-9 {
                return false;
            }
            scratch.cov[x] = match rule {
                ClipRule::NonZero => val.abs().clamp(0.0, 1.0),
                ClipRule::EvenOdd => {
                    let w = val.abs();
                    let w = w - 2.0 * (w * 0.5).floor();
                    if w > 1.0 { 2.0 - w } else { w }.clamp(0.0, 1.0)
                }
            };
        }
    }
    true
}

pub(super) fn compute_row_coverage(
    row: usize,
    row_spans: &[RowSpanEdge],
    width: usize,
    rule: ClipRule,
    scratch: &mut RowScratch,
    fuel: &mut Fuel,
) -> Result<()> {
    charge_row_span_columns(row_spans, width, fuel)?;
    fuel.step(width)?;

    if try_fast_single_edge_row(row, row_spans, width, rule, scratch) {
        return Ok(());
    }

    let row_f = row as f64;
    let w_f = width as f64;
    let mut y_breaks: BoundedVec<f64> = BoundedVec::new();
    y_breaks.push(row_f, fuel)?;
    y_breaks.push(row_f + 1.0, fuel)?;
    for &s in row_spans {
        y_breaks.push(s.ay.clamp(row_f, row_f + 1.0), fuel)?;
        y_breaks.push(s.by.clamp(row_f, row_f + 1.0), fuel)?;
    }
    charge_sort_steps(y_breaks.len(), fuel)?;
    weavon_base::sort::sort_unstable_by(&mut y_breaks, |a, b| a.total_cmp(b));

    let mut uniq_y: BoundedVec<f64> = BoundedVec::new();
    for &y in y_breaks.iter() {
        if uniq_y.last().is_none_or(|&prev| (y - prev) > 1e-12) {
            uniq_y.push(y, fuel)?;
        }
    }

    let mut sub_ys: BoundedVec<f64> = BoundedVec::new();
    let mut sub_ws: BoundedVec<f64> = BoundedVec::new();
    if uniq_y.len() <= 65 {
        let slab_count = uniq_y.len().saturating_sub(1).max(1);
        let sloped_sub = (64 / slab_count).clamp(4, 16);
        for w in uniq_y.windows(2) {
            let ya = w[0];
            let yb = w[1];
            let h = yb - ya;
            if h <= 1e-15 {
                continue;
            }
            let mid = 0.5 * (ya + yb);
            let has_sloped = row_spans.iter().any(|s| {
                let lo = s.ay.min(s.by);
                let hi = s.ay.max(s.by);
                lo < mid && mid < hi && (s.bx - s.ax).abs() > 1e-12
            });
            if !has_sloped {
                sub_ys.push(mid, fuel)?;
                sub_ws.push(h, fuel)?;
            } else {
                let step = h / sloped_sub as f64;
                for k in 0..sloped_sub {
                    sub_ys.push(ya + (k as f64 + 0.5) * step, fuel)?;
                    sub_ws.push(step, fuel)?;
                }
            }
        }
    } else {
        const UNIFORM_SUBS: usize = 64;
        let step = 1.0 / UNIFORM_SUBS as f64;
        for k in 0..UNIFORM_SUBS {
            sub_ys.push(row_f + (k as f64 + 0.5) * step, fuel)?;
            sub_ws.push(step, fuel)?;
        }
    }

    let mut crossings: BoundedVec<(u16, f64, i32)> = BoundedVec::new();
    for &sp in row_spans {
        let (y_min, y_max, dir) = if sp.by > sp.ay {
            (sp.ay, sp.by, 1i32)
        } else {
            (sp.by, sp.ay, -1i32)
        };
        let s_lo = sub_ys.partition_point(|&y| y <= y_min);
        let s_hi = sub_ys.partition_point(|&y| y < y_max);
        let dy = sp.by - sp.ay;
        let dx = sp.bx - sp.ax;
        for s in s_lo..s_hi {
            fuel.step(1)?;
            let y_s = sub_ys[s];
            let x_cross = if dx == 0.0 {
                sp.ax
            } else {
                sp.ax + dx * ((y_s - sp.ay) / dy)
            };
            crossings.push((s as u16, x_cross, dir), fuel)?;
        }
    }

    if crossings.len() > 1 {
        charge_sort_steps(crossings.len(), fuel)?;
        weavon_base::sort::sort_unstable_by(&mut crossings, |a, b| {
            a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
        });
    }

    scratch.cov.fill(0.0);
    scratch.diff.fill(0.0);

    let mut c_idx = 0usize;
    while c_idx < crossings.len() {
        let s = crossings[c_idx].0 as usize;
        let weight = sub_ws[s];
        let mut w_acc = 0i32;
        let mut prev_x = 0.0f64;

        while c_idx < crossings.len() && crossings[c_idx].0 as usize == s {
            let x_raw = crossings[c_idx].1;
            let dir = crossings[c_idx].2;
            c_idx += 1;
            let cx = x_raw.clamp(0.0, w_f);
            if cx > prev_x && winding_is_inside(w_acc, rule) {
                add_interval_coverage(
                    prev_x,
                    cx,
                    weight,
                    width,
                    &mut scratch.cov,
                    &mut scratch.diff,
                );
            }
            w_acc += dir;
            if cx > prev_x {
                prev_x = cx;
            }
        }
        if w_f > prev_x && winding_is_inside(w_acc, rule) {
            add_interval_coverage(
                prev_x,
                w_f,
                weight,
                width,
                &mut scratch.cov,
                &mut scratch.diff,
            );
        }
    }

    let mut running = 0.0f64;
    for x in 0..width {
        running += scratch.diff[x];
        scratch.cov[x] = (running + scratch.cov[x]).clamp(0.0, 1.0);
    }
    Ok(())
}

#[inline]
pub(super) fn add_interval_coverage(
    xa: f64,
    xb: f64,
    weight: f64,
    width: usize,
    coverage: &mut [f64],
    cov_diff: &mut [f64],
) {
    let pa = (xa.floor() as usize).min(width);
    let pb = (xb.floor() as usize).min(width);
    if pa == pb {
        if pa < width {
            coverage[pa] += weight * (xb - xa);
        }
        return;
    }
    if pa < width {
        coverage[pa] += weight * ((pa + 1) as f64 - xa);
    }
    let full_start = pa + 1;
    let full_end = pb.min(width);
    if full_start < full_end {
        cov_diff[full_start] += weight;
        cov_diff[full_end] -= weight;
    }
    if pb < width {
        let frac = xb - pb as f64;
        if frac > 0.0 {
            coverage[pb] += weight * frac;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PaintStyle<'a> {
    pub(super) stroke: bool,
    pub(super) rule: ClipRule,
    pub(super) clip_mask: Option<&'a [u8]>,
    pub(super) color: &'a [u8],
    pub(super) alpha: f64,
}

pub(super) fn rasterize_edges_onto(
    edges: &[Edge],
    width: usize,
    height: usize,
    paint: PaintStyle<'_>,
    target: &mut TargetKind<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    if edges.is_empty() || width == 0 || height == 0 || paint.alpha <= 0.0 {
        return Ok(());
    }
    let spans = clip_edges_to_rows(edges, height, fuel)?;
    if spans.is_empty() {
        return Ok(());
    }
    let mut scratch = RowScratch::new(width, fuel)?;

    let mut idx = 0usize;
    while idx < spans.len() {
        let row = spans[idx].row as usize;
        let row_start = idx;
        while idx < spans.len() && spans[idx].row as usize == row {
            idx += 1;
        }
        compute_row_coverage(
            row,
            &spans[row_start..idx],
            width,
            paint.rule,
            &mut scratch,
            fuel,
        )?;
        let row_off = row * width;
        for x in 0..width {
            let cov = scratch.cov[x];
            if cov > 0.0 {
                let clip_scale = match paint.clip_mask {
                    Some(m) => f64::from(m[row_off + x]) / 255.0,
                    None => 1.0,
                };
                let coverage = if paint.stroke && cov > 1e-12 {
                    cov.max(1.0 / 255.0)
                } else {
                    cov
                };
                let eff = coverage * paint.alpha * clip_scale;
                if eff > 0.0 {
                    target.blend_pixel(x, row, paint.color, eff);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn rasterize_edges_to_mask(
    edges: &[Edge],
    width: usize,
    height: usize,
    rule: ClipRule,
    parent_clip: Option<&[u8]>,
    out_mask: &mut [u8],
    fuel: &mut Fuel,
) -> Result<()> {
    if edges.is_empty() || width == 0 || height == 0 {
        return Ok(());
    }
    let spans = clip_edges_to_rows(edges, height, fuel)?;
    if spans.is_empty() {
        return Ok(());
    }
    let mut scratch = RowScratch::new(width, fuel)?;

    let mut idx = 0usize;
    while idx < spans.len() {
        let row = spans[idx].row as usize;
        let row_start = idx;
        while idx < spans.len() && spans[idx].row as usize == row {
            idx += 1;
        }
        compute_row_coverage(row, &spans[row_start..idx], width, rule, &mut scratch, fuel)?;
        let row_off = row * width;
        for x in 0..width {
            let cov = scratch.cov[x];
            let p_scale = match parent_clip {
                Some(pm) => f64::from(pm[row_off + x]) / 255.0,
                None => 1.0,
            };
            out_mask[row_off + x] = (cov * p_scale * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

pub(super) struct BlitRequest<'a> {
    pub(super) viewport: PageViewport,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) bbox_pt: Bbox,
    pub(super) transform: Matrix2D,
    pub(super) src_w: u32,
    pub(super) src_h: u32,
    pub(super) channels: usize,
    pub(super) src_pixels: &'a [u8],
    pub(super) clip_mask: Option<&'a [u8]>,
}

pub(super) fn blit_raster_image(
    req: &BlitRequest<'_>,
    target: &mut TargetKind<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let Some(inv_t) = req.transform.invert() else {
        return Ok(());
    };
    let bw = req.bbox_pt.width();
    let bh = req.bbox_pt.height();
    if bw <= 0.0 || bh <= 0.0 {
        return Ok(());
    }

    let [x_start, x_end, y_start, y_end] = pixel_range(req)?;
    if x_start >= x_end || y_start >= y_end {
        return Ok(());
    }

    let mut sample_buf = BoundedBuf::new();
    sample_buf.extend_zeroed(req.channels, fuel)?;
    let mut acc_ch: BoundedVec<f64> = BoundedVec::new();
    acc_ch.try_reserve_exact(req.channels, fuel)?;
    for _ in 0..req.channels {
        acc_ch.push(0.0, fuel)?;
    }

    let [_, b_lin, c_lin, _] = req.transform.linear();
    let axis_aligned = b_lin.abs() <= 1e-12 && c_lin.abs() <= 1e-12;
    let src_w_f = f64::from(req.src_w);
    let src_h_f = f64::from(req.src_h);

    let px_to_src = |px: f64, py: f64| -> (f64, f64) {
        let (page_x, page_y) = req.viewport.px_to_pt(px, py);
        let (lx, ly) = inv_t.apply(page_x, page_y);
        let u = (lx - req.bbox_pt.x0()) / bw;
        let v = match req.viewport.coord_origin {
            CoordOrigin::TopLeft => (ly - req.bbox_pt.y0()) / bh,
            CoordOrigin::BottomLeft => 1.0 - (ly - req.bbox_pt.y0()) / bh,
        };
        (u * src_w_f, v * src_h_f)
    };

    for py in y_start..y_end {
        fuel.step(x_end - x_start)?;
        for px in x_start..x_end {
            let pxf = px as f64;
            let pyf = py as f64;
            let c00 = px_to_src(pxf, pyf);
            let c10 = px_to_src(pxf + 1.0, pyf);
            let c11 = px_to_src(pxf + 1.0, pyf + 1.0);
            let c01 = px_to_src(pxf, pyf + 1.0);

            let su_min = c00.0.min(c10.0).min(c11.0).min(c01.0);
            let su_max = c00.0.max(c10.0).max(c11.0).max(c01.0);
            let sv_min = c00.1.min(c10.1).min(c11.1).min(c01.1);
            let sv_max = c00.1.max(c10.1).max(c11.1).max(c01.1);

            if su_max <= 0.0 || su_min >= src_w_f || sv_max <= 0.0 || sv_min >= src_h_f {
                continue;
            }

            acc_ch.fill(0.0);
            let mut cov = 0.0f64;

            if axis_aligned {
                let u0 = su_min.max(0.0);
                let u1 = su_max.min(src_w_f);
                let v0 = sv_min.max(0.0);
                let v1 = sv_max.min(src_h_f);
                let full_area = (su_max - su_min) * (sv_max - sv_min);
                let clipped_area = (u1 - u0) * (v1 - v0);
                if full_area > 0.0 && clipped_area > 0.0 {
                    cov = (clipped_area / full_area).clamp(0.0, 1.0);
                    let ix0 = (u0.floor() as usize).min(req.src_w as usize - 1);
                    let ix1 = ((u1 - 1e-12).floor().max(0.0) as usize).min(req.src_w as usize - 1);
                    let iy0 = (v0.floor() as usize).min(req.src_h as usize - 1);
                    let iy1 = ((v1 - 1e-12).floor().max(0.0) as usize).min(req.src_h as usize - 1);
                    let area_steps = (ix1 - ix0 + 1).saturating_mul(iy1 - iy0 + 1);
                    fuel.step(area_steps)?;
                    let mut total_w = 0.0f64;
                    for iy in iy0..=iy1 {
                        let wy = (v1.min((iy + 1) as f64) - v0.max(iy as f64)).max(0.0);
                        if wy <= 0.0 {
                            continue;
                        }
                        let row_off = iy * req.src_w as usize;
                        for ix in ix0..=ix1 {
                            let wx = (u1.min((ix + 1) as f64) - u0.max(ix as f64)).max(0.0);
                            let w = wx * wy;
                            if w <= 0.0 {
                                continue;
                            }
                            total_w += w;
                            let off = (row_off + ix) * req.channels;
                            for (c, slot) in acc_ch.iter_mut().enumerate() {
                                *slot += w * f64::from(req.src_pixels[off + c]);
                            }
                        }
                    }
                    if total_w > 0.0 {
                        for c in 0..req.channels {
                            sample_buf[c] = (acc_ch[c] / total_w).round().clamp(0.0, 255.0) as u8;
                        }
                    } else {
                        cov = 0.0;
                    }
                }
            } else {
                let span_u = su_max - su_min;
                let span_v = sv_max - sv_min;
                let mut total_w = 0.0f64;
                if span_u > 1.0 || span_v > 1.0 {
                    let ix0 = (su_min.floor().max(0.0) as usize).min(req.src_w as usize);
                    let ix1 = (su_max.ceil().max(0.0) as usize).min(req.src_w as usize);
                    let iy0 = (sv_min.floor().max(0.0) as usize).min(req.src_h as usize);
                    let iy1 = (sv_max.ceil().max(0.0) as usize).min(req.src_h as usize);
                    fuel.step((ix1 - ix0).saturating_mul(iy1 - iy0).max(1))?;
                    for iy in iy0..iy1 {
                        let v_norm = (iy as f64 + 0.5) / src_h_f;
                        let ly = match req.viewport.coord_origin {
                            CoordOrigin::TopLeft => req.bbox_pt.y0() + v_norm * bh,
                            CoordOrigin::BottomLeft => req.bbox_pt.y0() + (1.0 - v_norm) * bh,
                        };
                        let row_off = iy * req.src_w as usize;
                        for ix in ix0..ix1 {
                            let u_norm = (ix as f64 + 0.5) / src_w_f;
                            let lx = req.bbox_pt.x0() + u_norm * bw;
                            let (tx, ty) = req.transform.apply(lx, ly);
                            let (dpx, dpy) = req.viewport.pt_to_px(tx, ty);
                            if dpx >= pxf && dpx <= pxf + 1.0 && dpy >= pyf && dpy <= pyf + 1.0 {
                                total_w += 1.0;
                                let off = (row_off + ix) * req.channels;
                                for (c, slot) in acc_ch.iter_mut().enumerate() {
                                    *slot += f64::from(req.src_pixels[off + c]);
                                }
                            }
                        }
                    }
                }
                let mut sub_hits = 0u32;
                for sy in [0.25f64, 0.75] {
                    for sx in [0.25f64, 0.75] {
                        let (su, sv) = px_to_src(pxf + sx, pyf + sy);
                        if su >= 0.0 && su <= src_w_f && sv >= 0.0 && sv <= src_h_f {
                            sub_hits += 1;
                            if total_w == 0.0 {
                                let ix = (su.floor() as u32).min(req.src_w - 1);
                                let iy = (sv.floor() as u32).min(req.src_h - 1);
                                let off =
                                    (iy as usize * req.src_w as usize + ix as usize) * req.channels;
                                for (c, slot) in acc_ch.iter_mut().enumerate() {
                                    *slot += f64::from(req.src_pixels[off + c]);
                                }
                            }
                        }
                    }
                }
                if total_w > 0.0 {
                    cov = if sub_hits > 0 {
                        f64::from(sub_hits) * 0.25
                    } else {
                        1.0
                    };
                    for c in 0..req.channels {
                        sample_buf[c] = (acc_ch[c] / total_w).round().clamp(0.0, 255.0) as u8;
                    }
                } else if sub_hits > 0 {
                    cov = f64::from(sub_hits) * 0.25;
                    for c in 0..req.channels {
                        sample_buf[c] =
                            (acc_ch[c] / f64::from(sub_hits)).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }

            if cov > 0.0 {
                let clip_scale = match req.clip_mask {
                    Some(m) => f64::from(m[py * req.width + px]) / 255.0,
                    None => 1.0,
                };
                target.blend_pixel(px, py, &sample_buf, cov * clip_scale);
            }
        }
    }
    Ok(())
}
