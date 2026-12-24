//! Pure-Rust PDF content-stream vector operator emitter.
//!
//! Converts a [`Scene`] (in SVG Y-down coordinates) into PDF 1.4+ graphics
//! operators inside an isolated `q ... Q` block spanning `[0..scene.width,
//! 0..scene.height]` in standard Y-up PDF user space.

use std::fmt::Write as _;
use weavon_ast::slicing::EditExt as _;

use crate::VectorError;

use crate::raster::GlyphOutliner;
use crate::scene::{
    ClipPath, Color, Fill, FillRule, GradientStop, GradientUnits, Item, LineCap, LineJoin,
    LinearGradient, Paint, PathSeg, RadialGradient, Scene, SpreadMethod, Stroke, TextChunk,
    TextItem, Transform, sample_gradient_stops,
};
use crate::stroke_font::{fallback_run_paths, fallback_text_advance, fallback_text_paths};
use crate::svg_path::{ellipse_path, obb_transform, path_bounds, transform_seg};

mod effects;
mod resources;
mod shading;

pub use resources::{
    PdfDirectResource, PdfExtGState, PdfPattern, PdfResources, PdfSoftMask, PdfXObject,
    PdfXObjectData,
};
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

    /// Returns the outlines of the same fonts. A filter result is an image,
    /// and this outliner draws its text.
    fn outliner(&self) -> Option<&dyn GlyphOutliner> {
        None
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

/// Emits PDF operators like [`emit_pdf_with_resources`], and draws each
/// gradient as a shading, and masks, filters and images as XObjects.
///
/// The caller must write each list of [`PdfResources`] and clip the operators
/// to the box of the scene, because a filter result has only the pixels in the
/// box. Get the scene from
/// [`parse_svg_with_effects`](crate::parse_svg_with_effects).
///
/// # Errors
///
/// Returns a size limit error and leaves `out` unchanged if the streams exceed
/// `max_bytes` or the per-scene limit, if the images need too much memory, or
/// if `keep_going` returns `false`.
pub fn emit_pdf_with_effects<'a>(
    scene: &Scene,
    out: &mut String,
    text_emitter: Option<&'a mut dyn PdfTextEmitter>,
    max_bytes: usize,
    keep_going: &'a dyn Fn() -> bool,
) -> Result<PdfResources, VectorError> {
    emit_pdf_impl(
        scene,
        out,
        text_emitter,
        Some(ResourceTable::with_effects(scene, keep_going)),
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
    table: Option<ResourceTable<'t>>,
}

impl<'a, 't> Content<'a, 't> {
    fn new(
        out: &'a mut String,
        max_bytes: usize,
        text: Option<&'t mut dyn PdfTextEmitter>,
        table: Option<ResourceTable<'t>>,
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

impl Content<'_, '_> {
    fn push_str(&mut self, text: &str) {
        self.exceeded |= text.len() > self.end - self.out.len();
        if !self.exceeded {
            self.out.push_str(text);
        }
    }

    /// Writes `op`, which names the resource with this prefix and number.
    fn use_resource(&mut self, prefix: &str, number: usize, op: &str) {
        self.push_str(prefix);
        write_nums(self, &[number as f64], op);
    }
}

fn emit_pdf_impl<'t>(
    scene: &Scene,
    out: &mut String,
    text_emitter: Option<&'t mut dyn PdfTextEmitter>,
    table: Option<ResourceTable<'t>>,
    max_bytes: usize,
) -> Result<PdfResources, VectorError> {
    let start = out.len();
    let mut content = Content::new(out, max_bytes.min(MAX_PDF_OPS_BYTES), text_emitter, table);
    emit_scene(scene, &mut content);
    if content.exceeded {
        let limit = if content.is_stopped() {
            "deadline"
        } else {
            "max_pdf_ops_bytes"
        };
        content.out.truncate_at(start);
        return Err(VectorError::LimitExceeded(limit));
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
    if !is_valid_pdf_cm(vb) {
        return;
    }
    out.push_str("q\n");
    // Flip SVG Y-down space into PDF Y-up space.
    let flip = Transform([1.0, 0.0, 0.0, -1.0, 0.0, h]);
    write_cm(out, flip);
    write_cm(out, vb);
    emit_items(out, &scene.items, flip.multiply(vb));
    out.push_str("Q\n");
}

/// Emits `items`. `base` maps their user space to the default space of the
/// stream, as the pattern matrices need.
fn emit_items(out: &mut Content<'_, '_>, items: &[Item], base: Transform) {
    for item in items {
        out.exceeded |= out.is_stopped();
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
            Item::Image { .. } => effects::emit_image(out, item),
            Item::Group(group) => effects::emit_group(out, group, base),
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
    if !is_valid_pdf_cm(transform) {
        return;
    }
    let visible_fill = fill.filter(|f| f.opacity * opacity > 0.0);
    let visible_stroke = stroke.filter(|s| s.width > 0.0 && s.opacity * opacity > 0.0);
    if visible_fill.is_none() && visible_stroke.is_none() {
        return;
    }

    out.push_str("q\n");
    emit_clips(out, clips);
    write_cm(out, transform);
    let ctm = base.multiply(transform);

    if let (Some(f), Some(s)) = (visible_fill, visible_stroke)
        && let (&Paint::Solid(fc), &Paint::Solid(sc)) = (&f.paint, &s.paint)
        && fc.a > 0
        && sc.a > 0
    {
        let fa = (f.opacity * opacity * (f64::from(fc.a) / 255.0)) as f32;
        let sa = (s.opacity * opacity * (f64::from(sc.a) / 255.0)) as f32;
        out.alpha(fa, sa);
        write_rgb(out, fc, " rg\n");
        write_rgb(out, sc, " RG\n");
        write_stroke_state(out, s);
        write_path_ops(out, segs);
        out.push_str(match f.rule {
            FillRule::NonZero => "B\n",
            FillRule::EvenOdd => "B*\n",
        });
    } else {
        if let Some(f) = visible_fill {
            emit_fill_only(out, segs, f, opacity, ctm);
        }
        if let Some(s) = visible_stroke {
            emit_stroke_only(out, segs, s, opacity, ctm);
        }
    }

    out.push_str("Q\n");
}

fn fill_op(rule: FillRule) -> &'static str {
    match rule {
        FillRule::NonZero => "f\n",
        FillRule::EvenOdd => "f*\n",
    }
}

fn clip_op(rule: FillRule) -> &'static str {
    match rule {
        FillRule::NonZero => "W n\n",
        FillRule::EvenOdd => "W* n\n",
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
            write_rgb(out, *c, " rg\n");
            write_path_ops(out, segs);
            out.push_str(fill_op(fill.rule));
        }
        paint if shading::emit_fill(out, segs, fill.rule, paint, eff_opacity) => {}
        Paint::LinearGradient(grad) => {
            emit_linear_gradient_fill(out, segs, fill.rule, grad, eff_opacity);
        }
        Paint::RadialGradient(grad) => {
            emit_radial_gradient_fill(out, segs, fill.rule, grad, eff_opacity);
        }
        Paint::Pattern(pattern) => {
            let Some(number) = out.pattern(pattern, ctm, segs) else {
                return;
            };
            out.alpha(eff_opacity as f32, 1.0);
            out.use_resource("/Pattern cs /P", number, " scn\n");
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
        let Some(number) = out.pattern(pattern, ctm, segs) else {
            return;
        };
        out.alpha(1.0, eff_opacity as f32);
        out.use_resource("/Pattern CS /P", number, " SCN\n");
    } else if !shading::select_stroke(out, segs, stroke, eff_opacity, ctm) {
        let color = stroke.paint.representative_color();
        if color.a == 0 {
            return;
        }
        out.alpha(1.0, (eff_opacity * (f64::from(color.a) / 255.0)) as f32);
        write_rgb(out, color, " RG\n");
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
        out.push_str(clip_op(if emitted_paths == 1 && all_even_odd {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        }));
    }
}

/// Clips to `segs` inside a new `q` block for a gradient fill. Returns the
/// bounds of `segs` and the transform from gradient space to user space.
fn begin_gradient(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    units: GradientUnits,
    transform: Transform,
) -> Option<([f64; 4], Transform)> {
    let bounds = path_bounds(segs)?;
    out.push_str("q\n");
    write_path_ops(out, segs);
    out.push_str(clip_op(rule));
    Some((
        bounds,
        obb_transform(units, Some(bounds)).multiply(transform),
    ))
}

/// The colors of a gradient fill, and the fill alpha that the stream has now.
struct GradientInk<'g> {
    stops: &'g [GradientStop],
    spread: SpreadMethod,
    opacity: f64,
    alpha: u16,
}

impl GradientInk<'_> {
    /// Selects the color of the gradient at `t` for the next fill.
    fn select(&mut self, out: &mut Content<'_, '_>, t: f64) {
        let c = sample_gradient_stops(self.stops, t, self.spread);
        let alpha = quantize_alpha((self.opacity * (f64::from(c.a) / 255.0)) as f32);
        if alpha != self.alpha {
            out.quantized_alpha(alpha, 10_000);
            self.alpha = alpha;
        }
        write_rgb(out, c, " rg\n");
    }
}

