use std::fmt::Write as _;

use crate::raster::{Layer, LayerSource, rasterize_layer};
use crate::scene::{
    Extent, Filter, FilterEffect, FilterInput, Group, Item, MaskKind, Transform, items_bounds,
    rect_bounds,
};

use super::resources::{PdfSoftMask, PdfXObject, PdfXObjectData};
use super::{Content, emit_clips, emit_items, is_valid_pdf_cm, write_cm, write_nums};

/// Pixels for each unit of the stream in a filter result. A unit is 1/96 inch
/// at the natural size of an SVG image, so this is 300 pixels for each inch.
const FILTER_SCALE: f64 = 3.125;

const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;

pub(super) fn emit_group(out: &mut Content<'_, '_>, group: &Group, base: Transform) {
    if group.opacity <= 0.0 {
        return;
    }
    let is_plain = group.filter.is_none() && group.mask.is_none() && group.opacity >= 1.0;
    if is_plain || !out.has_effects() {
        out.push_str("q\n");
        emit_clips(out, group.clip.as_deref());
        emit_items(out, &group.items, base);
        out.push_str("Q\n");
        return;
    }
    let bounds = |items: &[Item]| {
        let [x0, y0, x1, y1] = items_bounds(items, Transform::identity(), Extent::Ink)?;
        Some([x0, y0, x1 - x0, y1 - y0])
    };
    let content = match &group.filter {
        None => bounds(&group.items),
        Some(filter) => rect_bounds(filter.region, filter.transform)
            .map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0]),
    };
    let Some(content) = content else {
        return;
    };
    let form = transparency_group(out, content, |form| match &group.filter {
        None => emit_items(form, &group.items, Transform::identity()),
        Some(filter) => emit_filtered(form, &group.items, filter),
    });
    let mask = group.mask.as_ref().map(|mask| {
        let area = bounds(&mask.items).unwrap_or([0.0; 4]);
        let form = transparency_group(out, area, |form| {
            emit_items(form, &mask.items, Transform::identity());
        });
        (mask.kind, form)
    });
    let Some(form) = form else {
        return;
    };
    out.push_str("q\n");
    emit_clips(out, group.clip.as_deref());
    out.alpha(group.opacity as f32, 1.0);
    if let Some((kind, Some(mask))) = mask {
        let subtype = match kind {
            MaskKind::Luminance => "Luminosity",
            MaskKind::Alpha => "Alpha",
        };
        out.soft_mask(subtype, mask);
    }
    let _ = writeln!(out, "/X{} Do", form + 1);
    out.push_str("Q\n");
}

/// Writes the result of `filter` as an image. When the filter draws its source
/// on top, as a shadow does, the source stays a drawing with real text.
fn emit_filtered(form: &mut Content<'_, '_>, items: &[Item], filter: &Filter) {
    let mut below = filter.clone();
    let mut has_source_on_top = false;
    if let Some(last) = below.primitives.last_mut()
        && last.region.is_none()
        && let FilterEffect::Merge(inputs) = &mut last.effect
        && inputs.last() == Some(&FilterInput::SourceGraphic)
    {
        inputs.pop();
        has_source_on_top = true;
    }
    let source = LayerSource {
        items,
        filter: Some(&below),
        clip: None,
        mask: None,
    };
    let everything = [
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::INFINITY,
    ];
    let outliner = form.text.as_deref().and_then(|text| text.outliner());
    let Some(state) = form.table.as_mut().and_then(|t| t.effects.as_mut()) else {
        return;
    };
    let scale = FILTER_SCALE * state.scale;
    let pixels = Transform::scale(scale, scale);
    match rasterize_layer(source, pixels, everything, outliner, &mut state.raster) {
        Ok(Some(Layer { image, rect })) => {
            let place = rect.map(|v| v / scale);
            let size = (image.width, image.height);
            form.image(size, &image.data, place, Transform::identity(), 1.0);
        }
        Ok(None) => {}
        Err(_) => form.exceeded = true,
    }
    if has_source_on_top {
        emit_items(form, items, Transform::identity());
    }
}

