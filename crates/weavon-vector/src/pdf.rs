//! Pure-Rust PDF content-stream vector operator emitter.
//!
//! Converts a [`Scene`] (in SVG Y-down coordinates) into PDF 1.4+ graphics
//! operators inside an isolated `q ... Q` block spanning `[0..scene.width,
//! 0..scene.height]` in standard Y-up PDF user space.

use std::fmt::{self, Write as _};
use weavon_ast::slicing::EditExt as _;

use crate::VectorError;

use crate::scene::{
    ClipPath, Color, Fill, FillRule, GradientUnits, Item, LineCap, LineJoin, LinearGradient, Paint,
    PathSeg, RadialGradient, Scene, Stroke, TextAnchor, TextChunk, TextItem, Transform,
    sample_gradient_stops,
};
use crate::stroke_font::{fallback_run_paths, fallback_text_advance, fallback_text_paths};
use crate::svg_path::KAPPA;
use crate::svg_path::path_bounds;

mod resources;

pub use resources::{PdfExtGState, PdfPattern, PdfResources};
use resources::{ResourceTable, quantize_alpha};

/// Hook allowing a PDF writer (such as `weavon-pdf`) to emit native embedded
/// font text operators for [`TextItem`] elements.
///
/// The returned operators run after the scene transform, the clip paths,
/// `item.transform`, and a local Y-flip at `(item.x, item.y)`. The baseline
/// anchor is `(0, 0)` in PDF coordinates.
pub trait PdfTextEmitter {
    /// Writes PDF text operators for `item` into `out`.
    ///
    /// Return `true` if handled, or `false` to fall back to the built-in vector
    /// stroke font.
    fn emit_text(&mut self, item: &TextItem, out: &mut String) -> bool;

    /// Writes PDF text operators for a multi-span inline [`TextChunk`] into `out`.
    ///
    /// The returned operators run after the scene transform, the clip paths,
    /// `chunk.transform`, and a local Y-flip at `(chunk.x, chunk.y)`. The baseline
    /// anchor is `(0, 0)` in PDF coordinates (Y grows upward, so a span's
    /// SVG Y-down `y_offset` becomes `-y_offset` in PDF coordinates).
    ///
    /// Return `true` if handled, or `false` to fall back to the built-in vector
    /// stroke font.
    fn emit_text_chunk(&mut self, _chunk: &TextChunk, _out: &mut String) -> bool {
        false
    }
}

/// Emits PDF content-stream vector operators for `scene` into `out`.
///
/// The emitted operators assume the caller has positioned the PDF current
/// transformation matrix so that `(0, 0)` is the bottom-left corner of the
/// target box and `scene.width × scene.height` are in PDF user units. The
/// operators name no resources, so translucency and patterns are not drawn.
///
/// # Errors
///
/// Returns a size limit error and leaves `out` unchanged if the stream is too large.
pub fn emit_pdf(
    scene: &Scene,
    out: &mut String,
    text_emitter: Option<&mut dyn PdfTextEmitter>,
) -> Result<(), VectorError> {
    emit_pdf_impl(scene, out, text_emitter, None, MAX_PDF_OPS_BYTES).map(|_| ())
}

/// Emits PDF operators and returns the resources that they name.
///
/// # Errors
///
/// Returns a size limit error and leaves `out` unchanged if the stream and
/// its pattern streams exceed `max_bytes` or the per-scene limit.
pub fn emit_pdf_with_resources(
    scene: &Scene,
    out: &mut String,
    text_emitter: Option<&mut dyn PdfTextEmitter>,
    max_bytes: usize,
) -> Result<PdfResources, VectorError> {
    emit_pdf_impl(
        scene,
        out,
        text_emitter,
        Some(ResourceTable::default()),
        max_bytes,
    )
}

/// Maximum content stream size of one PDF form.
pub const MAX_PDF_OPS_BYTES: usize = 8 * 1024 * 1024;