/// Approximates a linear gradient fill using clipped perpendicular color bands.
fn emit_linear_gradient_fill(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    grad: &LinearGradient,
    opacity: f64,
) {
    if grad.stops.is_empty() {
        return;
    }
    let Some((bounds, g_xform)) = begin_gradient(out, segs, rule, grad.units, grad.transform)
    else {
        return;
    };
    let mut ink = GradientInk {
        stops: &grad.stops,
        spread: grad.spread,
        opacity,
        alpha: 10_000,
    };
    if emit_gradient_bands(out, grad, bounds, g_xform, &mut ink).is_none() {
        ink.select(out, 0.0);
        write_bounds_fill(out, bounds);
    }
    out.push_str("Q\n");
}

/// Returns `None` and draws nothing when the gradient has no usable axis.
fn emit_gradient_bands(
    out: &mut Content<'_, '_>,
    grad: &LinearGradient,
    [min_x, min_y, max_x, max_y]: [f64; 4],
    g_xform: Transform,
    ink: &mut GradientInk<'_>,
) -> Option<()> {
    let dx = grad.x2 - grad.x1;
    let dy = grad.y2 - grad.y1;
    let len_sq = dx * dx + dy * dy;
    if !len_sq.is_finite() || len_sq <= 1e-18 {
        return None;
    }
    let inv = g_xform.inverse()?;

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
    let pad = (s_max - s_min).max(1.0) * 0.05;
    s_min -= pad;
    s_max += pad;
    if ![t_min, t_max, t_span, s_min, s_max]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }

    const BANDS: usize = 32;
    let span = t_span.max(1e-6);
    for i in 0..BANDS {
        let t0 = t_min + span * (i as f64 / BANDS as f64);
        let t1 = t_min + span * ((i + 1) as f64 / BANDS as f64) + span * 0.005;
        ink.select(out, 0.5 * (t0 + t1));
        for (t, s, op) in [
            (t0, s_min, " m "),
            (t1, s_min, " l "),
            (t1, s_max, " l "),
            (t0, s_max, " l h f\n"),
        ] {
            let ax = grad.x1 + ux * (t * len);
            let ay = grad.y1 + uy * (t * len);
            let (x, y) = g_xform.apply(ax + nx * s, ay + ny * s);
            write_nums(out, &[x, y], op);
        }
    }
    Some(())
}

