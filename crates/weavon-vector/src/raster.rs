//! Pure-Rust analytic signed-area anti-aliased 2D rasterizer.
//!
//! Renders a [`Scene`] into an 8-bit straight RGBA pixel buffer ([`Rgba8`])
//! supporting `NonZero` and `EvenOdd` fill rules, solid colors, linear and
//! radial gradients, clip paths, Porter-Duff `source-over` alpha blending,
//! dashed/capped/joined strokes, and pluggable [`GlyphOutliner`] text rendering
//! with a built-in ASCII vector stroke fallback.

use crate::scene::{
    ClipPath, Color, FillRule, Item, LineCap, LineJoin, Paint, PathSeg, Scene, Stroke, TextAnchor,
    TextChunk, TextItem, Transform,
};
use crate::stroke_font::{fallback_text_advance, fallback_text_paths};
use crate::svg_path::path_bounds;
use crate::{SvgLimits, VectorError};

mod dash;
mod fill;
mod flatten;
mod stroke;

use fill::{PaintSampler, blit_image, rasterize_fill, rasterize_single_clip};
use flatten::{flatten_to_edges, polygons_to_edges};
use stroke::stroke_to_polygons;

/// Cumulative limit on flattened curve/path points across one [`render`] call.
pub const MAX_TOTAL_FLATTENED_POINTS: usize = 250_000;

/// Cumulative per-render clip-mask rasterization byte budget (128 MiB).
/// Pattern tiles count against the same budget.
const MAX_CLIP_MASK_BYTES: usize = 128 * 1024 * 1024;

/// Maximum width or height in pixels of one pattern tile.
const MAX_TILE_PIXELS: f64 = 1024.0;

/// Scanline strip height for analytic coverage accumulation.
const STRIP_HEIGHT: usize = 64;

struct FlattenBudget {
    remaining: usize,
    work_bytes: usize,
}

impl FlattenBudget {
    fn new(max_points: usize) -> Self {
        Self {
            remaining: max_points,
            work_bytes: 0,
        }
    }

    fn charge_work(&mut self, bytes: usize) -> Result<(), VectorError> {
        self.work_bytes = self.work_bytes.saturating_add(bytes);
        if self.work_bytes > MAX_CLIP_MASK_BYTES {
            return Err(VectorError::LimitExceeded("max_clip_mask_bytes"));
        }
        Ok(())
    }

    #[inline]
    fn try_take(&mut self, n: usize) -> Result<(), VectorError> {
        if n > self.remaining {
            return Err(VectorError::LimitExceeded("max_flattened_points"));
        }
        self.remaining -= n;
        Ok(())
    }
}

struct RasterScratch {
    deltas: Vec<f64>,
    clip_mask: Vec<u8>,
    clip_layer: Vec<u8>,
    cached_clip: Option<(*const ClipPath, usize)>,
}

impl RasterScratch {
    fn new(width: u32) -> Self {
        let stride = (width as usize) + 1;
        Self {
            deltas: vec![0.0_f64; stride * STRIP_HEIGHT],
            clip_mask: Vec::new(),
            clip_layer: Vec::new(),
            cached_clip: None,
        }
    }

    /// Populates `self.clip_mask` for `clips` (reusing both the buffer and any
    /// cached rasterization of an identical `Arc<[ClipPath]>` slice).
    /// Returns `Ok(true)` if `self.clip_mask` should be applied, or `Ok(false)`
    /// if the item has no clip.
    fn prepare_clip_mask(
        &mut self,
        clips: Option<&[ClipPath]>,
        root_xform: Transform,
        width: u32,
        height: u32,
        budget: &mut FlattenBudget,
    ) -> Result<bool, VectorError> {
        let Some(clips) = clips.filter(|c| !c.is_empty()) else {
            return Ok(false);
        };
        let cache_key = (clips.as_ptr(), clips.len());
        if self.cached_clip == Some(cache_key) {
            return Ok(true);
        }

        let mask_len = (width as usize)
            .checked_mul(height as usize)
            .ok_or(VectorError::LimitExceeded("max_clip_mask_bytes"))?;
        let total_paths: usize = clips
            .iter()
            .map(|c| c.paths.len().max(1))
            .fold(0usize, usize::saturating_add);
        budget.charge_work(mask_len.saturating_mul(total_paths))?;

        let Some((first_clip, rest_clips)) = clips.split_first() else {
            return Ok(false);
        };
        self.clip_mask.resize(mask_len, 0);
        self.clip_mask.fill(0);
        rasterize_single_clip(
            first_clip,
            root_xform,
            width as usize,
            height as usize,
            &mut self.deltas,
            &mut self.clip_mask,
            budget,
        )?;

        for clip in rest_clips {
            self.clip_layer.resize(mask_len, 0);
            self.clip_layer.fill(0);
            rasterize_single_clip(
                clip,
                root_xform,
                width as usize,
                height as usize,
                &mut self.deltas,
                &mut self.clip_layer,
                budget,
            )?;
            for (dst, &src) in self.clip_mask.iter_mut().zip(&self.clip_layer) {
                *dst = ((u16::from(*dst) * u16::from(src) + 127) / 255) as u8;
            }
        }

        self.cached_clip = Some(cache_key);
        Ok(true)
    }
}

