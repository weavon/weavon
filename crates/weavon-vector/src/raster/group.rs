use super::fill::blit_image;
use super::plan::{Drawn, Plan, layers_work, levels};
use super::{Canvas, FlattenBudget, GlyphOutliner, RasterScratch, Rgba8, draw_items, filter};
use crate::VectorError;
use crate::scene::{
    Bounds, ClipPath, Extent, Filter, Group, Item, Mask, MaskKind, Transform, clipped, items_bounds,
};

/// The most memory that the layers of one picture use at one time.
const MAX_LIVE_LAYER_BYTES: f64 = 64.0 * 1024.0 * 1024.0;

/// The most bytes that the steps of all layers of one picture read and write.
const MAX_TOTAL_LAYER_BYTES: f64 = 512.0 * 1024.0 * 1024.0;

/// The part of the total that is not for the layers in patterns.
const SHARED: f64 = 0.875;

const MAX_LAYER_DIM: f64 = 8192.0;

/// The number of times that a layer can get fewer pixels to fit a limit.
const MAX_PLANS: usize = 16;

/// The areas have whole pixels, so a scale without this factor is too large.
const SMALLER: f64 = 0.95;

pub(super) struct LayerBudget {
    live: f64,
    total: f64,
    /// The scale of a layer that is in no other layer.
    detail: f64,
}

impl Default for LayerBudget {
    fn default() -> Self {
        Self {
            live: 0.0,
            total: 0.0,
            detail: 1.0,
        }
    }
}

impl LayerBudget {
    /// The part of its pixels that a layer can have. `levels` is the number of
    /// layers that share the memory.
    fn fit(&self, plan: &Plan, levels: usize) -> f64 {
        let free = MAX_LIVE_LAYER_BYTES - self.live;
        (free / plan.peak)
            .min(free / levels as f64 / plan.held)
            .min((MAX_LAYER_DIM / plan.side).powi(2))
    }
}

impl FlattenBudget<'_> {
    /// Gives all layers of `items` the same scale, so that a picture with many
    /// of them stays below the limit.
    pub(crate) fn share_layers(
        &mut self,
        items: &[Item],
        xform: Transform,
        visible: Bounds,
        drawn: Drawn,
    ) {
        let left = SHARED * (MAX_TOTAL_LAYER_BYTES - self.layers.total);
        let mut scale = 1.0;
        for _ in 0..MAX_PLANS {
            let share = |plan: &Plan, levels: usize| self.layers.fit(plan, levels).min(1.0);
            let xform = Transform::scale(scale, scale).multiply(xform);
            let visible = visible.map(|v| v * scale);
            let fit = left / layers_work(items, xform, visible, drawn, &share);
            if fit.is_nan() || fit >= 1.0 {
                break;
            }
            scale *= SMALLER * fit.max(0.0).sqrt();
        }
        self.layers.detail = scale;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LayerSource<'a> {
    pub(crate) items: &'a [Item],
    pub(crate) filter: Option<&'a Filter>,
    pub(crate) clip: Option<&'a [ClipPath]>,
    pub(crate) mask: Option<&'a Mask>,
}

impl<'a> From<&'a Group> for LayerSource<'a> {
    fn from(group: &'a Group) -> Self {
        Self {
            items: &group.items,
            filter: group.filter.as_ref(),
            clip: group.clip.as_deref(),
            mask: group.mask.as_ref(),
        }
    }
}

pub(crate) struct Layer {
    pub(crate) image: Rgba8,
    pub(crate) rect: [f64; 4],
}

impl Canvas<'_, '_> {
    pub(super) fn draw_group(&mut self, group: &Group) -> Result<(), VectorError> {
        if group.opacity <= 0.0 {
            return Ok(());
        }
        let canvas = self.image.area();
        let source = LayerSource::from(group);
        let layer = rasterize_layer(source, self.root_xform, canvas, self.outliner, self.budget)?;
        let Some(Layer {
            image,
            rect: [x, y, w, h],
        }) = layer
        else {
            return Ok(());
        };
        blit_image(
            x,
            y,
            w,
            h,
            image.width,
            image.height,
            &image.data,
            Transform::identity(),
            group.opacity as f32,
            self.image,
        );
        Ok(())
    }
}

/// Draws the part of `source` that is inside `visible`. A layer that is too
/// large for the memory limit gets fewer pixels.
pub(crate) fn rasterize_layer(
    source: LayerSource<'_>,
    root_xform: Transform,
    visible: Bounds,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget<'_>,
) -> Result<Option<Layer>, VectorError> {
    let ink = items_bounds(source.items, root_xform, Extent::Ink);
    let Some(visible) = clipped(visible, source.clip, root_xform) else {
        return Ok(None);
    };
    let left = MAX_TOTAL_LAYER_BYTES - budget.layers.total;
    let levels = levels(source);
    let is_inside_a_layer = budget.layers.live > 0.0;
    let mut scale = if is_inside_a_layer {
        1.0
    } else {
        budget.layers.detail
    };
    for _ in 0..MAX_PLANS {
        let scaled = |area: Bounds| area.map(|v| v * scale);
        let xform = Transform::scale(scale, scale).multiply(root_xform);
        let Some(plan) = Plan::new(source, ink.map(scaled), xform, scaled(visible)) else {
            return Ok(None);
        };
        let fit = budget.layers.fit(&plan, levels).min(left / plan.work);
        if fit >= 1.0 {
            budget.layers.total += plan.work;
            budget.layers.live += plan.held;
            let image = draw_layer(source, &plan, xform, outliner, budget);
            budget.layers.live -= plan.held;
            let [x0, y0, x1, y1] = plan.areas.last().unwrap_or_default();
            return Ok(Some(Layer {
                image: image?,
                rect: [x0, y0, x1 - x0, y1 - y0].map(|v| v / scale),
            }));
        }
        if fit <= 0.0 {
            break;
        }
        scale *= SMALLER * fit.sqrt();
    }
    Err(VectorError::LimitExceeded("max_layer_bytes"))
}

