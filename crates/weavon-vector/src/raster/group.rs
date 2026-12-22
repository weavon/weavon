use super::fill::blit_image;
use super::filter::{self, peak_buffers};
use super::{Canvas, FlattenBudget, GlyphOutliner, RasterScratch, Rgba8, draw_items};
use crate::VectorError;
use crate::scene::{
    Bounds, ClipPath, Extent, Filter, Group, Item, Mask, MaskKind, Transform, clip_bounds,
    intersect, items_bounds, rect_bounds,
};

const MAX_LIVE_LAYER_BYTES: f64 = 512.0 * 1024.0 * 1024.0;

const MAX_TOTAL_LAYER_BYTES: f64 = 4096.0 * 1024.0 * 1024.0;

const MAX_LAYER_DIM: f64 = 8192.0;

#[derive(Default)]
pub(super) struct LayerBudget {
    live: f64,
    total: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct LayerSource<'a> {
    pub(crate) items: &'a [Item],
    pub(crate) filter: Option<&'a Filter>,
    pub(crate) clip: Option<&'a [ClipPath]>,
    pub(crate) mask: Option<&'a Mask>,
}

pub(crate) struct Layer {
    pub(crate) image: Rgba8,
    pub(crate) rect: [f64; 4],
}

impl Canvas<'_> {
    pub(super) fn draw_group(&mut self, group: &Group) -> Result<(), VectorError> {
        if group.opacity <= 0.0 {
            return Ok(());
        }
        let canvas = [
            0.0,
            0.0,
            f64::from(self.image.width),
            f64::from(self.image.height),
        ];
        let source = LayerSource {
            items: &group.items,
            filter: group.filter.as_ref(),
            clip: group.clip.as_deref(),
            mask: group.mask.as_ref(),
        };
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
    budget: &mut FlattenBudget,
) -> Result<Option<Layer>, VectorError> {
    let clips = source.clip.unwrap_or_default();
    let area = clips.iter().try_fold(visible, |area, clip| {
        intersect(area, clip_bounds(clip, root_xform)?)
    });
    let content = match source.filter {
        None => items_bounds(source.items, root_xform, Extent::Ink),
        Some(filter) => rect_bounds(filter.region, root_xform.multiply(filter.transform)),
    };
    let (Some(area), Some(content)) = (area, content) else {
        return Ok(None);
    };
    let reach = source.filter.map_or(0.0, |filter| {
        let [a, b, c, d, ..] = root_xform.0;
        filter.reach() * a.hypot(b).max(c.hypot(d))
    });
    let area = [
        area[0] - reach,
        area[1] - reach,
        area[2] + reach,
        area[3] + reach,
    ];
    let Some([x0, y0, x1, y1]) = intersect(area, content) else {
        return Ok(None);
    };
    let (x, y) = (x0.floor(), y0.floor());
    let (w, h) = (x1.ceil() - x, y1.ceil() - y);
    if ![x, y, w, h].iter().all(|v| v.is_finite()) {
        return Ok(None);
    }

    let buffers = source.filter.map_or(0, peak_buffers);
    let pixel_bytes = (4 + 4 * usize::from(source.mask.is_some()) + 8 * buffers) as f64;
    let allowed = (MAX_LIVE_LAYER_BYTES - budget.layers.live) * 0.5;
    let scale = (allowed / pixel_bytes / w / h)
        .sqrt()
        .min(MAX_LAYER_DIM / w.max(h))
        .min(1.0);
    let pixels = |len: f64| (len * scale).floor().max(1.0);
    let (width, height) = (pixels(w), pixels(h));
    let bytes = width * height * pixel_bytes;
    budget.layers.total += bytes;
    if budget.layers.total > MAX_TOTAL_LAYER_BYTES {
        return Err(VectorError::LimitExceeded("max_layer_bytes"));
    }
    budget.layers.live += bytes;
    let layer_xform = Transform::scale(width / w, height / h)
        .multiply(Transform::translate(-x, -y))
        .multiply(root_xform);
    let image = draw_layer(
        source,
        layer_xform,
        (width as u32, height as u32),
        outliner,
        budget,
    );
    budget.layers.live -= bytes;
    Ok(Some(Layer {
        image: image?,
        rect: [x, y, w, h],
    }))
}

fn draw_layer(
    source: LayerSource<'_>,
    xform: Transform,
    (width, height): (u32, u32),
    outliner: Option<&dyn GlyphOutliner>,
    budget: &mut FlattenBudget,
) -> Result<Rgba8, VectorError> {
    let clear = || Rgba8 {
        width,
        height,
        data: vec![0; width as usize * height as usize * 4],
    };
    let mut image = clear();
    draw_items(source.items, xform, outliner, budget, &mut image)?;
    if let Some(filter) = source.filter {
        image = filter::apply(filter, image, xform.multiply(filter.transform));
    }
    let mut scratch = RasterScratch::new(width);
    if scratch.prepare_clip_mask(source.clip, xform, width, height, budget)? {
        scale_alpha(&mut image, scratch.clip_mask.iter().copied());
    }
    if let Some(Mask { items, kind }) = source.mask {
        let mut mask = clear();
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

    fn draw(budget: &mut FlattenBudget) -> Result<Option<Layer>, VectorError> {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><filter id="f"><feGaussianBlur stdDeviation="2"/></filter><mask id="m"><rect width="64" height="64" fill="white"/></mask><rect width="64" height="64" filter="url(#f)" mask="url(#m)"/></svg>"#;
        let (scene, _) = parse_svg_with_effects(svg.as_bytes(), &SvgLimits::default())?;
        let [Item::Group(group)] = scene.items.as_slice() else {
            panic!("one group: {:?}", scene.items);
        };
        let source = LayerSource {
            items: &group.items,
            filter: group.filter.as_ref(),
            clip: group.clip.as_deref(),
            mask: group.mask.as_ref(),
        };
        let visible = [0.0, 0.0, 64.0, 64.0];
        rasterize_layer(source, Transform::identity(), visible, None, budget)
    }

    #[test]
    fn a_layer_counts_its_filter_and_mask_buffers_before_it_draws() {
        let mut budget = FlattenBudget::default();
        let layer = draw(&mut budget).unwrap().unwrap();
        let pixels = f64::from(layer.image.width) * f64::from(layer.image.height);
        let (layer_and_mask, buffers_of_the_blur) = (2.0 * 4.0, 2.0 * 8.0);
        let bytes = pixels * (layer_and_mask + buffers_of_the_blur);
        assert_eq!(budget.layers.total, bytes);
        assert_eq!(budget.layers.live, 0.0);

        budget.layers.total = MAX_TOTAL_LAYER_BYTES;
        let error = draw(&mut budget).err();
        assert_eq!(error, Some(VectorError::LimitExceeded("max_layer_bytes")));
    }

    #[test]
    fn a_layer_gets_fewer_pixels_when_little_memory_is_left() {
        let mut budget = FlattenBudget::default();
        budget.layers.live = MAX_LIVE_LAYER_BYTES - 2.0 * 24.0 * 100.0;
        let layer = draw(&mut budget).unwrap().unwrap();
        assert!(layer.image.width * layer.image.height <= 100);
        assert!(layer.rect[2] >= 64.0 && layer.rect[3] >= 64.0);
    }
}
