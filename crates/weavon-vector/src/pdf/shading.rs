use std::fmt::Write as _;

use crate::raster::clamp_focus;
use crate::scene::{
    Bounds, Color, FillRule, GradientStop, Paint, PathSeg, SpreadMethod, Stroke, Transform,
    rect_bounds, stroked_rect,
};
use crate::svg_path::{obb_transform, path_bounds};

use super::effects::transparency_group;
use super::resources::{PdfDirectResource, PdfResources, quantize_alpha};
use super::{Content, PDF_SCALE, clip_op, is_valid_pdf_cm, push_num, write_cm, write_path_ops};

const MAX_PERIODS: f64 = 1024.0;

#[derive(Clone, Copy)]
enum Channels {
    Color,
    Alpha,
}

struct Gradient<'a> {
    /// `[x1, y1, x2, y2]`, or `[fx, fy, cx, cy]` when `radius` is not `None`.
    points: [f64; 4],
    radius: Option<f64>,
    stops: &'a [GradientStop],
    spread: SpreadMethod,
    transform: Transform,
    area: Bounds,
}

impl<'a> Gradient<'a> {
    fn new(paint: &'a Paint, bounds: Bounds, painted: [f64; 4]) -> Option<Self> {
        let (points, radius, stops, spread, units, transform) = match paint {
            Paint::LinearGradient(g) => (
                [g.x1, g.y1, g.x2, g.y2],
                None,
                &g.stops,
                g.spread,
                g.units,
                g.transform,
            ),
            Paint::RadialGradient(g) => {
                let (dx, dy) = clamp_focus(g.fx - g.cx, g.fy - g.cy, g.r);
                (
                    [g.cx + dx, g.cy + dy, g.cx, g.cy],
                    Some(g.r),
                    &g.stops,
                    g.spread,
                    g.units,
                    g.transform,
                )
            }
            Paint::Solid(_) | Paint::Pattern(_) => return None,
        };
        let transform = obb_transform(units, Some(bounds)).multiply(transform);
        let [x1, y1, x2, y2] = points;
        let length = radius.unwrap_or((x2 - x1).hypot(y2 - y1));
        let is_drawable = length * PDF_SCALE as f64 >= 1.0
            && length <= super::MAX_PDF_NUM
            && is_valid_pdf_cm(transform)
            && !stops.is_empty();
        let area = rect_bounds(painted, transform.inverse()?)?;
        is_drawable.then_some(Self {
            points,
            radius,
            stops,
            spread,
            transform,
            area,
        })
    }

    fn periods(&self) -> (f64, f64) {
        if self.spread == SpreadMethod::Pad {
            return (0.0, 1.0);
        }
        let [x1, y1, x2, y2] = self.points;
        let (dx, dy) = (x2 - x1, y2 - y1);
        let [left, top, right, bottom] = self.area;
        let mut range = (f64::INFINITY, f64::NEG_INFINITY);
        for (x, y) in [(left, top), (right, top), (right, bottom), (left, bottom)] {
            let (px, py) = (x - x1, y - y1);
            let t = match self.radius {
                None => (px * dx + py * dy) / (dx * dx + dy * dy),
                // The circle of `t` holds the disk around the focal point whose
                // radius is `t * (r - distance)`, so `t` is not larger than this.
                Some(r) => px.hypot(py) / (r - dx.hypot(dy)).max(1e-3 * r),
            };
            range = (range.0.min(t), range.1.max(t));
        }
        let first = match self.radius {
            None => range.0.floor(),
            Some(_) => 0.0,
        };
        let last = range.1.ceil().max(first + 1.0);
        (first, last.min(first + MAX_PERIODS))
    }

