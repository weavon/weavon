//! SVG path data (`d="..."`), basic geometric shapes, and `transform="..."` parsers.

use std::f64::consts::{PI, TAU};

use crate::scene::{GradientUnits, PathSeg, Transform};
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

    /// Skips ASCII digits. Returns `true` if there was at least one.
    fn skip_digits(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        self.pos > start
    }

    /// Reads an SVG number (`[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?`).
    pub(crate) fn next_number(&mut self) -> Option<f64> {
        self.skip_ws_comma();
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut digits = self.skip_digits();
        if self.peek() == Some(b'.') {
            self.pos += 1;
            digits |= self.skip_digits();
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
            if !self.skip_digits() {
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

/// Adds `count` segments to the running `total` while enforcing
/// `limits.max_path_segments`.
pub(crate) fn charge_segments(
    total: &mut usize,
    limits: &SvgLimits,
    count: usize,
) -> Result<(), VectorError> {
    *total = total.saturating_add(count);
    if *total > limits.max_path_segments {
        return Err(VectorError::LimitExceeded("max_path_segments"));
    }
    Ok(())
}

/// Parses an SVG `d` attribute into [`PathSeg`] commands while enforcing
/// `limits.max_path_segments` against the running `total_segments`.
pub(crate) fn parse_path_data(
    d: &str,
    limits: &SvgLimits,
    total_segments: &mut usize,
) -> Result<Vec<PathSeg>, VectorError> {
    let mut cur = Cursor::new(d);
    let mut path = PathState {
        segs: Vec::new(),
        total: total_segments,
        limits,
        pos: (0.0, 0.0),
        start: (0.0, 0.0),
        cubic_ctrl: None,
        quad_ctrl: None,
    };
    let mut cmd: Option<u8> = None;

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
        if matches!(active, b'A' | b'a') {
            let Some(arc) = path.read_arc(&mut cur, active == b'a') else {
                break;
            };
            path.push_arc(arc)?;
            continue;
        }
        let Some(seg) = path.read_segment(&mut cur, active) else {
            break;
        };
        path.push(seg)?;
        cmd = match active {
            // Subsequent coordinate pairs after M/m are implicit L/l.
            b'M' => Some(b'L'),
            b'm' => Some(b'l'),
            b'Z' | b'z' => None,
            _ => cmd,
        };
    }
    Ok(path.segs)
}

/// The path so far. [`PathState::push`] is the only writer of the current
/// point and of the control points that `S` and `T` reflect.
struct PathState<'a> {
    segs: Vec<PathSeg>,
    total: &'a mut usize,
    limits: &'a SvgLimits,
    pos: (f64, f64),
    start: (f64, f64),
    cubic_ctrl: Option<(f64, f64)>,
    quad_ctrl: Option<(f64, f64)>,
}

/// The arguments of an `A` command, with an absolute end point.
struct Arc {
    radii: (f64, f64),
    x_axis_rot_deg: f64,
    large_arc: bool,
    sweep: bool,
    end: (f64, f64),
}

impl PathState<'_> {
    fn push(&mut self, seg: PathSeg) -> Result<(), VectorError> {
        charge_segments(self.total, self.limits, 1)?;
        self.segs.push(seg);
        (self.cubic_ctrl, self.quad_ctrl) = (None, None);
        self.pos = match seg {
            PathSeg::MoveTo(x, y) => {
                self.start = (x, y);
                (x, y)
            }
            PathSeg::LineTo(x, y) => (x, y),
            PathSeg::QuadTo(x1, y1, x, y) => {
                self.quad_ctrl = Some((x1, y1));
                (x, y)
            }
            PathSeg::CubicTo(_, _, x2, y2, x, y) => {
                self.cubic_ctrl = Some((x2, y2));
                (x, y)
            }
            PathSeg::Close => self.start,
        };
        Ok(())
    }

    fn push_arc(&mut self, arc: Arc) -> Result<(), VectorError> {
        let end = arc.end;
        arc_to_cubics(self.pos, &arc, &mut |seg| self.push(seg))?;
        self.pos = end;
        (self.cubic_ctrl, self.quad_ctrl) = (None, None);
        Ok(())
    }

    /// Reads a coordinate pair and makes it absolute.
    fn point(&self, cur: &mut Cursor<'_>, rel: bool) -> Option<(f64, f64)> {
        let (x, y) = cur.next_pair()?;
        Some(if rel {
            (self.pos.0 + x, self.pos.1 + y)
        } else {
            (x, y)
        })
    }

    /// Returns the reflection of `ctrl` in the current point, for `S` and `T`.
    fn reflect(&self, ctrl: Option<(f64, f64)>) -> (f64, f64) {
        let (cx, cy) = self.pos;
        ctrl.map_or((cx, cy), |(px, py)| (2.0 * cx - px, 2.0 * cy - py))
    }

    /// Reads the arguments of `cmd` into an absolute segment. Returns `None`
    /// for an unknown command or an incomplete argument list.
    fn read_segment(&self, cur: &mut Cursor<'_>, cmd: u8) -> Option<PathSeg> {
        let rel = cmd.is_ascii_lowercase();
        let (cx, cy) = self.pos;
        Some(match cmd.to_ascii_uppercase() {
            b'M' => {
                let (x, y) = self.point(cur, rel)?;
                PathSeg::MoveTo(x, y)
            }
            b'L' => {
                let (x, y) = self.point(cur, rel)?;
                PathSeg::LineTo(x, y)
            }
            b'H' => {
                let x = cur.next_number()?;
                PathSeg::LineTo(if rel { cx + x } else { x }, cy)
            }
            b'V' => {
                let y = cur.next_number()?;
                PathSeg::LineTo(cx, if rel { cy + y } else { y })
            }
            b'C' | b'S' => {
                let (x1, y1) = if cmd.eq_ignore_ascii_case(&b'C') {
                    self.point(cur, rel)?
                } else {
                    self.reflect(self.cubic_ctrl)
                };
                let (x2, y2) = self.point(cur, rel)?;
                let (x, y) = self.point(cur, rel)?;
                PathSeg::CubicTo(x1, y1, x2, y2, x, y)
            }
            b'Q' | b'T' => {
                let (x1, y1) = if cmd.eq_ignore_ascii_case(&b'Q') {
                    self.point(cur, rel)?
                } else {
                    self.reflect(self.quad_ctrl)
                };
                let (x, y) = self.point(cur, rel)?;
                PathSeg::QuadTo(x1, y1, x, y)
            }
            b'Z' => PathSeg::Close,
            _ => return None,
        })
    }

    fn read_arc(&self, cur: &mut Cursor<'_>, rel: bool) -> Option<Arc> {
        Some(Arc {
            radii: cur.next_pair()?,
            x_axis_rot_deg: cur.next_number()?,
            large_arc: cur.next_flag()?,
            sweep: cur.next_flag()?,
            end: self.point(cur, rel)?,
        })
    }
}

