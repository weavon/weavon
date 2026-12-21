use std::ops::ControlFlow;

use crate::scene::Transform;

use super::flatten::Subpath;
use super::stroke::clip_segment_liang_barsky;

/// Maximum loop iterations allowed inside [`apply_dash_pattern`].
const MAX_DASH_ITERATIONS: usize = 131_072;

/// Maximum emitted dash subpaths inside [`apply_dash_pattern`].
const MAX_DASH_SUBPATHS: usize = 32_768;

/// Minimum total dash cycle length in device pixels before clamping upward.
const MIN_DEVICE_DASH_CYCLE: f64 = 0.25;

fn pat_val(pattern: &[f64], i: usize) -> f64 {
    pattern.get(i).copied().unwrap_or(0.0)
}

enum Dashing {
    Solid,
    Hidden,
    Dashed {
        pattern: Vec<f64>,
        cycle: f64,
        dev_scale: f64,
    },
}

fn dashing(dash_array: &[f64], full_xform: Transform) -> Dashing {
    // Reject/ignore any dash array containing negative or non-finite values.
    if dash_array.is_empty() || dash_array.iter().any(|d| !d.is_finite() || *d < 0.0) {
        return Dashing::Solid;
    }
    let mut pattern: Vec<f64> = dash_array.to_vec();
    if pattern.len() % 2 == 1 {
        pattern.extend_from_within(..);
    }
    let mut cycle: f64 = pattern.iter().sum();
    if !cycle.is_finite() || cycle <= 0.0 {
        return Dashing::Solid;
    }

    let [a, b, c, d, _, _] = full_xform.0;
    let dev_scale = a.hypot(b).max(c.hypot(d));
    if !dev_scale.is_finite() || dev_scale <= 1e-12 {
        return Dashing::Hidden;
    }

    // Clamp dash cycle length to a sensible minimum in device space so tiny
    // periods cannot trigger millions of sub-pixel iterations.
    let min_user_cycle = (MIN_DEVICE_DASH_CYCLE / dev_scale).max(1e-6);
    if cycle < min_user_cycle {
        let scale_up = min_user_cycle / cycle;
        for entry in &mut pattern {
            *entry *= scale_up;
        }
        cycle = pattern.iter().sum();
        if !cycle.is_finite() || cycle <= 0.0 {
            return Dashing::Solid;
        }
    }
    Dashing::Dashed {
        pattern,
        cycle,
        dev_scale,
    }
}

fn dash_clip_rect(
    hw: f64,
    dev_scale: f64,
    miter_limit: f64,
    width: u32,
    height: u32,
) -> (f64, f64, f64, f64) {
    let max_pad = (f64::from(width.max(height)) * 2.0 + 64.0).min(8192.0);
    let pad_px = (hw * dev_scale * miter_limit.clamp(1.0, 10.0) + 4.0).clamp(4.0, max_pad);
    (
        -pad_px,
        -pad_px,
        f64::from(width) + pad_px,
        f64::from(height) + pad_px,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the dash pattern needs the stroke geometry, the transform and the canvas size together"
)]
pub(super) fn apply_dash_pattern(
    subpaths: Vec<Subpath>,
    dash_array: &[f64],
    dash_offset: f64,
    hw: f64,
    miter_limit: f64,
    full_xform: Transform,
    width: u32,
    height: u32,
) -> Vec<Subpath> {
    let (pattern, cycle, dev_scale) = match dashing(dash_array, full_xform) {
        Dashing::Solid => return subpaths,
        Dashing::Hidden => return Vec::new(),
        Dashing::Dashed {
            pattern,
            cycle,
            dev_scale,
        } => (pattern, cycle, dev_scale),
    };
    let mut dasher = Dasher {
        pattern: &pattern,
        cycle,
        offset: if dash_offset.is_finite() {
            dash_offset
        } else {
            0.0
        },
        xform: full_xform,
        clip_rect: dash_clip_rect(hw, dev_scale, miter_limit, width, height),
        out: Vec::new(),
        iterations: 0,
    };
    for sp in &subpaths {
        if dasher.subpath(sp).is_break() {
            break;
        }
    }
    dasher.out
}

struct Dasher<'a> {
    pattern: &'a [f64],
    cycle: f64,
    offset: f64,
    xform: Transform,
    clip_rect: (f64, f64, f64, f64),
    out: Vec<Subpath>,
    iterations: usize,
}