fn draw_layer(
    source: LayerSource<'_>,
    plan: &Plan,
    xform: Transform,
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget<'_>,
) -> Result<Rgba8, VectorError> {
    let from = |area: Bounds| Transform::translate(-area[0], -area[1]).multiply(xform);
    let mut image = Rgba8::clear(plan.areas.source);
    if let Some(area) = plan.areas.source {
        draw_items(source.items, from(area), outliner, budget, &mut image)?;
    }
    if let Some(filter) = source.filter {
        image = filter::apply(filter, &plan.areas, image, xform, budget)?;
    }
    let result = plan.areas.last();
    let xform = result.map_or(xform, from);
    let (width, height) = (image.width, image.height);
    let mut scratch = RasterScratch::new(width);
    if scratch.prepare_clip_mask(source.clip, xform, width, height, budget)? {
        scale_alpha(&mut image, scratch.clip_mask.iter().copied());
    }
    if let Some(Mask { items, kind }) = source.mask {
        let mut mask = Rgba8::clear(result);
        draw_items(items, xform, outliner, budget, &mut mask)?;
        let pixels = mask.data.as_chunks::<4>().0.iter();
        scale_alpha(&mut image, pixels.map(|pixel| mask_value(*pixel, *kind)));
    }
    Ok(image)
}

fn scale_alpha(image: &mut Rgba8, factors: impl Iterator<Item = u8>) {
    for ([.., alpha], factor) in image.data.as_chunks_mut::<4>().0.iter_mut().zip(factors) {
        *alpha = ((u16::from(*alpha) * u16::from(factor) + 127) / 255) as u8;
    }
}

fn mask_value([r, g, b, a]: [u8; 4], kind: MaskKind) -> u8 {
    match kind {
        MaskKind::Alpha => a,
        MaskKind::Luminance => {
            let luminance = 0.2125 * f32::from(r) + 0.7154 * f32::from(g) + 0.0721 * f32::from(b);
            (luminance * f32::from(a) / 255.0).round() as u8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SvgLimits, parse_svg_with_effects};

    const CANVAS: Bounds = [0.0, 0.0, 64.0, 64.0];

    fn scene(body: &str) -> Vec<Item> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">{body}</svg>"#
        );
        let scene = parse_svg_with_effects(svg.as_bytes(), &SvgLimits::default());
        scene.unwrap().0.items
    }

    fn draw(items: &[Item], budget: &mut FlattenBudget<'_>) -> Result<Vec<Layer>, VectorError> {
        let mut layers = Vec::new();
        for item in items {
            let Item::Group(group) = item else {
                panic!("a group: {item:?}");
            };
            let xform = Transform::identity();
            layers.extend(rasterize_layer(group.into(), xform, CANVAS, None, budget)?);
        }
        Ok(layers)
    }

    const BLUR_AND_MASK: &str = r#"<filter id="f"><feGaussianBlur stdDeviation="2"/></filter><mask id="m"><rect width="64" height="64" fill="white"/></mask><rect width="64" height="64" filter="url(#f)" mask="url(#m)"/>"#;

    #[test]
    fn a_layer_gets_fewer_pixels_when_little_memory_is_left() {
        let items = scene(BLUR_AND_MASK);
        let mut budget = FlattenBudget::default();
        assert_eq!(draw(&items, &mut budget).unwrap()[0].image.width, 64);
        assert_eq!(budget.layers.live, 0.0);

        budget.layers.live = MAX_LIVE_LAYER_BYTES - 40_000.0;
        let layer = draw(&items, &mut budget).unwrap().remove(0);
        assert!(
            (8..64).contains(&layer.image.width),
            "{}",
            layer.image.width
        );
        assert!(layer.rect[2] >= 64.0 && layer.rect[3] >= 64.0);
    }

    #[test]
    fn many_layers_share_the_limit_and_one_without_a_share_gives_an_error() {
        let shapes = r#"<rect width="60" height="60" filter="url(#f)"/>"#.repeat(20);
        let items = scene(&format!(
            r#"<filter id="f"><feDropShadow dx="2" dy="2" stdDeviation="3"/></filter>{shapes}"#
        ));
        let mut budget = FlattenBudget::default();
        budget.layers.total = MAX_TOTAL_LAYER_BYTES - 1_000_000.0;
        let alone = draw(&items, &mut budget).err();
        assert_eq!(alone, Some(VectorError::LimitExceeded("max_layer_bytes")));

        budget.layers.total = MAX_TOTAL_LAYER_BYTES - 1_000_000.0;
        let drawn = Drawn {
            times: 1.0,
            in_stream: false,
        };
        budget.share_layers(&items, Transform::identity(), CANVAS, drawn);
        let widths: Vec<u32> = (draw(&items, &mut budget).unwrap().iter())
            .map(|layer| layer.image.width)
            .collect();
        assert_eq!(widths.len(), 20);
        assert!(
            widths[0] > 8 && widths.iter().all(|width| *width == widths[0]),
            "{widths:?}"
        );
    }
}