/// Approximates a radial gradient fill using clipped concentric ellipses.
fn emit_radial_gradient_fill(
    out: &mut Content<'_, '_>,
    segs: &[PathSeg],
    rule: FillRule,
    grad: &RadialGradient,
    opacity: f64,
) {
    if grad.stops.is_empty() {
        return;
    }
    let Some((bounds, g_xform)) = begin_gradient(out, segs, rule, grad.units, grad.transform)
    else {
        return;
    };
    let mut ink = GradientInk {
        stops: &grad.stops,
        spread: grad.spread,
        opacity,
        alpha: 10_000,
    };
    // Base fill with outermost stop color.
    ink.select(out, 1.0);
    write_bounds_fill(out, bounds);

    if grad.r > 1e-9 && is_valid_pdf_cm(g_xform) {
        write_cm(out, g_xform);
        const RINGS: usize = 24;
        for i in (0..RINGS).rev() {
            let t = (i as f64 + 0.5) / (RINGS as f64);
            let r = grad.r * ((i + 1) as f64 / RINGS as f64);
            let cx = grad.fx + (grad.cx - grad.fx) * t;
            let cy = grad.fy + (grad.cy - grad.fy) * t;
            ink.select(out, t);
            write_path_ops(out, &ellipse_path(cx, cy, r, r));
            out.push_str("f\n");
        }
    }
    out.push_str("Q\n");
}