struct Content<'a, 't> {
    out: &'a mut String,
    end: usize,
    exceeded: bool,
    text: Option<&'t mut dyn PdfTextEmitter>,
    table: Option<ResourceTable>,
}

impl Content<'_, '_> {
    fn push_str(&mut self, text: &str) {
        let _ = self.write_str(text);
    }

    fn push(&mut self, c: char) {
        let _ = self.write_char(c);
    }
}

impl<'a, 't> Content<'a, 't> {
    fn new(
        out: &'a mut String,
        max_bytes: usize,
        text: Option<&'t mut dyn PdfTextEmitter>,
        table: Option<ResourceTable>,
    ) -> Self {
        Self {
            end: out.len().saturating_add(max_bytes),
            out,
            exceeded: false,
            text,
            table,
        }
    }
}

impl fmt::Write for Content<'_, '_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.exceeded || text.len() > self.end - self.out.len() {
            self.exceeded = true;
            return Err(fmt::Error);
        }
        self.out.push_str(text);
        Ok(())
    }
}

fn emit_pdf_impl(
    scene: &Scene,
    out: &mut String,
    text_emitter: Option<&mut dyn PdfTextEmitter>,
    table: Option<ResourceTable>,
    max_bytes: usize,
) -> Result<PdfResources, VectorError> {
    let start = out.len();
    let mut content = Content::new(out, max_bytes.min(MAX_PDF_OPS_BYTES), text_emitter, table);
    emit_scene(scene, &mut content);
    if content.exceeded {
        content.out.truncate_at(start);
        return Err(VectorError::LimitExceeded("max_pdf_ops_bytes"));
    }
    Ok(content.table.map(|t| t.resources).unwrap_or_default())
}

fn emit_scene(scene: &Scene, out: &mut Content<'_, '_>) {
    let h = if scene.height.is_finite() && scene.height > 0.0 {
        scene.height
    } else {
        0.0
    };
    let vb = scene.view_box_transform();
    if !vb.is_identity() && !is_valid_pdf_cm(vb) {
        return;
    }
    out.push_str("q\n");
    // Flip SVG Y-down space into PDF Y-up space.
    let flip = Transform([1.0, 0.0, 0.0, -1.0, 0.0, h]);
    write_cm(out, flip);
    if !vb.is_identity() {
        write_cm(out, vb);
    }
    emit_items(out, &scene.items, flip.multiply(vb));
    out.push_str("Q\n");
}

