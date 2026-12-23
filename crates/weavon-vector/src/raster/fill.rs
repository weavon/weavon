use crate::VectorError;
use crate::scene::{
    ClipPath, Color, FillRule, LinearGradient, Paint, PathSeg, RadialGradient, Transform,
    sample_gradient_stops,
};
use crate::svg_path::{obb_transform, path_bounds};

use super::flatten::{Edge, flatten_to_edges};
use super::{FlattenBudget, Rgba8, STRIP_HEIGHT};

/// Evaluates solid, gradient, or pattern paint at pixel centers `(x + 0.5, y + 0.5)`.
pub(super) enum PaintSampler<'a> {
    Solid(Color),
    /// A drawn pattern tile, and the map from image pixels to tile pixels.
    Tile {
        tile: Rgba8,
        inv: Transform,
    },
    Linear {
        grad: &'a LinearGradient,
        inv: Option<Transform>,
        dx: f64,
        dy: f64,
        len_sq: f64,
    },
    Radial {
        grad: &'a RadialGradient,
        inv: Option<Transform>,
    },
}

impl<'a> PaintSampler<'a> {
    pub(super) fn new(
        paint: &'a Paint,
        pixel_from_local: Transform,
        local_bounds: Option<[f64; 4]>,
    ) -> Self {
        match paint {
            Paint::Solid(c) => Self::Solid(*c),
            Paint::LinearGradient(g) => {
                let obb = obb_transform(g.units, local_bounds);
                let inv = pixel_from_local
                    .multiply(obb)
                    .multiply(g.transform)
                    .inverse();
                let dx = g.x2 - g.x1;
                let dy = g.y2 - g.y1;
                Self::Linear {
                    grad: g,
                    inv,
                    dx,
                    dy,
                    len_sq: dx * dx + dy * dy,
                }
            }
            Paint::RadialGradient(g) => {
                let obb = obb_transform(g.units, local_bounds);
                let inv = pixel_from_local
                    .multiply(obb)
                    .multiply(g.transform)
                    .inverse();
                Self::Radial { grad: g, inv }
            }
            Paint::Pattern(_) => Self::Solid(paint.representative_color()),
        }
    }

    fn sample(&self, px: f64, py: f64) -> Color {
        match self {
            Self::Solid(c) => *c,
            Self::Tile { tile, inv } => {
                let (u, v) = inv.apply(px, py);
                let wrap = |t: f64, len: u32| (t.floor() as i64).rem_euclid(i64::from(len)) as u32;
                tile.pixel(wrap(u, tile.width), wrap(v, tile.height))
                    .map_or(Color::TRANSPARENT, |[r, g, b, a]| Color::rgba(r, g, b, a))
            }
            Self::Linear {
                grad,
                inv,
                dx,
                dy,
                len_sq,
            } => {
                let Some(inv) = inv else {
                    return sample_gradient_stops(&grad.stops, 0.0, grad.spread);
                };
                if *len_sq <= 1e-18 {
                    return sample_gradient_stops(&grad.stops, 0.0, grad.spread);
                }
                let (gx, gy) = inv.apply(px, py);
                let t = ((gx - grad.x1) * dx + (gy - grad.y1) * dy) / len_sq;
                sample_gradient_stops(&grad.stops, t, grad.spread)
            }
            Self::Radial { grad, inv } => {
                let Some(inv) = inv else {
                    return sample_gradient_stops(&grad.stops, 0.0, grad.spread);
                };
                if grad.r <= 1e-12 {
                    return sample_gradient_stops(&grad.stops, 1.0, grad.spread);
                }
                let (gx, gy) = inv.apply(px, py);
                let t = radial_t(gx, gy, grad.cx, grad.cy, grad.r, grad.fx, grad.fy);
                sample_gradient_stops(&grad.stops, t, grad.spread)
            }
        }
    }
}

/// Moves a focal point strictly inside its circle, as the SVG standard needs.
pub(crate) fn clamp_focus(dx: f64, dy: f64, r: f64) -> (f64, f64) {
    let distance = dx.hypot(dy);
    if distance < r * 0.999 {
        return (dx, dy);
    }
    let scale = (r * 0.999) / distance;
    (dx * scale, dy * scale)
}