fn emit_text_item(out: &mut Content<'_, '_>, item: &TextItem, base: Transform) {
    if item.text.is_empty() || !is_valid_pdf_cm(item.transform) {
        return;
    }
    let run = TextRun {
        fill: item.fill.as_ref(),
        stroke: item.stroke.as_ref(),
        transform: item.transform,
        clip: item.clip.as_deref(),
    };
    let mut ops = String::new();
    if out
        .text
        .as_deref_mut()
        .is_some_and(|emitter| emitter.emit_text(item, &mut ops))
    {
        run.emit_native(out, &ops, item.x, item.y);
    } else {
        run.emit_fallback(out, fallback_text_paths(item), base);
    }
}

fn emit_text_chunk_item(out: &mut Content<'_, '_>, chunk: &TextChunk, base: Transform) {
    if chunk.spans.is_empty() || !is_valid_pdf_cm(chunk.transform) {
        return;
    }
    let run = TextRun {
        fill: chunk.spans.iter().find_map(|s| s.fill.as_ref()),
        stroke: chunk.spans.iter().find_map(|s| s.stroke.as_ref()),
        transform: chunk.transform,
        clip: chunk.clip.as_deref(),
    };
    let mut ops = String::new();
    if out
        .text
        .as_deref_mut()
        .is_some_and(|emitter| emitter.emit_text_chunk(chunk, &mut ops))
    {
        run.emit_native(out, &ops, chunk.x, chunk.y);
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
    let mut pen_x = chunk.anchor.start_x(chunk.x, total_adv);
    for (span, adv) in chunk.spans.iter().zip(advances) {
        pen_x += span.dx;
        let paths = fallback_run_paths(
            &span.text,
            pen_x,
            chunk.y + span.y_offset,
            span.font_size,
            span.bold,
            span.italic,
        );
        pen_x += adv;
        TextRun {
            fill: span.fill.as_ref(),
            stroke: span.stroke.as_ref(),
            ..run
        }
        .emit_fallback(out, paths, base);
    }
}

/// The paint, transform, and clip paths of one text run.
struct TextRun<'a> {
    fill: Option<&'a Fill>,
    stroke: Option<&'a Stroke>,
    transform: Transform,
    clip: Option<&'a [ClipPath]>,
}

