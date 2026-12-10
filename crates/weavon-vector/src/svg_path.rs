//! SVG path data (`d="..."`), basic geometric shapes, and `transform="..."` parsers.

use std::f64::consts::{PI, TAU};

use crate::scene::{PathSeg, Transform};
use crate::{SvgLimits, VectorError};

/// Cubic Bézier approximation constant for a quarter circle: `4/3 * tan(pi/8)`.
pub(crate) const KAPPA: f64 = 0.552_284_749_830_793_6;

/// Scanner over SVG numeric / path / transform strings.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    pub(crate) fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    pub(crate) fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    pub(crate) fn skip_ws_comma(&mut self) {
        self.skip_ws();
        if self.peek() == Some(b',') {
            self.pos += 1;
            self.skip_ws();
        }
    }

    /// Reads an SVG number (`[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?`).
    pub(crate) fn next_number(&mut self) -> Option<f64> {
        self.skip_ws_comma();
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut digits = false;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            digits = true;
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                digits = true;
                self.pos += 1;
            }
        }
        if !digits {
            self.pos = start;
            return None;
        }
        let exp_mark = self.pos;
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_mark;
            }
        }
        let slice = std::str::from_utf8(self.bytes.get(start..self.pos)?).ok()?;
        let val: f64 = slice.parse().ok()?;
        if val.is_finite() {
            Some(val)
        } else {
            self.pos = start;
            None
        }
    }

    /// Reads a single SVG elliptical arc flag (`'0'` or `'1'`), allowing
    /// compressed forms like `0150` with no separating whitespace.
    fn next_flag(&mut self) -> Option<bool> {
        self.skip_ws_comma();
        match self.peek()? {
            b'0' => {
                self.pos += 1;
                Some(false)
            }
            b'1' => {
                self.pos += 1;
                Some(true)
            }
            _ => None,
        }
    }

    fn next_pair(&mut self) -> Option<(f64, f64)> {
        let x = self.next_number()?;
        let y = self.next_number()?;
        Some((x, y))
    }
}