fn radial_t(gx: f64, gy: f64, cx: f64, cy: f64, r: f64, fx_in: f64, fy_in: f64) -> f64 {
    let (fdx, fdy) = (fx_in - cx, fy_in - cy);
    if fdx.hypot(fdy) <= 1e-9 {
        return (gx - cx).hypot(gy - cy) / r;
    }
    let (fdx, fdy) = clamp_focus(fdx, fdy, r);
    let fx = cx + fdx;
    let fy = cy + fdy;
    let dx = gx - fx;
    let dy = gy - fy;
    let cdx = cx - fx;
    let cdy = cy - fy;
    // Solve |P - (F + t*(C - F))|^2 = (t * r)^2 for t >= 0.
    let a = cdx * cdx + cdy * cdy - r * r;
    let b = -2.0 * (dx * cdx + dy * cdy);
    let c = dx * dx + dy * dy;
    let disc = (b * b - 4.0 * a * c).max(0.0);
    if a.abs() <= 1e-12 {
        return if b.abs() > 1e-12 { -c / b } else { 0.0 };
    }
    let sqrt_d = disc.sqrt();
    let t1 = (-b - sqrt_d) / (2.0 * a);
    let t2 = (-b + sqrt_d) / (2.0 * a);
    t1.max(t2).max(0.0)
}

/// Rasterizes a single [`ClipPath`] (union of its child paths) into reusable `mask`.
pub(super) fn rasterize_single_clip(
    clip: &ClipPath,
    root_xform: Transform,
    w: usize,
    h: usize,
    deltas: &mut [f64],
    mask: &mut [u8],
    budget: &mut FlattenBudget<'_>,
) -> Result<(), VectorError> {
    let clip_xform = root_xform.multiply(clip.transform);
    for (cpath, rule) in clip.paths.iter() {
        let edges = flatten_to_edges(cpath, clip_xform, true, Some(h as f64), budget)?;
        accumulate_mask(&edges, *rule, w, h, deltas, mask);
    }
    Ok(())
}

/// Analytic scanline signed-area coverage accumulator (processes in 64-row strips
/// using caller-provided `deltas` to bound temporary memory even at 4096×4096).
pub(super) fn rasterize_fill(
    edges: &[Edge],
    rule: FillRule,
    sampler: &PaintSampler<'_>,
    opacity: f32,
    clip_mask: Option<&[u8]>,
    deltas: &mut [f64],
    image: &mut Rgba8,
) {
    if edges.is_empty() || opacity <= 0.0 {
        return;
    }
    let w = image.width as usize;
    let h = image.height as usize;
    let (y_min, y_max) = edge_y_bounds(edges, h);
    if y_min >= y_max {
        return;
    }

    let stride = w + 1;

    let mut sy0 = y_min;
    while sy0 < y_max {
        let sy1 = (sy0 + STRIP_HEIGHT).min(y_max);
        let rows = sy1 - sy0;
        if let Some(used) = deltas.get_mut(..stride * rows) {
            used.fill(0.0);
        }

        accumulate_strip(edges, sy0, sy1, w, deltas);

        for local_y in 0..rows {
            let py = sy0 + local_y;
            let Some(row_d) = deltas.get(local_y * stride..(local_y + 1) * stride) else {
                continue;
            };
            let mut acc = 0.0_f64;
            let row_px = py * w;
            for (px, &d) in row_d.iter().take(w).enumerate() {
                acc += d;
                let cov = coverage_from_winding(acc, rule);
                if cov <= 1e-4 {
                    continue;
                }
                let mut alpha = cov as f32 * opacity;
                if let Some(mask) = clip_mask {
                    let m = mask.get(row_px + px).copied().unwrap_or(0);
                    if m == 0 {
                        continue;
                    }
                    alpha *= f32::from(m) / 255.0;
                }
                let color = sampler.sample(px as f64 + 0.5, py as f64 + 0.5);
                let sa = (f32::from(color.a) / 255.0) * alpha;
                if sa <= 1e-4 {
                    continue;
                }
                let dst_idx = (row_px + px) * 4;
                if let Some(dst) = image
                    .data
                    .get_mut(dst_idx..dst_idx + 4)
                    .and_then(|s| <&mut [u8; 4]>::try_from(s).ok())
                {
                    blend_source_over(dst, color, sa);
                }
            }
        }
        sy0 = sy1;
    }
}