/// Emits `items`. `base` maps their user space to the default space of the
/// stream, as the pattern matrices need.
fn emit_items(out: &mut Content<'_, '_>, items: &[Item], base: Transform) {
    for item in items {
        if out.exceeded {
            break;
        }
        match item {
            Item::Path {
                segs,
                fill,
                stroke,
                transform,
                clip,
                opacity,
            } => {
                if *opacity <= 0.0 || segs.is_empty() {
                    continue;
                }
                emit_path_item(
                    out,
                    segs,
                    fill.as_ref(),
                    stroke.as_ref(),
                    *transform,
                    clip.as_deref(),
                    *opacity,
                    base,
                );
            }
            Item::Text(text) => emit_text_item(out, text, base),
            Item::TextChunk(chunk) => emit_text_chunk_item(out, chunk, base),
            Item::Image { .. } => {
                // Embedded raster images require PDF XObject resources outside the
                // content stream; callers handle image XObjects at the page level.
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a path uses separate fill, stroke, transform, and clip settings"
)]
fn emit_path_item(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    fill: Option<&Fill>,
    stroke: Option<&Stroke>,
    transform: Transform,
    clips: Option<&[ClipPath]>,
    opacity: f64,
    base: Transform,
) {
    if !transform.is_identity() && !is_valid_pdf_cm(transform) {
        return;
    }
    let visible_fill = fill.filter(|f| f.opacity * opacity > 0.0);
    let visible_stroke = stroke.filter(|s| s.width > 0.0 && s.opacity * opacity > 0.0);
    if visible_fill.is_none() && visible_stroke.is_none() {
        return;
    }

    out.push_str("q\n");
    emit_clips(out, clips);
    if !transform.is_identity() {
        write_cm(out, transform);
    }
    let ctm = base.multiply(transform);

    match (visible_fill, visible_stroke) {
        (Some(f), Some(s)) => match (&f.paint, &s.paint) {
            (Paint::Solid(fc), Paint::Solid(sc)) if fc.a > 0 && sc.a > 0 => {
                let fa = (f.opacity * opacity * (f64::from(fc.a) / 255.0)) as f32;
                let sa = (s.opacity * opacity * (f64::from(sc.a) / 255.0)) as f32;
                out.alpha(fa, sa);
                write_fill_rgb(out, *fc);
                write_stroke_rgb(out, *sc);
                write_stroke_state(out, s);
                write_path_ops(out, segs);
                out.push_str(match f.rule {
                    FillRule::NonZero => "B\n",
                    FillRule::EvenOdd => "B*\n",
                });
            }
            _ => {
                emit_fill_only(out, segs, f, opacity, ctm);
                emit_stroke_only(out, segs, s, opacity, ctm);
            }
        },
        (Some(f), None) => emit_fill_only(out, segs, f, opacity, ctm),
        (None, Some(s)) => emit_stroke_only(out, segs, s, opacity, ctm),
        (None, None) => {}
    }

    out.push_str("Q\n");
}

fn fill_op(rule: FillRule) -> &'static str {
    match rule {
        FillRule::NonZero => "f\n",
        FillRule::EvenOdd => "f*\n",
    }
}

fn emit_fill_only(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    fill: &Fill,
    item_opacity: f64,
    ctm: Transform,
) {
    let eff_opacity = (fill.opacity * item_opacity).clamp(0.0, 1.0);
    match &fill.paint {
        Paint::Solid(c) => {
            if c.a == 0 {
                return;
            }
            out.alpha((eff_opacity * (f64::from(c.a) / 255.0)) as f32, 1.0);
            write_fill_rgb(out, *c);
            write_path_ops(out, segs);
            out.push_str(fill_op(fill.rule));
        }
        Paint::LinearGradient(grad) => {
            emit_linear_gradient_fill(out, segs, fill.rule, grad, eff_opacity);
        }
        Paint::RadialGradient(grad) => {
            emit_radial_gradient_fill(out, segs, fill.rule, grad, eff_opacity);
        }
        Paint::Pattern(pattern) => {
            let Some(number) = out.pattern(pattern, ctm, path_bounds(segs)) else {
                return;
            };
            out.alpha(eff_opacity as f32, 1.0);
            let _ = writeln!(out, "/Pattern cs /P{number} scn");
            write_path_ops(out, segs);
            out.push_str(fill_op(fill.rule));
        }
    }
}

fn emit_stroke_only(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    stroke: &Stroke,
    item_opacity: f64,
    ctm: Transform,
) {
    let eff_opacity = (stroke.opacity * item_opacity).clamp(0.0, 1.0);
    if let Paint::Pattern(pattern) = &stroke.paint {
        let Some(number) = out.pattern(pattern, ctm, path_bounds(segs)) else {
            return;
        };
        out.alpha(1.0, eff_opacity as f32);
        let _ = writeln!(out, "/Pattern CS /P{number} SCN");
    } else {
        let color = stroke.paint.representative_color();
        if color.a == 0 {
            return;
        }
        out.alpha(1.0, (eff_opacity * (f64::from(color.a) / 255.0)) as f32);
        write_stroke_rgb(out, color);
    }
    write_stroke_state(out, stroke);
    write_path_ops(out, segs);
    out.push_str("S\n");
}

fn emit_clips(out: &mut Content<'_, '_>, clips: Option<&[ClipPath]>) {
    for clip in clips.unwrap_or_default() {
        if out.exceeded {
            break;
        }
        emit_clip(out, clip);
    }
}

/// Emits a compound path and clips to the union of its child paths.
fn emit_clip(out: &mut Content<'_, '_>, clip: &ClipPath) {
    let mut emitted_paths = 0usize;
    let mut all_even_odd = true;
    for (cpath, rule) in clip.paths.iter() {
        if cpath.is_empty() {
            continue;
        }
        if out.exceeded {
            break;
        }
        emitted_paths += 1;
        if *rule != FillRule::EvenOdd {
            all_even_odd = false;
        }
        write_transformed_path(out, cpath, clip.transform);
    }
    if emitted_paths > 0 {
        // Use even-odd only for a single child path; multiple overlapping even-odd
        // children would cancel in their intersection under `W*`, violating SVG union.
        out.push_str(if emitted_paths == 1 && all_even_odd {
            "W* n\n"
        } else {
            "W n\n"
        });
    }
}

/// Approximates a linear gradient fill using clipped perpendicular color bands.
fn emit_linear_gradient_fill(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    grad: &LinearGradient,
    fill_opacity: f64,
) {
    if grad.stops.is_empty() {
        return;
    }
    let Some([min_x, min_y, max_x, max_y]) = path_bounds(segs) else {
        return;
    };
    let obb = match grad.units {
        GradientUnits::ObjectBoundingBox => {
            Transform([max_x - min_x, 0.0, 0.0, max_y - min_y, min_x, min_y])
        }
        GradientUnits::UserSpaceOnUse => Transform::identity(),
    };
    let g_xform = obb.multiply(grad.transform);
    let dx = grad.x2 - grad.x1;
    let dy = grad.y2 - grad.y1;
    let len_sq = dx * dx + dy * dy;

    out.push_str("q\n");
    write_path_ops(out, segs);
    out.push_str(match rule {
        FillRule::NonZero => "W n\n",
        FillRule::EvenOdd => "W* n\n",
    });

    let solid_fallback = |out: &mut Content<'_, '_>| {
        let c = sample_gradient_stops(&grad.stops, 0.0, grad.spread);
        out.alpha((fill_opacity * (f64::from(c.a) / 255.0)) as f32, 1.0);
        write_fill_rgb(out, c);
        write_rect_fill(out, min_x, min_y, max_x - min_x, max_y - min_y);
        out.push_str("Q\n");
    };

    let inv = (len_sq.is_finite() && len_sq > 1e-18)
        .then(|| g_xform.inverse())
        .flatten();
    let Some(inv) = inv else {
        solid_fallback(out);
        return;
    };

    let len = len_sq.sqrt();
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;

    // Project bbox corners into gradient space onto the gradient axis and its perpendicular.
    let corners = [
        (min_x, min_y),
        (max_x, min_y),
        (max_x, max_y),
        (min_x, max_y),
    ];
    let mut t_min = f64::INFINITY;
    let mut t_max = f64::NEG_INFINITY;
    let mut s_min = f64::INFINITY;
    let mut s_max = f64::NEG_INFINITY;
    for &(cx, cy) in &corners {
        let (gx, gy) = inv.apply(cx, cy);
        let rx = gx - grad.x1;
        let ry = gy - grad.y1;
        let t = (rx * ux + ry * uy) / len;
        let s = rx * nx + ry * ny;
        t_min = t_min.min(t);
        t_max = t_max.max(t);
        s_min = s_min.min(s);
        s_max = s_max.max(s);
    }
    let t_span = t_max - t_min;
    let s_span = s_max - s_min;
    let pad = s_span.max(1.0) * 0.05;
    s_min -= pad;
    s_max += pad;
    if !t_min.is_finite()
        || !t_max.is_finite()
        || !t_span.is_finite()
        || !s_min.is_finite()
        || !s_max.is_finite()
        || !s_span.is_finite()
    {
        solid_fallback(out);
        return;
    }

    const BANDS: usize = 32;
    let span = t_span.max(1e-6);
    let mut cur_alpha = 10_000_u16;
    for i in 0..BANDS {
        let t0 = t_min + span * (i as f64 / BANDS as f64);
        let t1 = t_min + span * ((i + 1) as f64 / BANDS as f64) + span * 0.005;
        let tm = 0.5 * (t0 + t1);
        let c = sample_gradient_stops(&grad.stops, tm, grad.spread);
        let q = quantize_alpha((fill_opacity * (f64::from(c.a) / 255.0)) as f32);
        if q != cur_alpha {
            out.quantized_alpha(q, 10_000);
            cur_alpha = q;
        }
        write_fill_rgb(out, c);

        let ax = grad.x1 + ux * (t0 * len);
        let ay = grad.y1 + uy * (t0 * len);
        let bx = grad.x1 + ux * (t1 * len);
        let by = grad.y1 + uy * (t1 * len);

        let (x0, y0) = g_xform.apply(ax + nx * s_min, ay + ny * s_min);
        let (x1, y1) = g_xform.apply(bx + nx * s_min, by + ny * s_min);
        let (x2, y2) = g_xform.apply(bx + nx * s_max, by + ny * s_max);
        let (x3, y3) = g_xform.apply(ax + nx * s_max, ay + ny * s_max);

        write_pt(out, x0, y0);
        out.push_str(" m ");
        write_pt(out, x1, y1);
        out.push_str(" l ");
        write_pt(out, x2, y2);
        out.push_str(" l ");
        write_pt(out, x3, y3);
        out.push_str(" l h f\n");
    }
    out.push_str("Q\n");
}

/// Approximates a radial gradient fill using clipped concentric ellipses.
fn emit_radial_gradient_fill(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    grad: &RadialGradient,
    fill_opacity: f64,
) {
    if grad.stops.is_empty() {
        return;
    }
    let Some([min_x, min_y, max_x, max_y]) = path_bounds(segs) else {
        return;
    };
    let obb = match grad.units {
        GradientUnits::ObjectBoundingBox => {
            Transform([max_x - min_x, 0.0, 0.0, max_y - min_y, min_x, min_y])
        }
        GradientUnits::UserSpaceOnUse => Transform::identity(),
    };
    let g_xform = obb.multiply(grad.transform);

    out.push_str("q\n");
    write_path_ops(out, segs);
    out.push_str(match rule {
        FillRule::NonZero => "W n\n",
        FillRule::EvenOdd => "W* n\n",
    });

    // Base fill with outermost stop color.
    let outer = sample_gradient_stops(&grad.stops, 1.0, grad.spread);
    let mut cur_alpha = quantize_alpha((fill_opacity * (f64::from(outer.a) / 255.0)) as f32);
    if cur_alpha != 10_000 {
        out.quantized_alpha(cur_alpha, 10_000);
    }
    write_fill_rgb(out, outer);
    write_rect_fill(out, min_x, min_y, max_x - min_x, max_y - min_y);

    if grad.r > 1e-9 && (g_xform.is_identity() || is_valid_pdf_cm(g_xform)) {
        if !g_xform.is_identity() {
            write_cm(out, g_xform);
        }
        const RINGS: usize = 24;
        for i in (0..RINGS).rev() {
            let t = (i as f64 + 0.5) / (RINGS as f64);
            let r = grad.r * ((i + 1) as f64 / RINGS as f64);
            let cx = grad.fx + (grad.cx - grad.fx) * t;
            let cy = grad.fy + (grad.cy - grad.fy) * t;
            let c = sample_gradient_stops(&grad.stops, t, grad.spread);
            let q = quantize_alpha((fill_opacity * (f64::from(c.a) / 255.0)) as f32);
            if q != cur_alpha {
                out.quantized_alpha(q, 10_000);
                cur_alpha = q;
            }
            write_fill_rgb(out, c);
            write_circle_fill(out, cx, cy, r);
        }
    }
    out.push_str("Q\n");
}

fn emit_text_item(out: &mut Content<'_, '_>, item: &TextItem, base: Transform) {
    if item.text.is_empty() || (!item.transform.is_identity() && !is_valid_pdf_cm(item.transform)) {
        return;
    }
    let mut ops = String::new();
    if out
        .text
        .as_deref_mut()
        .is_some_and(|emitter| emitter.emit_text(item, &mut ops))
    {
        if ops.is_empty() {
            return;
        }
        out.push_str("q\n");
        emit_clips(out, item.clip.as_deref());
        let fill = item
            .fill
            .as_ref()
            .map_or(1.0, |f| paint_alpha(&f.paint, f.opacity));
        let stroke = item
            .stroke
            .as_ref()
            .map_or(1.0, |s| paint_alpha(&s.paint, s.opacity));
        out.alpha(fill, stroke);
        if !item.transform.is_identity() {
            write_cm(out, item.transform);
        }
        write_cm(out, Transform([1.0, 0.0, 0.0, -1.0, item.x, item.y]));
        out.push_str(&ops);
        out.push_str("Q\n");
        return;
    }

    // Vector stroke fallback when no external PDF font emitter handles the text.
    let (segs, stroke_w) = fallback_text_paths(item);
    if segs.is_empty() {
        return;
    }
    let (paint, opacity) = item
        .fill
        .as_ref()
        .map(|f| (&f.paint, f.opacity))
        .or_else(|| item.stroke.as_ref().map(|s| (&s.paint, s.opacity)))
        .unwrap_or((&Paint::Solid(Color::BLACK), 1.0));
    let stroke = Stroke {
        paint: Paint::Solid(paint.representative_color()),
        width: stroke_w,
        cap: LineCap::Round,
        join: LineJoin::Round,
        ..Stroke::default()
    };
    emit_path_item(
        out,
        &segs,
        None,
        Some(&stroke),
        item.transform,
        item.clip.as_deref(),
        opacity,
        base,
    );
}

fn emit_text_chunk_item(out: &mut Content<'_, '_>, chunk: &TextChunk, base: Transform) {
    if chunk.spans.is_empty()
        || (!chunk.transform.is_identity() && !is_valid_pdf_cm(chunk.transform))
    {
        return;
    }
    let mut ops = String::new();
    if out
        .text
        .as_deref_mut()
        .is_some_and(|emitter| emitter.emit_text_chunk(chunk, &mut ops))
    {
        if ops.is_empty() {
            return;
        }
        out.push_str("q\n");
        emit_clips(out, chunk.clip.as_deref());
        let first_fill = chunk
            .spans
            .iter()
            .find_map(|s| s.fill.as_ref())
            .map_or(1.0, |f| paint_alpha(&f.paint, f.opacity));
        let first_stroke = chunk
            .spans
            .iter()
            .find_map(|s| s.stroke.as_ref())
            .map_or(1.0, |s| paint_alpha(&s.paint, s.opacity));
        out.alpha(first_fill, first_stroke);
        if !chunk.transform.is_identity() {
            write_cm(out, chunk.transform);
        }
        write_cm(out, Transform([1.0, 0.0, 0.0, -1.0, chunk.x, chunk.y]));
        out.push_str(&ops);
        out.push_str("Q\n");
        return;
    }

    // Vector stroke fallback for multi-span chunks.
    let mut total_adv = 0.0;
    let mut advances = Vec::with_capacity(chunk.spans.len());
    for span in &chunk.spans {
        let adv = fallback_text_advance(&span.text, span.font_size);
        total_adv += span.dx + adv;
        advances.push(adv);
    }
    let mut pen_x = match chunk.anchor {
        TextAnchor::Start => chunk.x,
        TextAnchor::Middle => chunk.x - total_adv * 0.5,
        TextAnchor::End => chunk.x - total_adv,
    };
    for (span, adv) in chunk.spans.iter().zip(advances) {
        pen_x += span.dx;
        let (segs, stroke_w) = fallback_run_paths(
            &span.text,
            pen_x,
            chunk.y + span.y_offset,
            span.font_size,
            span.bold,
            span.italic,
        );
        pen_x += adv;
        if segs.is_empty() {
            continue;
        }
        let (paint, opacity) = span
            .fill
            .as_ref()
            .map(|f| (&f.paint, f.opacity))
            .or_else(|| span.stroke.as_ref().map(|s| (&s.paint, s.opacity)))
            .unwrap_or((&Paint::Solid(Color::BLACK), 1.0));
        let stroke = Stroke {
            paint: Paint::Solid(paint.representative_color()),
            width: stroke_w,
            cap: LineCap::Round,
            join: LineJoin::Round,
            ..Stroke::default()
        };
        emit_path_item(
            out,
            &segs,
            None,
            Some(&stroke),
            chunk.transform,
            chunk.clip.as_deref(),
            opacity,
            base,
        );
    }
}

fn paint_alpha(paint: &Paint, opacity: f64) -> f32 {
    (opacity * f64::from(paint.representative_color().a) / 255.0) as f32
}

fn write_path_ops(out: &mut Content<'_, '_>, segs: &[PathSeg]) {
    write_transformed_path(out, segs, Transform::identity());
}

fn write_transformed_path(out: &mut Content<'_, '_>, segs: &[PathSeg], transform: Transform) {
    let point = |x, y| {
        if transform.is_identity() {
            (x, y)
        } else {
            transform.apply(x, y)
        }
    };
    let mut cur = (0.0_f64, 0.0_f64);
    let mut start = (0.0_f64, 0.0_f64);
    for &seg in segs {
        if out.exceeded {
            break;
        }
        match seg {
            PathSeg::MoveTo(x, y) => {
                let (x, y) = point(x, y);
                write_pt(out, x, y);
                out.push_str(" m\n");
                cur = (x, y);
                start = (x, y);
            }
            PathSeg::LineTo(x, y) => {
                let (x, y) = point(x, y);
                write_pt(out, x, y);
                out.push_str(" l\n");
                cur = (x, y);
            }
            PathSeg::QuadTo(qx, qy, x, y) => {
                let (qx, qy) = point(qx, qy);
                let (x, y) = point(x, y);
                // Exact degree elevation from quadratic to cubic Bézier.
                let c1x = cur.0 + (2.0 / 3.0) * (qx - cur.0);
                let c1y = cur.1 + (2.0 / 3.0) * (qy - cur.1);
                let c2x = x + (2.0 / 3.0) * (qx - x);
                let c2y = y + (2.0 / 3.0) * (qy - y);
                write_pt(out, c1x, c1y);
                out.push(' ');
                write_pt(out, c2x, c2y);
                out.push(' ');
                write_pt(out, x, y);
                out.push_str(" c\n");
                cur = (x, y);
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                let (x1, y1) = point(x1, y1);
                let (x2, y2) = point(x2, y2);
                let (x, y) = point(x, y);
                write_pt(out, x1, y1);
                out.push(' ');
                write_pt(out, x2, y2);
                out.push(' ');
                write_pt(out, x, y);
                out.push_str(" c\n");
                cur = (x, y);
            }
            PathSeg::Close => {
                out.push_str("h\n");
                cur = start;
            }
        }
    }
}

fn write_stroke_state(out: &mut Content<'_, '_>, stroke: &Stroke) {
    write_num(out, stroke.width);
    out.push_str(" w\n");
    let cap = match stroke.cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    };
    let join = match stroke.join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    };
    let _ = writeln!(out, "{cap} J\n{join} j");
    write_num(out, stroke.miter_limit.max(1.0));
    out.push_str(" M\n");
    if stroke.dash_array.is_empty() {
        out.push_str("[] 0 d\n");
    } else {
        out.push('[');
        for (i, &d) in stroke.dash_array.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            write_num(out, d.max(0.0));
        }
        out.push_str("] ");
        write_num(out, stroke.dash_offset);
        out.push_str(" d\n");
    }
}