/// An 8-bit-per-channel straight (non-premultiplied) RGBA image buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major RGBA pixel bytes (`width * height * 4` bytes).
    pub data: Vec<u8>,
}

impl Rgba8 {
    /// Returns the `[r, g, b, a]` pixel at `(x, y)`, or `None` if out of bounds.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let slice = self.data.get(idx..idx + 4)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }
}

/// Hook for converting [`TextItem`] elements into vector outline paths during
/// rasterization (for example via TrueType outlines from `weavon-font`).
pub trait GlyphOutliner {
    /// Appends vector outline segments for `item` (in the item's local
    /// coordinate space, before `item.transform`) into `sink`.
    ///
    /// Return `true` if the outliner handled the item, or `false` to fall back
    /// to the built-in ASCII vector stroke font.
    fn outline_text(&self, item: &TextItem, sink: &mut Vec<PathSeg>) -> bool;

    /// Returns the horizontal advance width of `item` in local user units, if
    /// known, for laying out multi-span [`TextChunk`] elements.
    fn measure_text(&self, _item: &TextItem) -> Option<f64> {
        None
    }
}

/// Rasterizes `scene` at scale factor `scale` into an anti-aliased [`Rgba8`]
/// buffer, enforcing `limits.max_raster_dim`.
///
/// # Errors
///
/// Returns [`VectorError::InvalidParameter`] if `scale` or scene dimensions are
/// non-positive or non-finite, or [`VectorError::LimitExceeded`] if the output
/// dimensions exceed `limits.max_raster_dim`.
pub fn render(
    scene: &Scene,
    scale: f64,
    limits: &SvgLimits,
    outliner: Option<&dyn GlyphOutliner>,
) -> Result<Rgba8, VectorError> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err(VectorError::InvalidParameter(
            "raster scale must be finite and positive",
        ));
    }
    if !scene.width.is_finite()
        || !scene.height.is_finite()
        || scene.width <= 0.0
        || scene.height <= 0.0
    {
        return Err(VectorError::InvalidParameter(
            "scene width and height must be finite and positive",
        ));
    }
    let px_w_f = (scene.width * scale).ceil();
    let px_h_f = (scene.height * scale).ceil();
    if !px_w_f.is_finite()
        || !px_h_f.is_finite()
        || px_w_f > f64::from(limits.max_raster_dim)
        || px_h_f > f64::from(limits.max_raster_dim)
    {
        return Err(VectorError::LimitExceeded("max_raster_dim"));
    }
    let width = (px_w_f as u32).max(1);
    let height = (px_h_f as u32).max(1);
    if width > limits.max_raster_dim || height > limits.max_raster_dim {
        return Err(VectorError::LimitExceeded("max_raster_dim"));
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(VectorError::LimitExceeded("max_raster_dim"))?;

    let mut image = Rgba8 {
        width,
        height,
        data: vec![0u8; byte_len],
    };
    let root_xform = Transform::scale(scale, scale).multiply(scene.view_box_transform());
    let mut budget = FlattenBudget::new(MAX_TOTAL_FLATTENED_POINTS);
    draw_items(&scene.items, root_xform, outliner, &mut budget, &mut image)?;
    Ok(image)
}

