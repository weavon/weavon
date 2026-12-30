use std::f64::consts::TAU;
use std::ops::Range;

use super::plan::work_area;
use super::{FlattenBudget, Rgba8};
use crate::VecResult;
use crate::scene::{
    Bounds, Color, CompositeOperator, Filter, FilterAreas, FilterEffect, FilterInput,
    FilterPrimitive, Transform, intersect, moved, rect_bounds,
};

type Premultiplied = [u16; 4];

const ONE: f32 = 65_535.0;

struct Buffer {
    area: Bounds,
    pixels: Vec<Premultiplied>,
    linear: bool,
}

pub(super) fn last_uses(primitives: &[FilterPrimitive]) -> Vec<usize> {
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

pub(super) fn apply(
    filter: &Filter,
    areas: &FilterAreas,
    source: Rgba8,
    xform: Transform,
    budget: &FlattenBudget<'_>,
) -> VecResult<Rgba8> {
    let xform = xform.multiply(filter.transform);
    let last_uses = last_uses(&filter.primitives);
    let mut results: Vec<Option<Buffer>> = Vec::with_capacity(last_uses.len());
    for (index, (primitive, area)) in filter.primitives.iter().zip(&areas.results).enumerate() {
        let Some(area) = *area else {
            results.push(None);
            continue;
        };
        budget.check_deadline()?;
        let linear = primitive.linear_rgb;
        let work = work_area(&primitive.effect, area, areas, xform);
        let inputs = primitive.effect.inputs();
        let mut images = inputs.iter().enumerate().map(|(place, input)| {
            let FilterInput::Result(result) = *input else {
                return from_source(&source, areas.source, *input, linear, work);
            };
            let read_again = inputs.iter().skip(place + 1).any(|later| later == input);
            let slot = results.get_mut(result);
            let buffer = if read_again || last_uses.get(result) != Some(&index) {
                slot.and_then(|slot| slot.as_ref())
                    .map(|kept| kept.part(work))
            } else {
                let last = slot.and_then(Option::take);
                last.map(|last| {
                    if last.area == work {
                        last
                    } else {
                        last.part(work)
                    }
                })
            };
            let mut buffer = buffer.unwrap_or_else(|| Buffer::clear(work, linear));
            buffer.set_linear(linear);
            buffer
        });
        let first = images.next();
        let first = first.unwrap_or_else(|| Buffer::clear(work, linear));
        let mut result = primitive.effect.run(first, images, xform, budget)?;
        if let Some(region) = primitive.region {
            result.clear_outside(region, xform);
        }
        results.push(Some(if result.area == area {
            result
        } else {
            result.part(area)
        }));
    }
    match results.pop().flatten() {
        Some(result) => {
            drop(source);
            Ok(result.into_rgba())
        }
        None => Ok(source),
    }
}

impl FilterEffect {
    fn run(
        &self,
        mut image: Buffer,
        rest: impl Iterator<Item = Buffer>,
        xform: Transform,
        budget: &FlattenBudget<'_>,
    ) -> VecResult<Buffer> {
        match self {
            Self::Blur(_, deviation) => {
                let [across, down] = xform.ellipse_half_extents(*deviation);
                let (width, height) = image.size();
                blur_lines(&mut image.pixels, width, 1, across);
                blur_lines(&mut image.pixels, height, width, down);
            }
            Self::Offset(_, by) => {
                image.area = moved(image.area, xform.map_direction(*by).map(f64::round));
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
                    image.blend(&backdrop, Some(*operator));
                }
            }
            Self::Merge(_) => {
                for upper in rest {
                    budget.check_deadline()?;
                    image.blend(&upper, None);
                }
            }
        }
        Ok(image)
    }
}

/// Puts `b` over `a` when there is no operator.
fn composite(operator: Option<CompositeOperator>, a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (keep_a, keep_b) = match operator {
        None => (1.0 - b[3], 1.0),
        Some(CompositeOperator::In) => (b[3], 0.0),
        Some(CompositeOperator::Out) => (1.0 - b[3], 0.0),
        Some(CompositeOperator::Atop) => (b[3], 1.0 - a[3]),
        Some(CompositeOperator::Xor) => (1.0 - b[3], 1.0 - a[3]),
        Some(CompositeOperator::Lighter) => (1.0, 1.0),
        Some(CompositeOperator::Arithmetic(k)) => {
            let [k1, k2, k3, k4] = k.map(|v| v as f32);
            let out: [f32; 4] =
                std::array::from_fn(|i| k1 * a[i] * b[i] + k2 * a[i] + k3 * b[i] + k4);
            // The product of a very large `k` and 0 is no number.
            let out = out.map(|v| if v.is_nan() { 0.0 } else { v });
            let alpha = out[3].clamp(0.0, 1.0);
            return out.map(|v| v.clamp(0.0, alpha));
        }
    };
    std::array::from_fn(|i| a[i] * keep_a + b[i] * keep_b)
}