/// Parses an SVG `d` attribute into [`PathSeg`] commands while enforcing
/// `limits.max_path_segments` against the running `segment_budget`.
pub(crate) fn parse_path_data(
    d: &str,
    limits: &SvgLimits,
    total_segments: &mut usize,
) -> Result<Vec<PathSeg>, VectorError> {
    let mut cur = Cursor::new(d);
    let mut segs = Vec::new();
    let mut cx = 0.0_f64;
    let mut cy = 0.0_f64;
    let mut sx = 0.0_f64;
    let mut sy = 0.0_f64;
    let mut last_cubic_ctrl: Option<(f64, f64)> = None;
    let mut last_quad_ctrl: Option<(f64, f64)> = None;
    let mut cmd: Option<u8> = None;

    let push_seg =
        |segs: &mut Vec<PathSeg>, total: &mut usize, seg: PathSeg| -> Result<(), VectorError> {
            *total = total.saturating_add(1);
            if *total > limits.max_path_segments {
                return Err(VectorError::LimitExceeded("max_path_segments"));
            }
            segs.push(seg);
            Ok(())
        };

    while !cur.is_eof() {
        cur.skip_ws_comma();
        let Some(b) = cur.peek() else { break };
        if b.is_ascii_alphabetic() {
            cmd = Some(b);
            cur.pos += 1;
        } else if cmd.is_none() {
            break;
        }
        let Some(active) = cmd else { break };
        match active {
            b'M' | b'm' => {
                let rel = active == b'm';
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                push_seg(&mut segs, total_segments, PathSeg::MoveTo(nx, ny))?;
                cx = nx;
                cy = ny;
                sx = nx;
                sy = ny;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                // Subsequent coordinate pairs after M/m are implicit L/l.
                cmd = Some(if rel { b'l' } else { b'L' });
            }
            b'L' | b'l' => {
                let rel = active == b'l';
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                push_seg(&mut segs, total_segments, PathSeg::LineTo(nx, ny))?;
                cx = nx;
                cy = ny;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'H' | b'h' => {
                let rel = active == b'h';
                let Some(x) = cur.next_number() else { break };
                let nx = if rel { cx + x } else { x };
                push_seg(&mut segs, total_segments, PathSeg::LineTo(nx, cy))?;
                cx = nx;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'V' | b'v' => {
                let rel = active == b'v';
                let Some(y) = cur.next_number() else { break };
                let ny = if rel { cy + y } else { y };
                push_seg(&mut segs, total_segments, PathSeg::LineTo(cx, ny))?;
                cy = ny;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'C' | b'c' => {
                let rel = active == b'c';
                let Some((x1, y1)) = cur.next_pair() else {
                    break;
                };
                let Some((x2, y2)) = cur.next_pair() else {
                    break;
                };
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (ax1, ay1, ax2, ay2, ax, ay) = if rel {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                push_seg(
                    &mut segs,
                    total_segments,
                    PathSeg::CubicTo(ax1, ay1, ax2, ay2, ax, ay),
                )?;
                last_cubic_ctrl = Some((ax2, ay2));
                last_quad_ctrl = None;
                cx = ax;
                cy = ay;
            }
            b'S' | b's' => {
                let rel = active == b's';
                let Some((x2, y2)) = cur.next_pair() else {
                    break;
                };
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (ax1, ay1) = match last_cubic_ctrl {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let (ax2, ay2, ax, ay) = if rel {
                    (cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x2, y2, x, y)
                };
                push_seg(
                    &mut segs,
                    total_segments,
                    PathSeg::CubicTo(ax1, ay1, ax2, ay2, ax, ay),
                )?;
                last_cubic_ctrl = Some((ax2, ay2));
                last_quad_ctrl = None;
                cx = ax;
                cy = ay;
            }
            b'Q' | b'q' => {
                let rel = active == b'q';
                let Some((x1, y1)) = cur.next_pair() else {
                    break;
                };
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (ax1, ay1, ax, ay) = if rel {
                    (cx + x1, cy + y1, cx + x, cy + y)
                } else {
                    (x1, y1, x, y)
                };
                push_seg(&mut segs, total_segments, PathSeg::QuadTo(ax1, ay1, ax, ay))?;
                last_quad_ctrl = Some((ax1, ay1));
                last_cubic_ctrl = None;
                cx = ax;
                cy = ay;
            }
            b'T' | b't' => {
                let rel = active == b't';
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (ax1, ay1) = match last_quad_ctrl {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let (ax, ay) = if rel { (cx + x, cy + y) } else { (x, y) };
                push_seg(&mut segs, total_segments, PathSeg::QuadTo(ax1, ay1, ax, ay))?;
                last_quad_ctrl = Some((ax1, ay1));
                last_cubic_ctrl = None;
                cx = ax;
                cy = ay;
            }
            b'A' | b'a' => {
                let rel = active == b'a';
                let Some((rx, ry)) = cur.next_pair() else {
                    break;
                };
                let Some(x_rot) = cur.next_number() else {
                    break;
                };
                let Some(large_arc) = cur.next_flag() else {
                    break;
                };
                let Some(sweep) = cur.next_flag() else {
                    break;
                };
                let Some((x, y)) = cur.next_pair() else {
                    break;
                };
                let (nx, ny) = if rel { (cx + x, cy + y) } else { (x, y) };
                arc_to_cubics(
                    cx,
                    cy,
                    rx,
                    ry,
                    x_rot,
                    large_arc,
                    sweep,
                    nx,
                    ny,
                    &mut |seg| push_seg(&mut segs, total_segments, seg),
                )?;
                cx = nx;
                cy = ny;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'Z' | b'z' => {
                push_seg(&mut segs, total_segments, PathSeg::Close)?;
                cx = sx;
                cy = sy;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                cmd = None;
            }
            _ => break,
        }
    }
    Ok(segs)
}

/// Converts an SVG elliptical arc from `(x1, y1)` to `(x2, y2)` into exact
/// cubic Bézier segments following SVG 1.1 Appendix F.6.5 / F.6.6.
#[allow(
    clippy::too_many_arguments,
    reason = "the function takes the start point, the seven values of the SVG arc command and the output callback"
)]
fn arc_to_cubics(
    x1: f64,
    y1: f64,
    rx_in: f64,
    ry_in: f64,
    x_axis_rot_deg: f64,
    large_arc: bool,
    sweep: bool,
    x2: f64,
    y2: f64,
    emit: &mut impl FnMut(PathSeg) -> Result<(), VectorError>,
) -> Result<(), VectorError> {
    if (x1 - x2).abs() <= 1e-12 && (y1 - y2).abs() <= 1e-12 {
        return Ok(());
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx <= 1e-12 || ry <= 1e-12 {
        return emit(PathSeg::LineTo(x2, y2));
    }

    let phi = x_axis_rot_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();

    // Step 1: transform midpoint into rotated ellipse frame.
    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    // Step 2: scale radii up if they are too small to span the endpoints.
    let mut rx_sq = rx * rx;
    let mut ry_sq = ry * ry;
    let x1p_sq = x1p * x1p;
    let y1p_sq = y1p * y1p;
    let lambda = x1p_sq / rx_sq + y1p_sq / ry_sq;
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
        rx_sq = rx * rx;
        ry_sq = ry * ry;
    }

    // Step 3: compute ellipse center in rotated frame.
    let num = (rx_sq * ry_sq - rx_sq * y1p_sq - ry_sq * x1p_sq).max(0.0);
    let den = rx_sq * y1p_sq + ry_sq * x1p_sq;
    let coef = if den > 1e-18 { (num / den).sqrt() } else { 0.0 };
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = sign * coef * (rx * y1p / ry);
    let cyp = sign * coef * (-ry * x1p / rx);

    // Step 4: map center back to user coordinates.
    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) * 0.5;

    // Step 5: compute start angle and sweep angle.
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }

    // Step 6: subdivide sweep into <= 90-degree arcs and convert each to cubic.
    let seg_count = ((dtheta.abs() / (PI * 0.5)).ceil() as usize).clamp(1, 8);
    let delta = dtheta / (seg_count as f64);
    let alpha = (4.0 / 3.0) * (delta * 0.25).tan();

    let map_pt = |px: f64, py: f64| -> (f64, f64) {
        (
            cx + cos_phi * rx * px - sin_phi * ry * py,
            cy + sin_phi * rx * px + cos_phi * ry * py,
        )
    };

    for i in 0..seg_count {
        let t0 = theta1 + delta * (i as f64);
        let t1 = t0 + delta;
        let (sin0, cos0) = t0.sin_cos();
        let (sin1, cos1) = t1.sin_cos();

        let (c1x, c1y) = map_pt(cos0 - alpha * sin0, sin0 + alpha * cos0);
        let (c2x, c2y) = map_pt(cos1 + alpha * sin1, sin1 - alpha * cos1);
        let (ex, ey) = if i + 1 == seg_count {
            (x2, y2)
        } else {
            map_pt(cos1, sin1)
        };
        emit(PathSeg::CubicTo(c1x, c1y, c2x, c2y, ex, ey))?;
    }
    Ok(())
}

fn vec_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    (ux * vy - uy * vx).atan2(ux * vx + uy * vy)
}

/// Builds a rectangle path, including optional rounded corners `(rx, ry)`.
pub(crate) fn rect_path(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<PathSeg> {
    if !(w > 0.0 && h > 0.0) {
        return Vec::new();
    }
    let rx = rx.clamp(0.0, w * 0.5);
    let ry = ry.clamp(0.0, h * 0.5);
    if rx <= 1e-12 || ry <= 1e-12 {
        return vec![
            PathSeg::MoveTo(x, y),
            PathSeg::LineTo(x + w, y),
            PathSeg::LineTo(x + w, y + h),
            PathSeg::LineTo(x, y + h),
            PathSeg::Close,
        ];
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    vec![
        PathSeg::MoveTo(x + rx, y),
        PathSeg::LineTo(x + w - rx, y),
        PathSeg::CubicTo(x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry),
        PathSeg::LineTo(x + w, y + h - ry),
        PathSeg::CubicTo(
            x + w,
            y + h - ry + ky,
            x + w - rx + kx,
            y + h,
            x + w - rx,
            y + h,
        ),
        PathSeg::LineTo(x + rx, y + h),
        PathSeg::CubicTo(x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry),
        PathSeg::LineTo(x, y + ry),
        PathSeg::CubicTo(x, y + ry - ky, x + rx - kx, y, x + rx, y),
        PathSeg::Close,
    ]
}

/// Builds a closed 4-cubic ellipse path centered at `(cx, cy)`.
pub(crate) fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<PathSeg> {
    if !(rx > 0.0 && ry > 0.0) {
        return Vec::new();
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    vec![
        PathSeg::MoveTo(cx + rx, cy),
        PathSeg::CubicTo(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        PathSeg::CubicTo(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        PathSeg::CubicTo(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        PathSeg::CubicTo(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        PathSeg::Close,
    ]
}

/// Parses an SVG `points` attribute into a polyline or closed polygon path.
pub(crate) fn parse_points(
    points: &str,
    closed: bool,
    limits: &SvgLimits,
    total_segments: &mut usize,
) -> Result<Vec<PathSeg>, VectorError> {
    let mut cur = Cursor::new(points);
    let mut segs = Vec::new();
    while let Some((x, y)) = cur.next_pair() {
        *total_segments = total_segments.saturating_add(1);
        if *total_segments > limits.max_path_segments {
            return Err(VectorError::LimitExceeded("max_path_segments"));
        }
        if segs.is_empty() {
            segs.push(PathSeg::MoveTo(x, y));
        } else {
            segs.push(PathSeg::LineTo(x, y));
        }
    }
    if closed && !segs.is_empty() {
        *total_segments = total_segments.saturating_add(1);
        if *total_segments > limits.max_path_segments {
            return Err(VectorError::LimitExceeded("max_path_segments"));
        }
        segs.push(PathSeg::Close);
    }
    Ok(segs)
}

/// Parses an SVG `transform="..."` attribute list into a composed [`Transform`].
pub(crate) fn parse_transform(input: &str) -> Transform {
    let mut result = Transform::identity();
    let mut rest = input.trim();
    while !rest.is_empty() {
        let Some((name, after_open)) = rest.split_once('(') else {
            break;
        };
        let name = name.trim();
        let Some((args_str, tail)) = after_open.split_once(')') else {
            break;
        };
        rest = tail.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');

        let mut cur = Cursor::new(args_str);
        let mut nums = Vec::with_capacity(6);
        while let Some(v) = cur.next_number() {
            nums.push(v);
            if nums.len() >= 6 {
                break;
            }
        }
        let step = match (name.to_ascii_lowercase().as_str(), nums.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Some(Transform([a, b, c, d, e, f])),
            ("translate", &[tx, ..]) => {
                let ty = nums.get(1).copied().unwrap_or(0.0);
                Some(Transform::translate(tx, ty))
            }
            ("scale", &[sx, ..]) => {
                let sy = nums.get(1).copied().unwrap_or(sx);
                Some(Transform::scale(sx, sy))
            }
            ("rotate", &[deg, cx, cy, ..]) => {
                Some(Transform::rotate_around(deg.to_radians(), cx, cy))
            }
            ("rotate", &[deg, ..]) => Some(Transform::rotate(deg.to_radians())),
            ("skewx", &[deg, ..]) => Some(Transform::skew_x(deg.to_radians())),
            ("skewy", &[deg, ..]) => Some(Transform::skew_y(deg.to_radians())),
            _ => None,
        };
        if let Some(m) = step
            && m.is_finite()
        {
            result = result.multiply(m);
        }
    }
    result
}

/// Computes the axis-aligned bounding box `[min_x, min_y, max_x, max_y]` of a path.
pub(crate) fn path_bounds(segs: &[PathSeg]) -> Option<[f64; 4]> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut include = |x: f64, y: f64| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    };
    for &seg in segs {
        match seg {
            PathSeg::MoveTo(x, y) | PathSeg::LineTo(x, y) => include(x, y),
            PathSeg::QuadTo(x1, y1, x, y) => {
                include(x1, y1);
                include(x, y);
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                include(x1, y1);
                include(x2, y2);
                include(x, y);
            }
            PathSeg::Close => {}
        }
    }
    if min_x.is_finite() && min_y.is_finite() {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}