fn draw_items(
    items: &[Item],
    root_xform: Transform,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget,
    image: &mut Rgba8,
) -> Result<(), VectorError> {
    let (width, height) = (image.width, image.height);
    let mut scratch = RasterScratch::new(width);
    for item in items {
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
                let has_clip = scratch.prepare_clip_mask(
                    clip.as_deref(),
                    root_xform,
                    width,
                    height,
                    budget,
                )?;
                let full_xform = root_xform.multiply(*transform);
                let local_bounds = path_bounds(segs);

                if let Some(f) = fill
                    && f.opacity * *opacity > 0.0
                {
                    let edges =
                        flatten_to_edges(segs, full_xform, true, Some(f64::from(height)), budget)?;
                    let sampler =
                        paint_sampler(&f.paint, full_xform, local_bounds, outliner, budget)?;
                    let clip_mask = has_clip.then_some(scratch.clip_mask.as_slice());
                    rasterize_fill(
                        &edges,
                        f.rule,
                        &sampler,
                        (f.opacity * *opacity) as f32,
                        clip_mask,
                        &mut scratch.deltas,
                        image,
                    );
                }

                if let Some(s) = stroke
                    && s.width > 0.0
                    && s.opacity * *opacity > 0.0
                {
                    let tol = estimate_user_tolerance(full_xform);
                    let stroked =
                        stroke_to_polygons(segs, s, tol, full_xform, width, height, budget)?;
                    let edges = polygons_to_edges(&stroked, full_xform);
                    let sampler =
                        paint_sampler(&s.paint, full_xform, local_bounds, outliner, budget)?;
                    let clip_mask = has_clip.then_some(scratch.clip_mask.as_slice());
                    rasterize_fill(
                        &edges,
                        FillRule::NonZero,
                        &sampler,
                        (s.opacity * *opacity) as f32,
                        clip_mask,
                        &mut scratch.deltas,
                        image,
                    );
                }
            }
            Item::Text(text) => {
                render_text_item(text, root_xform, outliner, budget, &mut scratch, image)?;
            }
            Item::TextChunk(chunk) => {
                render_text_chunk(chunk, root_xform, outliner, budget, &mut scratch, image)?;
            }
            Item::Image {
                x,
                y,
                width: dst_w,
                height: dst_h,
                rgba_width,
                rgba_height,
                rgba,
                transform,
                opacity,
            } => {
                if *opacity <= 0.0 || *dst_w <= 0.0 || *dst_h <= 0.0 {
                    continue;
                }
                let full_xform = root_xform.multiply(*transform);
                blit_image(
                    *x,
                    *y,
                    *dst_w,
                    *dst_h,
                    *rgba_width,
                    *rgba_height,
                    rgba,
                    full_xform,
                    *opacity as f32,
                    image,
                );
            }
        }
    }
    Ok(())
}

/// Returns the sampler of `paint` on a shape with `bounds`. A pattern tile is
/// drawn once at the device scale of `pixel_from_local`.
fn paint_sampler<'p>(
    paint: &'p Paint,
    pixel_from_local: Transform,
    bounds: Option<[f64; 4]>,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget,
) -> Result<PaintSampler<'p>, VectorError> {
    let Paint::Pattern(pattern) = paint else {
        return Ok(PaintSampler::new(paint, pixel_from_local, bounds));
    };
    let clear = PaintSampler::Solid(Color::TRANSPARENT);
    let Some(([x, y, w, h], content)) = pattern.place(bounds) else {
        return Ok(clear);
    };
    let pixel_from_pattern = pixel_from_local.multiply(pattern.transform);
    let [a, b, c, d, _, _] = pixel_from_pattern.0;
    let scale = (a * d - b * c).abs().sqrt();
    let pixels = |len: f64| (len * scale).ceil().clamp(1.0, MAX_TILE_PIXELS) as u32;
    let (tile_w, tile_h) = (pixels(w), pixels(h));
    let tile_from_pattern = Transform::scale(f64::from(tile_w) / w, f64::from(tile_h) / h)
        .multiply(Transform::translate(-x, -y));
    let Some(inv) = pixel_from_pattern
        .inverse()
        .map(|pattern_from_pixel| tile_from_pattern.multiply(pattern_from_pixel))
    else {
        return Ok(clear);
    };
    let bytes = tile_w as usize * tile_h as usize * 4;
    budget.charge_work(bytes)?;
    let mut tile = Rgba8 {
        width: tile_w,
        height: tile_h,
        data: vec![0; bytes],
    };
    let root_xform = tile_from_pattern.multiply(content);
    draw_items(&pattern.items, root_xform, outliner, budget, &mut tile)?;
    Ok(PaintSampler::Tile { tile, inv })
}