    fn dict(&self, channels: Channels) -> String {
        let [x1, y1, x2, y2] = self.points;
        let (first, last) = self.periods();
        let at = |t: f64| [x1 + (x2 - x1) * t, y1 + (y2 - y1) * t];
        let ([ax, ay], [bx, by]) = (at(first), at(last));
        let mut dict = String::from("<< /ShadingType ");
        match self.radius {
            None => {
                dict.push_str("2 /Coords ");
                push_array(&mut dict, &[ax, ay, bx, by]);
            }
            Some(r) => {
                dict.push_str("3 /Coords ");
                push_array(&mut dict, &[ax, ay, r * first, bx, by, r * last]);
            }
        }
        dict.push_str(match channels {
            Channels::Color => " /ColorSpace /DeviceRGB /Domain ",
            Channels::Alpha => " /ColorSpace /DeviceGray /Domain ",
        });
        push_array(&mut dict, &[first, last]);
        dict.push_str(" /Extend [true true] /Function ");
        let period = stops_function(self.stops, channels);
        let periods: Vec<Piece> = (0..(last - first) as usize)
            .map(|index| Piece {
                end: first + (index + 1) as f64,
                function: period.clone(),
                reversed: self.spread == SpreadMethod::Reflect
                    && (first + index as f64).rem_euclid(2.0) >= 1.0,
            })
            .collect();
        push_stitched(&mut dict, first, &periods);
        dict.push_str(" >>");
        dict
    }

    fn uniform_alpha(&self) -> Option<f64> {
        let first = self.stops.first()?.color.a;
        let is_uniform = self.stops.iter().all(|stop| stop.color.a == first);
        is_uniform.then(|| f64::from(first) / 255.0)
    }
}

struct Piece {
    end: f64,
    function: String,
    reversed: bool,
}

fn stops_function(stops: &[GradientStop], channels: Channels) -> String {
    let values = |stop: &GradientStop| {
        let Color { r, g, b, a } = stop.color;
        let channels = match channels {
            Channels::Color => &[r, g, b][..],
            Channels::Alpha => &[a],
        };
        let units = channels.iter().map(|v| f64::from(*v) / 255.0);
        units.collect::<Vec<_>>()
    };
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut from = stops.first();
    let end = stops.last().map(|last| GradientStop {
        offset: 1.0,
        ..*last
    });
    for stop in stops.iter().chain(&end) {
        // The bounds of a function must increase after the numbers are rounded.
        let offset = i64::from(quantize_alpha(stop.offset as f32));
        if let Some(from) = from.filter(|_| offset > start) {
            let mut function = String::from("<< /FunctionType 2 /Domain [0 1] /C0 ");
            push_array(&mut function, &values(from));
            function.push_str(" /C1 ");
            push_array(&mut function, &values(stop));
            function.push_str(" /N 1 >>");
            pieces.push(Piece {
                end: offset as f64 / PDF_SCALE as f64,
                function,
                reversed: false,
            });
            start = offset;
        }
        from = Some(stop);
    }
    let mut out = String::new();
    push_stitched(&mut out, 0.0, &pieces);
    out
}

fn push_stitched(out: &mut String, start: f64, pieces: &[Piece]) {
    if let [
        Piece {
            function,
            end,
            reversed: false,
        },
    ] = pieces
        && (start, *end) == (0.0, 1.0)
    {
        out.push_str(function);
        return;
    }
    let ends: Vec<f64> = pieces.iter().map(|piece| piece.end).collect();
    out.push_str("<< /FunctionType 3 /Domain ");
    push_array(out, &[start, ends.last().copied().unwrap_or(1.0)]);
    out.push_str(" /Functions [");
    for piece in pieces {
        out.push_str(&piece.function);
    }
    out.push_str("] /Bounds ");
    push_array(out, ends.split_last().map_or(&[], |(_, bounds)| bounds));
    out.push_str(" /Encode [");
    for piece in pieces {
        out.push_str(if piece.reversed { "1 0 " } else { "0 1 " });
    }
    out.push_str("] >>");
}