impl TextRun<'_> {
    /// Emits `ops`, which a [`PdfTextEmitter`] wrote for a baseline at `(x, y)`.
    fn emit_native(&self, out: &mut Content<'_, '_>, ops: &str, x: f64, y: f64) {
        if ops.is_empty() {
            return;
        }
        out.push_str("q\n");
        emit_clips(out, self.clip);
        out.alpha(
            self.fill.map_or(1.0, |f| paint_alpha(&f.paint, f.opacity)),
            self.stroke
                .map_or(1.0, |s| paint_alpha(&s.paint, s.opacity)),
        );
        write_cm(out, self.transform);
        write_cm(out, Transform([1.0, 0.0, 0.0, -1.0, x, y]));
        out.push_str(ops);
        out.push_str("Q\n");
    }

    /// Emits `segs` of the vector stroke font, for text without a font emitter.
    fn emit_fallback(
        &self,
        out: &mut Content<'_, '_>,
        (segs, width): (Vec<PathSeg>, f64),
        base: Transform,
    ) {
        if segs.is_empty() {
            return;
        }
        let (paint, opacity) = match (self.fill, self.stroke) {
            (Some(f), _) => (&f.paint, f.opacity),
            (None, Some(s)) => (&s.paint, s.opacity),
            (None, None) => (&Paint::Solid(Color::BLACK), 1.0),
        };
        let stroke = Stroke {
            paint: Paint::Solid(paint.representative_color()),
            width,
            cap: LineCap::Round,
            join: LineJoin::Round,
            ..Stroke::default()
        };
        emit_path_item(
            out,
            &segs,
            None,
            Some(&stroke),
            self.transform,
            self.clip,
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
    let mut cur = (0.0_f64, 0.0_f64);
    let mut start = (0.0_f64, 0.0_f64);
    for seg in segs {
        if out.exceeded {
            break;
        }
        let seg = if transform.is_identity() {
            *seg
        } else {
            transform_seg(*seg, transform)
        };
        match seg {
            PathSeg::MoveTo(x, y) => {
                write_nums(out, &[x, y], " m\n");
                cur = (x, y);
                start = (x, y);
            }
            PathSeg::LineTo(x, y) => {
                write_nums(out, &[x, y], " l\n");
                cur = (x, y);
            }
            PathSeg::QuadTo(qx, qy, x, y) => {
                // Exact degree elevation from quadratic to cubic Bézier.
                let c1x = cur.0 + (2.0 / 3.0) * (qx - cur.0);
                let c1y = cur.1 + (2.0 / 3.0) * (qy - cur.1);
                let c2x = x + (2.0 / 3.0) * (qx - x);
                let c2y = y + (2.0 / 3.0) * (qy - y);
                write_nums(out, &[c1x, c1y, c2x, c2y, x, y], " c\n");
                cur = (x, y);
            }
            PathSeg::CubicTo(x1, y1, x2, y2, x, y) => {
                write_nums(out, &[x1, y1, x2, y2, x, y], " c\n");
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
    let cap = match stroke.cap {
        LineCap::Butt => 0.0,
        LineCap::Round => 1.0,
        LineCap::Square => 2.0,
    };
    let join = match stroke.join {
        LineJoin::Miter => 0.0,
        LineJoin::Round => 1.0,
        LineJoin::Bevel => 2.0,
    };
    write_nums(out, &[stroke.width], " w\n");
    write_nums(out, &[cap], " J\n");
    write_nums(out, &[join], " j\n");
    write_nums(out, &[stroke.miter_limit.max(1.0)], " M\n[");
    if stroke.dash_array.is_empty() {
        out.push_str("] 0 d\n");
    } else {
        let dashes: Vec<f64> = stroke.dash_array.iter().map(|d| d.max(0.0)).collect();
        write_nums(out, &dashes, "] ");
        write_nums(out, &[stroke.dash_offset], " d\n");
    }
}

fn write_rgb(out: &mut Content<'_, '_>, c: Color, op: &str) {
    write_nums(out, &[c.r, c.g, c.b].map(|v| f64::from(v) / 255.0), op);
}

/// Changes the coordinate system by `t`. The identity needs no operator.
fn write_cm(out: &mut Content<'_, '_>, t: Transform) {
    if !t.is_identity() {
        write_nums(out, &t.0, " cm\n");
    }
}

fn write_bounds_fill(out: &mut Content<'_, '_>, [x0, y0, x1, y1]: [f64; 4]) {
    write_nums(out, &[x0, y0, x1 - x0, y1 - y0], " re f\n");
}

/// Writes `nums` with a space between them, then `op`. Writes nothing when
/// the operator does not fit in the stream.
fn write_nums(out: &mut Content<'_, '_>, nums: &[f64], op: &str) {
    if out.exceeded {
        return;
    }
    let start = out.out.len();
    push_nums(out.out, nums);
    out.out.push_str(op);
    if out.out.len() > out.end {
        out.out.truncate_at(start);
        out.exceeded = true;
    }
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

fn push_num(out: &mut String, v: f64) {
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

/// Writes `[1 2 3]`.
fn push_array(out: &mut String, nums: &[f64]) {
    out.push('[');
    push_nums(out, nums);
    out.push(']');
}

/// Writes `nums` with a space between them.
fn push_nums(out: &mut String, nums: &[f64]) {
    for (i, &v) in nums.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_num(out, v);
    }
}