fn render_text_chunk(
    chunk: &TextChunk,
    root_xform: Transform,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget,
    scratch: &mut RasterScratch,
    image: &mut Rgba8,
) -> Result<(), VectorError> {
    if chunk.spans.is_empty() {
        return Ok(());
    }
    let mut total_adv = 0.0;
    let mut advances = Vec::with_capacity(chunk.spans.len());
    for span in &chunk.spans {
        let probe = TextItem {
            text: span.text.clone(),
            x: 0.0,
            y: 0.0,
            font_family: span.font_family.clone(),
            font_size: span.font_size,
            bold: span.bold,
            italic: span.italic,
            anchor: TextAnchor::Start,
            fill: span.fill.clone(),
            stroke: span.stroke.clone(),
            transform: chunk.transform,
            clip: chunk.clip.clone(),
        };
        let adv = outliner
            .and_then(|o| o.measure_text(&probe))
            .unwrap_or_else(|| fallback_text_advance(&span.text, span.font_size));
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
        let item = TextItem {
            text: span.text.clone(),
            x: pen_x,
            y: chunk.y + span.y_offset,
            font_family: span.font_family.clone(),
            font_size: span.font_size,
            bold: span.bold,
            italic: span.italic,
            anchor: TextAnchor::Start,
            fill: span.fill.clone(),
            stroke: span.stroke.clone(),
            transform: chunk.transform,
            clip: chunk.clip.clone(),
        };
        render_text_item(&item, root_xform, outliner, budget, scratch, image)?;
        pen_x += adv;
    }
    Ok(())
}

fn render_text_item(
    item: &TextItem,
    root_xform: Transform,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget,
    scratch: &mut RasterScratch,
    image: &mut Rgba8,
) -> Result<(), VectorError> {
    if item.text.is_empty() {
        return Ok(());
    }
    let has_clip = scratch.prepare_clip_mask(
        item.clip.as_deref(),
        root_xform,
        image.width,
        image.height,
        budget,
    )?;
    let clip = has_clip.then_some(scratch.clip_mask.as_slice());
    let full_xform = root_xform.multiply(item.transform);
    let mut outlined = Vec::new();
    let handled = outliner.is_some_and(|o| o.outline_text(item, &mut outlined));

    if handled {
        if outlined.is_empty() {
            return Ok(());
        }
        let bounds = path_bounds(&outlined);
        if let Some(f) = &item.fill
            && f.opacity > 0.0
        {
            let edges = flatten_to_edges(
                &outlined,
                full_xform,
                true,
                Some(f64::from(image.height)),
                budget,
            )?;
            let sampler = paint_sampler(&f.paint, full_xform, bounds, outliner, budget)?;
            rasterize_fill(
                &edges,
                f.rule,
                &sampler,
                f.opacity as f32,
                clip,
                &mut scratch.deltas,
                image,
            );
        }
        if let Some(s) = &item.stroke
            && s.width > 0.0
            && s.opacity > 0.0
        {
            let tol = estimate_user_tolerance(full_xform);
            let stroked = stroke_to_polygons(
                &outlined,
                s,
                tol,
                full_xform,
                image.width,
                image.height,
                budget,
            )?;
            let edges = polygons_to_edges(&stroked, full_xform);
            let sampler = paint_sampler(&s.paint, full_xform, bounds, outliner, budget)?;
            rasterize_fill(
                &edges,
                FillRule::NonZero,
                &sampler,
                s.opacity as f32,
                clip,
                &mut scratch.deltas,
                image,
            );
        }
        return Ok(());
    }

    // Built-in ASCII vector stroke font fallback.
    let (segs, stroke_w) = fallback_text_paths(item);
    if segs.is_empty() {
        return Ok(());
    }
    let (paint, opacity) = if let Some(f) = &item.fill {
        (f.paint.clone(), f.opacity)
    } else if let Some(s) = &item.stroke {
        (s.paint.clone(), s.opacity)
    } else {
        (Paint::Solid(Color::BLACK), 1.0)
    };
    if opacity <= 0.0 {
        return Ok(());
    }
    let fallback_stroke = Stroke {
        paint: paint.clone(),
        width: stroke_w,
        cap: LineCap::Round,
        join: LineJoin::Round,
        ..Stroke::default()
    };
    let bounds = path_bounds(&segs);
    let tol = estimate_user_tolerance(full_xform);
    let stroked = stroke_to_polygons(
        &segs,
        &fallback_stroke,
        tol,
        full_xform,
        image.width,
        image.height,
        budget,
    )?;
    let edges = polygons_to_edges(&stroked, full_xform);
    let sampler = paint_sampler(&paint, full_xform, bounds, outliner, budget)?;
    rasterize_fill(
        &edges,
        FillRule::NonZero,
        &sampler,
        opacity as f32,
        clip,
        &mut scratch.deltas,
        image,
    );
    Ok(())
}

fn estimate_user_tolerance(xform: Transform) -> f64 {
    let [a, b, c, d, _, _] = xform.0;
    let s = a.hypot(b).max(c.hypot(d)).max(1e-3);
    (0.25 / s).clamp(1e-4, 2.0)
}