fn accumulate_mask(
    edges: &[Edge],
    rule: FillRule,
    w: usize,
    h: usize,
    deltas: &mut [f64],
    mask: &mut [u8],
) {
    if edges.is_empty() {
        return;
    }
    let (y_min, y_max) = edge_y_bounds(edges, h);
    if y_min >= y_max {
        return;
    }
    let stride = w + 1;

    let mut sy0 = y_min;
    while sy0 < y_max {
        let sy1 = (sy0 + STRIP_HEIGHT).min(y_max);
        let rows = sy1 - sy0;
        if let Some(used) = deltas.get_mut(..stride * rows) {
            used.fill(0.0);
        }

        accumulate_strip(edges, sy0, sy1, w, deltas);

        for local_y in 0..rows {
            let py = sy0 + local_y;
            let Some(row_d) = deltas.get(local_y * stride..(local_y + 1) * stride) else {
                continue;
            };
            let mut acc = 0.0_f64;
            let row_px = py * w;
            for (px, &d) in row_d.iter().take(w).enumerate() {
                acc += d;
                let cov = coverage_from_winding(acc, rule);
                if cov > 0.0 {
                    let val = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
                    if let Some(slot) = mask.get_mut(row_px + px) {
                        *slot = (*slot).max(val);
                    }
                }
            }
        }
        sy0 = sy1;
    }
}

fn edge_y_bounds(edges: &[Edge], h: usize) -> (usize, usize) {
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for e in edges {
        min_y = min_y.min(e.y0);
        max_y = max_y.max(e.y1);
    }
    let y0 = (min_y.floor().max(0.0) as usize).min(h);
    let y1 = (max_y.ceil().max(0.0) as usize).min(h);
    (y0, y1)
}

fn accumulate_strip(edges: &[Edge], sy0: usize, sy1: usize, w: usize, deltas: &mut [f64]) {
    let stride = w + 1;
    let wf = w as f64;
    let sy0_f = sy0 as f64;
    let sy1_f = sy1 as f64;
    let add_delta = |row_d: &mut [f64], i: usize, v: f64| {
        if let Some(slot) = row_d.get_mut(i) {
            *slot += v;
        }
    };

    for e in edges {
        if e.y1 <= sy0_f || e.y0 >= sy1_f {
            continue;
        }
        let inv_dy = 1.0 / (e.y1 - e.y0);
        let dx_dy = (e.x1 - e.x0) * inv_dy;

        let cy0 = e.y0.max(sy0_f);
        let cy1 = e.y1.min(sy1_f);
        let row_start = (cy0.floor() as usize).clamp(sy0, sy1.saturating_sub(1));
        let row_end = (cy1.ceil() as usize).clamp(row_start, sy1);

        for row in row_start..row_end {
            let ry0 = cy0.max(row as f64);
            let ry1 = cy1.min((row + 1) as f64);
            let seg_h = ry1 - ry0;
            if seg_h <= 1e-12 {
                continue;
            }
            let h = seg_h * e.dir;
            let ax = e.x0 + (ry0 - e.y0) * dx_dy;
            let bx = e.x0 + (ry1 - e.y0) * dx_dy;
            let Some(row_d) = deltas.get_mut((row - sy0) * stride..(row - sy0 + 1) * stride) else {
                continue;
            };

            let (lx, rx) = if ax <= bx { (ax, bx) } else { (bx, ax) };
            if rx <= 0.0 {
                add_delta(row_d, 0, h);
                continue;
            }
            if lx >= wf {
                continue;
            }
            let dx = rx - lx;
            if dx <= 1e-12 {
                let ix = lx.floor() as isize;
                if ix < 0 {
                    add_delta(row_d, 0, h);
                } else if (ix as usize) < w {
                    let idx = ix as usize;
                    let frac = lx - (idx as f64);
                    add_delta(row_d, idx, h * (1.0 - frac));
                    add_delta(row_d, idx + 1, h * frac);
                }
                continue;
            }
            if lx < 0.0 {
                add_delta(row_d, 0, h * (-lx / dx));
            }
            let cx0 = lx.max(0.0);
            let cx1 = rx.min(wf);
            let mut ix = (cx0.floor() as usize).min(w);
            while ix < w && (ix as f64) < cx1 {
                let x0 = cx0.max(ix as f64);
                let x1 = cx1.min((ix + 1) as f64);
                let part_h = h * ((x1 - x0) / dx);
                let xm = 0.5 * (x0 + x1) - (ix as f64);
                add_delta(row_d, ix, part_h * (1.0 - xm));
                add_delta(row_d, ix + 1, part_h * xm);
                ix += 1;
            }
        }
    }
}

#[inline]
fn coverage_from_winding(winding: f64, rule: FillRule) -> f64 {
    match rule {
        FillRule::NonZero => winding.abs().min(1.0),
        FillRule::EvenOdd => {
            let m = winding.abs() % 2.0;
            if m > 1.0 { 2.0 - m } else { m }
        }
    }
}

