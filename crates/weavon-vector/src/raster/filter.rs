use std::f64::consts::TAU;

use super::Rgba8;
use crate::scene::{
    Color, CompositeOperator, Filter, FilterEffect, FilterInput, FilterPrimitive, Transform,
    rect_bounds,
};

type Premultiplied = [u16; 4];

const ONE: f32 = 65_535.0;

struct Buffer {
    pixels: Vec<Premultiplied>,
    linear: bool,
}

pub(super) fn peak_buffers(filter: &Filter) -> usize {
    let last_uses = last_uses(&filter.primitives);
    let kept = |index: usize| {
        let earlier = last_uses.iter().take(index);
        earlier.filter(|last| **last >= index).count()
    };
    (0..last_uses.len()).map(kept).max().unwrap_or(0) + 2
}

fn last_uses(primitives: &[FilterPrimitive]) -> Vec<usize> {
    let mut last: Vec<usize> = (0..primitives.len()).collect();
    for (index, primitive) in primitives.iter().enumerate() {
        for input in primitive.effect.inputs() {
            if let FilterInput::Result(result) = input
                && let Some(slot) = last.get_mut(result)
            {
                *slot = index;
            }
        }
    }
    last
}

pub(super) fn apply(filter: &Filter, source: Rgba8, xform: Transform) -> Rgba8 {
    let last_uses = last_uses(&filter.primitives);
    let mut results: Vec<Option<Buffer>> = Vec::with_capacity(last_uses.len());
    for (index, primitive) in filter.primitives.iter().enumerate() {
        let inputs = primitive.effect.inputs();
        let mut images = inputs.iter().enumerate().map(|(place, input)| {
            let read_again = inputs.iter().skip(place + 1).any(|later| later == input);
            let FilterInput::Result(result) = *input else {
                return from_source(&source, *input, primitive.linear_rgb);
            };
            let slot = results.get_mut(result);
            let buffer = if read_again || last_uses.get(result) != Some(&index) {
                slot.and_then(|slot| slot.as_ref()).map(|kept| Buffer {
                    pixels: kept.pixels.clone(),
                    linear: kept.linear,
                })
            } else {
                slot.and_then(Option::take)
            };
            let mut buffer = buffer.unwrap_or_else(|| clear(&source, primitive.linear_rgb));
            buffer.set_linear(primitive.linear_rgb);
            buffer
        });
        let first = images
            .next()
            .unwrap_or_else(|| clear(&source, primitive.linear_rgb));
        let mut result = primitive.effect.run(first, images, &source, xform);
        if let Some(region) = primitive.region {
            result.clear_outside(region, source.width as usize, xform);
        }
        results.push(Some(result));
    }
    match results.pop().flatten() {
        Some(result) => result.into_rgba(source),
        None => source,
    }
}

impl FilterEffect {
    fn run(
        &self,
        mut image: Buffer,
        rest: impl Iterator<Item = Buffer>,
        source: &Rgba8,
        xform: Transform,
    ) -> Buffer {
        let [a, b, c, d, ..] = xform.0;
        let (width, height) = (source.width as usize, source.height as usize);
        match self {
            Self::Blur(_, [x, y]) => {
                blur_lines(&mut image.pixels, width, 1, (a * x).hypot(c * y));
                blur_lines(&mut image.pixels, height, width, (b * x).hypot(d * y));
            }
            Self::Offset(_, [x, y]) => {
                let (dx, dy) = (a * x + c * y, b * x + d * y);
                image.pixels = offset(&image.pixels, width, [dx.round() as i64, dy.round() as i64]);
            }
            Self::ColorMatrix(_, matrix) => {
                let matrix = matrix.map(|v| v as f32);
                map_runs(&mut image.pixels, |pixel| {
                    let [r, g, b, a] = straight(pixel);
                    let (rows, _) = matrix.as_chunks::<5>();
                    let mut out = [0.0; 4];
                    for (channel, m) in out.iter_mut().zip(rows) {
                        *channel = m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4];
                    }
                    premultiplied(out)
                });
            }
            Self::Flood(color) => {
                let color = to_pixel(*color, image.linear);
                image.pixels.fill(color);
            }
            Self::Composite { operator, .. } => {
                for backdrop in rest {
                    image.blend(&backdrop, |a, b| composite(*operator, a, b));
                }
            }
            Self::Merge(_) => {
                for upper in rest {
                    image.blend(&upper, |lower, upper| {
                        let keep = 1.0 - upper[3];
                        std::array::from_fn(|i| upper[i] + lower[i] * keep)
                    });
                }
            }
        }
        image
    }
}