impl Dasher<'_> {
    #[inline(always)]
    fn subpath(&mut self, sp: &Subpath) -> ControlFlow<()> {
        if sp.pts.len() < 2 {
            return ControlFlow::Continue(());
        }
        let mut pts = sp.pts.clone();
        if sp.closed
            && let (Some(&first), Some(&last)) = (pts.first(), pts.last())
            && (first.0 - last.0).hypot(first.1 - last.1) > 1e-9
        {
            pts.push(first);
        }

        let mut dash = DashState::start(self.pattern, self.cycle, self.offset);
        for w in pts.windows(2) {
            let &[p0, p1] = w else { continue };
            if !(p0.0.is_finite() && p0.1.is_finite() && p1.0.is_finite() && p1.1.is_finite()) {
                continue;
            }
            let raw_len = (p1.0 - p0.0).hypot(p1.1 - p0.1);
            if !raw_len.is_finite() || raw_len <= 1e-12 {
                continue;
            }

            let da = self.xform.apply(p0.0, p0.1);
            let db = self.xform.apply(p1.0, p1.1);
            let Some((t0, t1)) = clip_segment_liang_barsky(da, db, self.clip_rect) else {
                // Entire segment lies outside the padded viewport: cull in O(1).
                dash.skip(&mut self.out, raw_len);
                continue;
            };

            if t0 > 0.0 {
                dash.skip(&mut self.out, raw_len * t0);
            }

            let at = |t: f64| (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
            let a = if t0 == 0.0 { p0 } else { at(t0) };
            let b = if t1 == 1.0 { p1 } else { at(t1) };
            self.segment(&mut dash, a, b)?;

            if t1 < 1.0 {
                dash.skip(&mut self.out, raw_len * (1.0 - t1));
            }
        }
        if self.out.len() < MAX_DASH_SUBPATHS {
            dash.flush(&mut self.out);
        }
        ControlFlow::Continue(())
    }

    #[inline(always)]
    fn segment(
        &mut self,
        dash: &mut DashState<'_>,
        (mut ax, mut ay): (f64, f64),
        (bx, by): (f64, f64),
    ) -> ControlFlow<()> {
        let mut seg_len = (bx - ax).hypot(by - ay);
        if !(seg_len.is_finite() && seg_len > 1e-12) {
            return ControlFlow::Continue(());
        }
        if dash.drawing && dash.current.is_empty() {
            dash.current.push((ax, ay));
        }
        while seg_len > 1e-12 {
            self.iterations += 1;
            if self.iterations > MAX_DASH_ITERATIONS || self.out.len() >= MAX_DASH_SUBPATHS {
                if self.out.len() < MAX_DASH_SUBPATHS {
                    dash.flush(&mut self.out);
                }
                return ControlFlow::Break(());
            }
            if dash.rem <= 1e-12 {
                dash.flush(&mut self.out);
                dash.next_entry((ax, ay));
                continue;
            }
            if seg_len < dash.rem {
                dash.rem -= seg_len;
                if dash.drawing {
                    dash.current.push((bx, by));
                }
                seg_len = 0.0;
            } else {
                let frac = dash.rem / seg_len;
                let nx = ax + (bx - ax) * frac;
                let ny = ay + (by - ay) * frac;
                if dash.drawing {
                    dash.current.push((nx, ny));
                    dash.flush(&mut self.out);
                }
                ax = nx;
                ay = ny;
                let next_len = seg_len - dash.rem;
                if !next_len.is_finite() || next_len >= seg_len {
                    break;
                }
                seg_len = next_len;
                dash.next_entry((ax, ay));
            }
        }
        ControlFlow::Continue(())
    }
}

struct DashState<'a> {
    pattern: &'a [f64],
    cycle: f64,
    idx: usize,
    rem: f64,
    drawing: bool,
    current: Vec<(f64, f64)>,
}

impl<'a> DashState<'a> {
    #[inline]
    fn start(pattern: &'a [f64], cycle: f64, offset: f64) -> Self {
        let mut offset = offset.rem_euclid(cycle);
        let mut idx = 0usize;
        let plen = pattern.len();
        for _ in 0..plen {
            let val = pat_val(pattern, idx);
            if offset <= val {
                break;
            }
            offset -= val;
            idx = if idx + 1 >= plen { 0 } else { idx + 1 };
        }
        Self {
            pattern,
            cycle,
            idx,
            rem: (pat_val(pattern, idx) - offset).max(0.0),
            drawing: idx.is_multiple_of(2),
            current: Vec::new(),
        }
    }

    #[inline]
    fn flush(&mut self, out: &mut Vec<Subpath>) {
        if self.drawing && self.current.len() >= 2 {
            out.push(Subpath {
                pts: std::mem::take(&mut self.current),
                closed: false,
            });
        } else {
            self.current.clear();
        }
    }

    #[inline]
    fn skip(&mut self, out: &mut Vec<Subpath>, dist: f64) {
        self.flush(out);
        self.advance(dist);
    }

    #[inline]
    fn next_entry(&mut self, at: (f64, f64)) {
        self.idx = if self.idx + 1 >= self.pattern.len() {
            0
        } else {
            self.idx + 1
        };
        self.drawing = self.idx.is_multiple_of(2);
        self.rem = pat_val(self.pattern, self.idx);
        if self.drawing {
            self.current.push(at);
        }
    }

    #[inline]
    fn advance(&mut self, dist: f64) {
        let pattern = self.pattern;
        if !dist.is_finite() || dist <= 0.0 || pattern.is_empty() {
            return;
        }
        let mut skip = dist.rem_euclid(self.cycle);
        if !skip.is_finite() {
            self.idx = 0;
            self.rem = pat_val(pattern, 0);
            self.drawing = true;
            return;
        }
        if skip < self.rem {
            self.rem -= skip;
            return;
        }
        skip -= self.rem;
        let len = pattern.len();
        for _ in 0..=len {
            self.idx = if self.idx + 1 >= len { 0 } else { self.idx + 1 };
            let val = pat_val(pattern, self.idx);
            if skip <= val {
                self.rem = (val - skip).max(0.0);
                self.drawing = self.idx.is_multiple_of(2);
                return;
            }
            skip -= val;
        }
        self.rem = pat_val(pattern, self.idx);
        self.drawing = self.idx.is_multiple_of(2);
    }
}