fn push_array(out: &mut String, numbers: &[f64]) {
    out.push('[');
    for (index, number) in numbers.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        push_num(out, *number);
    }
    out.push(']');
}

impl Content<'_, '_> {
    fn direct_resource(
        &mut self,
        prefix: &str,
        list: fn(&mut PdfResources) -> &mut Vec<PdfDirectResource>,
        dict: String,
    ) -> Option<usize> {
        let room = self.end - self.out.len();
        let list = list(&mut self.table.as_mut()?.resources);
        if let Some(index) = list.iter().position(|known| known.dict == dict) {
            return Some(index + 1);
        }
        if dict.len() > room {
            self.exceeded = true;
            return None;
        }
        self.end -= dict.len();
        let number = list.len() + 1;
        list.push(PdfDirectResource {
            name: weavon_ast::join_text!(prefix, number),
            dict,
        });
        Some(number)
    }

    fn shading(&mut self, gradient: &Gradient<'_>, channels: Channels) -> Option<usize> {
        self.direct_resource("Sh", |r| &mut r.shadings, gradient.dict(channels))
    }

    /// An alpha that changes along the gradient needs a soft mask.
    fn gradient_alpha(&mut self, gradient: &Gradient<'_>, painted: [f64; 4], opacity: f64) {
        if let Some(alpha) = gradient.uniform_alpha() {
            let alpha = (alpha * opacity) as f32;
            self.alpha(alpha, alpha);
            return;
        }
        self.alpha(opacity as f32, opacity as f32);
        let Some(number) = self.shading(gradient, Channels::Alpha) else {
            return;
        };
        let form = transparency_group(self, painted, |form| {
            write_cm(form, gradient.transform);
            let _ = writeln!(form, "/Sh{number} sh");
        });
        if let Some(form) = form {
            self.soft_mask("Luminosity", form);
        }
    }
}

/// Returns `false` and writes nothing when `paint` is not a gradient, or when
/// the stream cannot name shadings.
pub(super) fn emit_fill(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    paint: &Paint,
    opacity: f64,
) -> bool {
    let Some(bounds) = path_bounds(segs).filter(|_| out.has_effects()) else {
        return false;
    };
    let [x0, y0, x1, y1] = bounds;
    let painted = [x0, y0, x1 - x0, y1 - y0];
    let Some(gradient) = Gradient::new(paint, bounds, painted) else {
        return false;
    };
    let Some(number) = out.shading(&gradient, Channels::Color) else {
        return true;
    };
    out.push_str("q\n");
    write_path_ops(out, segs);
    out.push_str(clip_op(rule));
    out.gradient_alpha(&gradient, painted, opacity);
    write_cm(out, gradient.transform);
    let _ = writeln!(out, "/Sh{number} sh");
    out.push_str("Q\n");
    true
}

/// Returns `false` and writes nothing in the cases of [`emit_fill`].
pub(super) fn select_stroke(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    stroke: &Stroke,
    opacity: f64,
    ctm: Transform,
) -> bool {
    let Some(bounds) = path_bounds(segs).filter(|_| out.has_effects()) else {
        return false;
    };
    let painted = stroked_rect(bounds, stroke);
    let Some(gradient) = Gradient::new(&stroke.paint, bounds, painted) else {
        return false;
    };
    let matrix = ctm.multiply(gradient.transform);
    if !is_valid_pdf_cm(matrix) {
        return false;
    }
    let mut dict = String::from("<< /Type /Pattern /PatternType 2 /Matrix ");
    push_array(&mut dict, &matrix.0);
    dict.push_str(" /Shading ");
    dict.push_str(&gradient.dict(Channels::Color));
    dict.push_str(" >>");
    if let Some(number) = out.direct_resource("SP", |r| &mut r.shading_patterns, dict) {
        out.gradient_alpha(&gradient, painted, opacity);
        let _ = writeln!(out, "/Pattern CS /SP{number} SCN");
    }
    true
}