fn composite(operator: CompositeOperator, a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (keep_a, keep_b) = match operator {
        CompositeOperator::In => (b[3], 0.0),
        CompositeOperator::Out => (1.0 - b[3], 0.0),
        CompositeOperator::Atop => (b[3], 1.0 - a[3]),
        CompositeOperator::Xor => (1.0 - b[3], 1.0 - a[3]),
        CompositeOperator::Lighter => (1.0, 1.0),
        CompositeOperator::Arithmetic(k) => {
            let [k1, k2, k3, k4] = k.map(|v| v as f32);
            let mut out: [f32; 4] =
                std::array::from_fn(|i| k1 * a[i] * b[i] + k2 * a[i] + k3 * b[i] + k4);
            let alpha = out[3].clamp(0.0, 1.0);
            out = out.map(|v| v.clamp(0.0, alpha));
            return out;
        }
    };
    std::array::from_fn(|i| a[i] * keep_a + b[i] * keep_b)
}

impl Buffer {
    fn blend(&mut self, other: &Self, mix: impl Fn([f32; 4], [f32; 4]) -> [f32; 4]) {
        for (pixel, other) in self.pixels.iter_mut().zip(&other.pixels) {
            *pixel = quantize(mix(unit(*pixel), unit(*other)));
        }
    }

    fn set_linear(&mut self, linear: bool) {
        if self.linear != linear {
            self.linear = linear;
            let transfer: fn(f32) -> f32 = if linear { to_linear } else { to_srgb };
            map_runs(&mut self.pixels, |pixel| {
                let [r, g, b, a] = straight(pixel);
                premultiplied([transfer(r), transfer(g), transfer(b), a])
            });
        }
    }

    fn clear_outside(&mut self, region: [f64; 4], width: usize, xform: Transform) {
        let [x0, y0, x1, y1] = rect_bounds(region, xform).unwrap_or_default();
        let inside = |v: usize, from: f64, to: f64| {
            let center = v as f64 + 0.5;
            from <= center && center < to
        };
        for (y, row) in self.pixels.chunks_exact_mut(width.max(1)).enumerate() {
            let row_inside = inside(y, y0, y1);
            for (x, pixel) in row.iter_mut().enumerate() {
                if !(row_inside && inside(x, x0, x1)) {
                    *pixel = [0; 4];
                }
            }
        }
    }

    fn into_rgba(mut self, mut target: Rgba8) -> Rgba8 {
        self.set_linear(false);
        let targets = target.data.as_chunks_mut::<4>().0.iter_mut();
        for (out, pixel) in targets.zip(self.pixels) {
            *out = straight(pixel).map(|v| (v * 255.0).round() as u8);
        }
        target
    }
}

fn clear(source: &Rgba8, linear: bool) -> Buffer {
    Buffer {
        pixels: vec![[0; 4]; source.data.len() / 4],
        linear,
    }
}

fn from_source(source: &Rgba8, input: FilterInput, linear: bool) -> Buffer {
    let alpha_only = input == FilterInput::SourceAlpha;
    let pixels = source.data.as_chunks::<4>().0.iter().map(|&[r, g, b, a]| {
        let color = if alpha_only { [0; 3] } else { [r, g, b] };
        let [r, g, b] = color.map(|v| f32::from(v) / 255.0);
        premultiplied([r, g, b, f32::from(a) / 255.0])
    });
    let mut buffer = Buffer {
        pixels: pixels.collect(),
        linear: linear && alpha_only,
    };
    buffer.set_linear(linear);
    buffer
}

fn to_pixel(color: Color, linear: bool) -> Premultiplied {
    let transfer: fn(f32) -> f32 = if linear { to_linear } else { |v| v };
    let [r, g, b] = [color.r, color.g, color.b].map(|v| transfer(f32::from(v) / 255.0));
    premultiplied([r, g, b, f32::from(color.a) / 255.0])
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn unit(pixel: Premultiplied) -> [f32; 4] {
    pixel.map(|v| f32::from(v) / ONE)
}

fn quantize(channels: [f32; 4]) -> Premultiplied {
    channels.map(|v| (v * ONE).round().clamp(0.0, ONE) as u16)
}

fn straight(pixel: Premultiplied) -> [f32; 4] {
    let [r, g, b, a] = unit(pixel);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let [r, g, b] = [r, g, b].map(|v| (v / a).min(1.0));
    [r, g, b, a]
}

fn premultiplied(channels: [f32; 4]) -> Premultiplied {
    let [r, g, b, a] = channels.map(|v| v.clamp(0.0, 1.0));
    quantize([r * a, g * a, b * a, a])
}

fn map_runs(pixels: &mut [Premultiplied], map: impl Fn(Premultiplied) -> Premultiplied) {
    let mut known = None;
    for pixel in pixels {
        let mapped = match known {
            Some((from, to)) if from == *pixel => to,
            _ => map(*pixel),
        };
        known = Some((*pixel, mapped));
        *pixel = mapped;
    }
}

fn offset(pixels: &[Premultiplied], width: usize, [dx, dy]: [i64; 2]) -> Vec<Premultiplied> {
    let mut out = vec![[0; 4]; pixels.len()];
    let width = width.max(1);
    let from = |to: usize, by: i64| usize::try_from((to as i64).checked_sub(by)?).ok();
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        let Some(source) = from(y, dy).and_then(|y| pixels.chunks_exact(width).nth(y)) else {
            continue;
        };
        for (x, pixel) in row.iter_mut().enumerate() {
            if let Some(moved) = from(x, dx).and_then(|x| source.get(x)) {
                *pixel = *moved;
            }
        }
    }
    out
}