#[inline]
fn blend_source_over(dst: &mut [u8; 4], src: Color, sa: f32) {
    let sa = sa.clamp(0.0, 1.0);
    if sa >= 0.9999 {
        *dst = [src.r, src.g, src.b, 255];
        return;
    }
    let da = f32::from(dst[3]) / 255.0;
    let inv_sa = 1.0 - sa;
    let out_a = sa + da * inv_sa;
    if out_a <= 1e-6 {
        return;
    }
    let inv_out = 1.0 / out_a;
    dst[0] = ((f32::from(src.r) * sa + f32::from(dst[0]) * da * inv_sa) * inv_out)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = ((f32::from(src.g) * sa + f32::from(dst[1]) * da * inv_sa) * inv_out)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = ((f32::from(src.b) * sa + f32::from(dst[2]) * da * inv_sa) * inv_out)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

const MAX_SAMPLES_PER_AXIS: f64 = 8.0;

#[allow(
    clippy::too_many_arguments,
    reason = "the image blit takes the target box, the source size, the pixels, the transform and the opacity"
)]
pub(super) fn blit_image(
    x: f64,
    y: f64,
    dst_w: f64,
    dst_h: f64,
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    xform: Transform,
    opacity: f32,
    image: &mut Rgba8,
) {
    let expected = (src_w as usize)
        .saturating_mul(src_h as usize)
        .saturating_mul(4);
    if src_w == 0 || src_h == 0 || rgba.len() < expected {
        return;
    }
    let Some(inv) = xform.inverse() else { return };
    let corners = [
        (x, y),
        (x + dst_w, y),
        (x + dst_w, y + dst_h),
        (x, y + dst_h),
    ]
    .map(|(x, y)| {
        let (x, y) = xform.apply(x, y);
        PathSeg::LineTo(x, y)
    });
    let Some([x0, y0, x1, y1]) = path_bounds(&corners) else {
        return;
    };
    let min_x = x0.floor().max(0.0) as u32;
    let min_y = y0.floor().max(0.0) as u32;
    let max_x = x1.ceil().min(f64::from(image.width)) as u32;
    let max_y = y1.ceil().min(f64::from(image.height)) as u32;

    let [a, b, c, d, ..] = inv.0;
    let reduction_x = a.hypot(c) * f64::from(src_w) / dst_w;
    let reduction_y = b.hypot(d) * f64::from(src_h) / dst_h;
    let samples = reduction_x
        .max(reduction_y)
        .round()
        .clamp(1.0, MAX_SAMPLES_PER_AXIS) as u32;
    let sample = |px: f64, py: f64| {
        let (lx, ly) = inv.apply(px, py);
        let u = (lx - x) / dst_w;
        let v = (ly - y) / dst_h;
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return None;
        }
        let sx = ((u * f64::from(src_w)).floor() as u32).min(src_w - 1);
        let sy = ((v * f64::from(src_h)).floor() as u32).min(src_h - 1);
        rgba.as_chunks::<4>()
            .0
            .get(sy as usize * src_w as usize + sx as usize)
    };

    let step = 1.0 / f64::from(samples);
    let w = image.width as usize;
    for py in min_y..max_y {
        for px in min_x..max_x {
            let mut color = [0.0_f32; 3];
            let mut alpha = 0.0_f32;
            for index in 0..samples * samples {
                let dx = (f64::from(index % samples) + 0.5) * step;
                let dy = (f64::from(index / samples) + 0.5) * step;
                if let Some([r, g, b, a]) = sample(f64::from(px) + dx, f64::from(py) + dy) {
                    let a = f32::from(*a);
                    for (sum, channel) in color.iter_mut().zip([r, g, b]) {
                        *sum += f32::from(*channel) * a;
                    }
                    alpha += a;
                }
            }
            let sa = alpha / (255 * samples * samples) as f32 * opacity;
            if sa > 1e-4 {
                let didx = ((py as usize) * w + (px as usize)) * 4;
                if let Some(dst) = image
                    .data
                    .get_mut(didx..didx + 4)
                    .and_then(|s| <&mut [u8; 4]>::try_from(s).ok())
                {
                    let [r, g, b] = color.map(|sum| (sum / alpha).round() as u8);
                    blend_source_over(dst, Color::rgba(r, g, b, 255), sa);
                }
            }
        }
    }
}