impl Buffer {
    fn clear(area: Bounds, linear: bool) -> Self {
        let mut buffer = Self {
            area,
            pixels: Vec::new(),
            linear,
        };
        let (width, height) = buffer.size();
        buffer.pixels = vec![[0; 4]; width.saturating_mul(height)];
        buffer
    }

    fn size(&self) -> (usize, usize) {
        size(self.area)
    }

    fn part(&self, area: Bounds) -> Self {
        let mut part = Self::clear(area, self.linear);
        shared_rows(self.area, area, &mut |source, target| {
            if let Some(source) = self.pixels.get(source)
                && let Some(target) = part.pixels.get_mut(target)
            {
                target.copy_from_slice(source);
            }
        });
        part
    }

    fn blend(&mut self, other: &Self, operator: Option<CompositeOperator>) {
        for (pixel, other) in self.pixels.iter_mut().zip(&other.pixels) {
            *pixel = quantize(composite(operator, unit(*pixel), unit(*other)));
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

    fn clear_outside(&mut self, region: [f64; 4], xform: Transform) {
        let [x0, y0, x1, y1] = rect_bounds(region, xform).unwrap_or_default();
        let [left, top, ..] = self.area;
        let inside = |v: usize, start: f64, from: f64, to: f64| {
            let center = start + v as f64 + 0.5;
            from <= center && center < to
        };
        let (width, _) = self.size();
        for (y, row) in self.pixels.chunks_exact_mut(width.max(1)).enumerate() {
            let row_inside = inside(y, top, y0, y1);
            for (x, pixel) in row.iter_mut().enumerate() {
                if !(row_inside && inside(x, left, x0, x1)) {
                    *pixel = [0; 4];
                }
            }
        }
    }

    fn into_rgba(mut self) -> Rgba8 {
        self.set_linear(false);
        let mut target = Rgba8::clear(Some(self.area));
        let targets = target.data.as_chunks_mut::<4>().0.iter_mut();
        for (out, pixel) in targets.zip(self.pixels) {
            *out = straight(pixel).map(|v| (v * 255.0).round() as u8);
        }
        target
    }
}

fn size([x0, y0, x1, y1]: Bounds) -> (usize, usize) {
    ((x1 - x0) as usize, (y1 - y0) as usize)
}

/// Calls `copy` for each row that two areas share, with the places of its
/// pixels in the first and in the second area.
fn shared_rows(from: Bounds, to: Bounds, copy: &mut dyn FnMut(Range<usize>, Range<usize>)) {
    let Some(shared) = intersect(from, to) else {
        return;
    };
    let start = |area: Bounds| {
        let (x, y) = size([area[0], area[1], shared[0], shared[1]]);
        y * size(area).0 + x
    };
    let (mut source, mut target) = (start(from), start(to));
    let (width, height) = size(shared);
    for _ in 0..height {
        copy(source..source + width, target..target + width);
        source += size(from).0;
        target += size(to).0;
    }
}

fn from_source(
    source: &Rgba8,
    source_area: Option<Bounds>,
    input: FilterInput,
    linear: bool,
    area: Bounds,
) -> Buffer {
    let alpha_only = input == FilterInput::SourceAlpha;
    let mut buffer = Buffer::clear(area, linear && alpha_only);
    if let Some(source_area) = source_area {
        let (pixels, _) = source.data.as_chunks::<4>();
        shared_rows(source_area, area, &mut |source, target| {
            let source = pixels.get(source).unwrap_or_default();
            let target = buffer.pixels.get_mut(target).unwrap_or_default();
            for (pixel, &[r, g, b, a]) in target.iter_mut().zip(source) {
                let color = if alpha_only { [0; 3] } else { [r, g, b] };
                let [r, g, b] = color.map(|v| f32::from(v) / 255.0);
                *pixel = premultiplied([r, g, b, f32::from(a) / 255.0]);
            }
        });
    }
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

fn blur_lines(pixels: &mut [Premultiplied], len: usize, step: usize, deviation: f64) {
    if deviation.is_nan() || deviation < 0.05 || len == 0 {
        return;
    }
    // SVG permits three box blurs for a deviation of 2 or more.
    let size = (deviation * 3.0 * TAU.sqrt() / 4.0 + 0.5).min(1e9) as usize;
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
    // One box can move color out of the line, and the next box moves it back.
    let margin = if deviation < 2.0 { 0 } else { half.min(len) };
    let mut line: Vec<Premultiplied> = vec![[0; 4]; len + 2 * margin];
    let mut scratch = line.clone();
    let starts = pixels.len() / len;
    for index in 0..starts {
        let start = if step == 1 { index * len } else { index };
        let source = pixels.iter().skip(start).step_by(step).take(len);
        if source.clone().all(|pixel| *pixel == [0; 4]) {
            continue;
        }
        line.fill([0; 4]);
        for (slot, pixel) in line.iter_mut().skip(margin).zip(source) {
            *slot = *pixel;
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
        for (pixel, slot) in targets.zip(line.iter().skip(margin).take(len)) {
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