fn write_fill_rgb(out: &mut Content<'_, '_>, c: Color) {
    write_num(out, f64::from(c.r) / 255.0);
    out.push(' ');
    write_num(out, f64::from(c.g) / 255.0);
    out.push(' ');
    write_num(out, f64::from(c.b) / 255.0);
    out.push_str(" rg\n");
}

fn write_stroke_rgb(out: &mut Content<'_, '_>, c: Color) {
    write_num(out, f64::from(c.r) / 255.0);
    out.push(' ');
    write_num(out, f64::from(c.g) / 255.0);
    out.push(' ');
    write_num(out, f64::from(c.b) / 255.0);
    out.push_str(" RG\n");
}

fn write_cm(out: &mut Content<'_, '_>, t: Transform) {
    write_matrix(out, t);
    out.push_str(" cm\n");
}

fn write_matrix(out: &mut Content<'_, '_>, t: Transform) {
    for (i, &v) in t.0.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        write_num(out, v);
    }
}

fn write_rect_fill(out: &mut Content<'_, '_>, x: f64, y: f64, w: f64, h: f64) {
    write_pt(out, x, y);
    out.push(' ');
    write_pt(out, w, h);
    out.push_str(" re f\n");
}

fn write_circle_fill(out: &mut Content<'_, '_>, cx: f64, cy: f64, r: f64) {
    let k = r * KAPPA;
    let segs = [
        PathSeg::MoveTo(cx + r, cy),
        PathSeg::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        PathSeg::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        PathSeg::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        PathSeg::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        PathSeg::Close,
    ];
    write_path_ops(out, &segs);
    out.push_str("f\n");
}