fn blur_lines(pixels: &mut [Premultiplied], len: usize, step: usize, deviation: f64) {
    if deviation.is_nan() || deviation < 0.05 || len == 0 {
        return;
    }
    let mut line: Vec<Premultiplied> = vec![[0; 4]; len];
    let mut scratch = line.clone();
    // SVG permits three box blurs for a deviation of 2 or more.
    let size = (deviation * 3.0 * TAU.sqrt() / 4.0 + 0.5).min(2.0 * len as f64) as usize;
    let half = size / 2;
    let boxes = if size.is_multiple_of(2) {
        [
            (half, half.saturating_sub(1)),
            (half.saturating_sub(1), half),
            (half, half),
        ]
    } else {
        [(half, half); 3]
    };
    let kernel = half_gaussian(deviation);
    let starts = pixels.len() / len;
    for index in 0..starts {
        let start = if step == 1 { index * len } else { index };
        for (slot, pixel) in line.iter_mut().zip(pixels.iter().skip(start).step_by(step)) {
            *slot = *pixel;
        }
        if line.iter().all(|pixel| *pixel == [0; 4]) {
            continue;
        }
        if deviation < 2.0 {
            convolve(&line, &mut scratch, &kernel);
            std::mem::swap(&mut line, &mut scratch);
        } else {
            for (before, after) in boxes {
                box_blur(&line, &mut scratch, before, after);
                std::mem::swap(&mut line, &mut scratch);
            }
        }
        let targets = pixels.iter_mut().skip(start).step_by(step);
        for (pixel, slot) in targets.zip(&line) {
            *pixel = *slot;
        }
    }
}

fn half_gaussian(deviation: f64) -> Vec<f32> {
    let radius = (3.0 * deviation.min(2.0)).ceil() as usize;
    let weight = |i: usize| (-((i * i) as f64) / (2.0 * deviation * deviation)).exp();
    let sum = 1.0 + 2.0 * (1..=radius).map(weight).sum::<f64>();
    (0..=radius).map(|i| (weight(i) / sum) as f32).collect()
}

fn convolve(line: &[Premultiplied], out: &mut [Premultiplied], kernel: &[f32]) {
    for (i, slot) in out.iter_mut().enumerate() {
        let mut sum = [0.0_f32; 4];
        for (distance, weight) in kernel.iter().enumerate() {
            let sides = [
                i.checked_sub(distance).filter(|_| distance > 0),
                Some(i + distance),
            ];
            for pixel in sides.into_iter().flatten().filter_map(|at| line.get(at)) {
                for (total, channel) in sum.iter_mut().zip(pixel) {
                    *total += f32::from(*channel) * weight;
                }
            }
        }
        *slot = sum.map(|v| v.round().min(ONE) as u16);
    }
}

fn box_blur(line: &[Premultiplied], out: &mut [Premultiplied], before: usize, after: usize) {
    let size = (before + after + 1) as u64;
    let mut sum = [0_u64; 4];
    for pixel in line.iter().take(after) {
        for (total, channel) in sum.iter_mut().zip(pixel) {
            *total += u64::from(*channel);
        }
    }
    for (i, slot) in out.iter_mut().enumerate() {
        if let Some(entering) = line.get(i + after) {
            for (total, channel) in sum.iter_mut().zip(entering) {
                *total += u64::from(*channel);
            }
        }
        *slot = sum.map(|total| ((total + size / 2) / size) as u16);
        if let Some(leaving) = i.checked_sub(before).and_then(|at| line.get(at)) {
            for (total, channel) in sum.iter_mut().zip(leaving) {
                *total -= u64::from(*channel);
            }
        }
    }
}