/// Converts an SVG elliptical arc from `(x1, y1)` to `(x2, y2)` into exact
/// cubic Bézier segments following SVG 1.1 Appendix F.6.5 / F.6.6.
fn arc_to_cubics(
    (x1, y1): (f64, f64),
    arc: &Arc,
    emit: &mut impl FnMut(PathSeg) -> Result<(), VectorError>,
) -> Result<(), VectorError> {
    let (x2, y2) = arc.end;
    if (x1 - x2).abs() <= 1e-12 && (y1 - y2).abs() <= 1e-12 {
        return Ok(());
    }
    let mut rx = arc.radii.0.abs();
    let mut ry = arc.radii.1.abs();
    if rx <= 1e-12 || ry <= 1e-12 {
        return emit(PathSeg::LineTo(x2, y2));
    }

    let phi = arc.x_axis_rot_deg.to_radians();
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
    let sign = if arc.large_arc == arc.sweep {
        -1.0
    } else {
        1.0
    };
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
    if !arc.sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if arc.sweep && dtheta < 0.0 {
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
        charge_segments(total_segments, limits, 1)?;
        if segs.is_empty() {
            segs.push(PathSeg::MoveTo(x, y));
        } else {
            segs.push(PathSeg::LineTo(x, y));
        }
    }
    if closed && !segs.is_empty() {
        charge_segments(total_segments, limits, 1)?;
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
        let mut args = [0.0; 6];
        let mut count = 0;
        while let Some(slot) = args.get_mut(count)
            && let Some(v) = cur.next_number()
        {
            *slot = v;
            count += 1;
        }
        if count == 0 {
            continue;
        }
        let [a, b, c, ..] = args;
        let step = match name.to_ascii_lowercase().as_str() {
            "matrix" if count == 6 => Transform(args),
            "translate" => Transform::translate(a, b),
            "scale" => Transform::scale(a, if count > 1 { b } else { a }),
            "rotate" if count > 2 => Transform::rotate_around(a.to_radians(), b, c),
            "rotate" => Transform::rotate(a.to_radians()),
            "skewx" => Transform::skew_x(a.to_radians()),
            "skewy" => Transform::skew_y(a.to_radians()),
            _ => continue,
        };
        if step.is_finite() {
            result = result.multiply(step);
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

/// Returns the transform from `units` to the user space of a shape with `bounds`.
pub(crate) fn obb_transform(units: GradientUnits, bounds: Option<[f64; 4]>) -> Transform {
    match (units, bounds) {
        (GradientUnits::ObjectBoundingBox, Some([x0, y0, x1, y1])) => {
            Transform([x1 - x0, 0.0, 0.0, y1 - y0, x0, y0])
        }
        _ => Transform::identity(),
    }
}

pub(crate) fn transform_seg(seg: PathSeg, xform: Transform) -> PathSeg {
    match seg {
        PathSeg::MoveTo(x, y) => {
            let (x, y) = xform.apply(x, y);
            PathSeg::MoveTo(x, y)
        }
        PathSeg::LineTo(x, y) => {
            let (x, y) = xform.apply(x, y);
            PathSeg::LineTo(x, y)
        }
        PathSeg::QuadTo(x1, y1, x, y) => {
            let (x1, y1) = xform.apply(x1, y1);
            let (x, y) = xform.apply(x, y);
            PathSeg::QuadTo(x1, y1, x, y)
        }
        PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
            let (x1, y1) = xform.apply(x1, y1);
            let (x2, y2) = xform.apply(x2, y2);
            let (x, y) = xform.apply(x, y);
            PathSeg::CubicTo(x1, y1, x2, y2, x, y)
        }
        PathSeg::Close => PathSeg::Close,
    }
}