pub(super) fn emit_image(out: &mut Content<'_, '_>, item: &Item) {
    if let Item::Image {
        x,
        y,
        width,
        height,
        rgba_width,
        rgba_height,
        rgba,
        transform,
        opacity,
    } = item
    {
        let size = (*rgba_width, *rgba_height);
        let place = [*x, *y, *width, *height];
        out.image(size, rgba, place, *transform, *opacity);
    }
}

pub(super) fn transparency_group(
    out: &mut Content<'_, '_>,
    [x, y, w, h]: [f64; 4],
    write: impl FnOnce(&mut Content<'_, '_>),
) -> Option<usize> {
    let stream = out.nested(write)?;
    let mut entries = String::new();
    let mut dict = Content::new(&mut entries, usize::MAX, None, None);
    dict.push_str(
        " /Type /XObject /Subtype /Form /Group << /S /Transparency /CS /DeviceRGB >> /BBox [",
    );
    write_nums(&mut dict, &[x, y, x + w, y + h], "]");
    out.xobject(entries, PdfXObjectData::Form(stream), None)
}

impl Content<'_, '_> {
    fn xobject(
        &mut self,
        entries: String,
        data: PdfXObjectData,
        soft_mask: Option<usize>,
    ) -> Option<usize> {
        let xobjects = &mut self.table.as_mut()?.resources.xobjects;
        let index = xobjects.len();
        xobjects.push(PdfXObject {
            name: weavon_ast::join_text!("X", index + 1),
            entries,
            data,
            soft_mask,
        });
        Some(index)
    }

    pub(super) fn soft_mask(&mut self, subtype: &'static str, group: usize) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        let masks = &mut table.resources.soft_masks;
        let number = masks.len() + 1;
        masks.push(PdfSoftMask {
            name: weavon_ast::join_text!("SM", number),
            subtype,
            group,
        });
        let _ = writeln!(self, "/SM{number} gs");
    }

    fn image(
        &mut self,
        (width, height): (u32, u32),
        rgba: &[u8],
        [x, y, w, h]: [f64; 4],
        transform: Transform,
        opacity: f64,
    ) {
        let place = transform.multiply(Transform([w, 0.0, 0.0, -h, x, y + h]));
        let (pixels, _) = rgba.as_chunks::<4>();
        let is_drawable = pixels.len() == width as usize * height as usize
            && !pixels.is_empty()
            && opacity > 0.0
            && is_valid_pdf_cm(place);
        let Some(state) = self.table.as_mut().and_then(|t| t.effects.as_mut()) else {
            return;
        };
        if !is_drawable {
            return;
        }
        state.image_bytes = state.image_bytes.saturating_add(rgba.len());
        if state.image_bytes > MAX_IMAGE_BYTES {
            self.exceeded = true;
            return;
        }
        let size = weavon_ast::join_text!(
            " /Type /XObject /Subtype /Image /BitsPerComponent 8 /Width ",
            width,
            " /Height ",
            height
        );
        let entries = |color_space| weavon_ast::join_text!(&size, " /ColorSpace /", color_space);
        let mut soft_mask = None;
        if pixels.iter().any(|[.., alpha]| *alpha < 255) {
            let alpha = pixels.iter().map(|[.., alpha]| *alpha).collect();
            soft_mask = self.xobject(entries("DeviceGray"), PdfXObjectData::Image(alpha), None);
        }
        let color = pixels
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        let color = PdfXObjectData::Image(color);
        let Some(index) = self.xobject(entries("DeviceRGB"), color, soft_mask) else {
            return;
        };
        self.push_str("q\n");
        self.alpha(opacity as f32, 1.0);
        write_cm(self, place);
        let _ = writeln!(self, "/X{} Do", index + 1);
        self.push_str("Q\n");
    }
}