fn write_pt(out: &mut Content<'_, '_>, x: f64, y: f64) {
    write_num(out, x);
    out.push(' ');
    write_num(out, y);
}

/// Maximum magnitude emitted for any single PDF number so `v * 10_000.0` stays
/// well within exact `f64` integer precision and PDF viewer real limits.
const MAX_PDF_NUM: f64 = 1.0e9;
const PDF_SCALE: u64 = 10_000;

fn scaled_pdf_num(v: f64) -> i64 {
    (v.clamp(-MAX_PDF_NUM, MAX_PDF_NUM) * PDF_SCALE as f64).round() as i64
}

/// Returns `true` if `t` is finite and non-singular both before and after
/// 4-decimal PDF number rounding (so `write_cm` never writes `0 0 0 0 0 0 cm`).
fn is_valid_pdf_cm(t: Transform) -> bool {
    if !t.is_finite() {
        return false;
    }
    let [a, b, c, d, _, _] = t.0;
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() <= 1e-12 {
        return false;
    }
    let [ra, rb, rc, rd] = [a, b, c, d].map(|v| scaled_pdf_num(v) as f64 / PDF_SCALE as f64);
    let rdet = ra * rd - rb * rc;
    rdet.is_finite() && rdet.abs() > 1e-12
}

fn write_num(out: &mut Content<'_, '_>, v: f64) {
    let scaled = if v.is_finite() { scaled_pdf_num(v) } else { 0 };
    if scaled < 0 {
        out.push('-');
    }
    let magnitude = scaled.unsigned_abs();
    let _ = write!(out, "{}", magnitude / PDF_SCALE);
    let mut fraction = magnitude % PDF_SCALE;
    if fraction != 0 {
        out.push('.');
        let mut divisor = PDF_SCALE / 10;
        while fraction != 0 {
            out.push(char::from(b'0' + (fraction / divisor) as u8));
            fraction %= divisor;
            divisor /= 10;
        }
    }
}
