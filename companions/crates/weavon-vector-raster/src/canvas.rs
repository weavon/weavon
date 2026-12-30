use super::*;
use crate::blend::{mix, mul};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskMode {
    Alpha,
    Luminosity,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Group {
    pub isolated: bool,
    pub knockout: bool,
}

#[derive(Default)]
struct Layer {
    rgba: Vec<u8>,
    masks: Vec<Mask>,
    shape: Vec<u8>,
    alpha: Vec<u8>,
    options: Group,
    initial: Option<usize>,
}
/// Device pixels are premultiplied RGBA8 in row order, starting at the top left.
pub struct Canvas {
    w: usize,
    h: usize,
    layer: Layer,
    stack: Vec<Layer>,
}
fn get(data: &[u8], i: usize) -> [u8; 4] {
    let p = &data[4 * i..];
    [p[0], p[1], p[2], p[3]]
}
impl Canvas {
    pub fn new(width: u32, height: u32, f: &mut Fuel) -> Result<Self> {
        let (w, h) = dimensions(width, height)?;
        Ok(Self {
            w,
            h,
            layer: Layer {
                rgba: sized(4 * w * h, 0, f)?,
                ..Layer::default()
            },
            stack: Vec::new(),
        })
    }
    pub fn size(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }
    pub(crate) fn group_open(&self) -> bool {
        !self.stack.is_empty()
    }
    /// Premultiplied pixels of the current layer, including any open group.
    pub fn pixels(&self) -> &[u8] {
        &self.layer.rgba
    }
    pub fn pixel(&self, x: usize, y: usize) -> Option<[u8; 4]> {
        (x < self.w && y < self.h).then(|| get(self.pixels(), self.w * y + x))
    }
    /// Consume the canvas and return only its current layer.
    pub fn into_pixels(self) -> Vec<u8> {
        self.layer.rgba
    }
    pub fn fill(
        &mut self,
        path: &[Command],
        matrix: Affine,
        rule: FillRule,
        paint: Paint<'_>,
        comp: Composite,
        f: &mut Fuel,
    ) -> Result<()> {
        let mask = Mask::fill(self.size(), path, matrix, rule, f)?;
        self.paint(&mask, paint, comp, f)
    }
    pub fn stroke(
        &mut self,
        path: &[Command],
        matrix: Affine,
        stroke: Stroke<'_>,
        paint: Paint<'_>,
        comp: Composite,
        f: &mut Fuel,
    ) -> Result<()> {
        let mask = Mask::stroke(self.size(), path, matrix, stroke, f)?;
        self.paint(&mask, paint, comp, f)
    }
    pub fn paint(
        &mut self,
        mask: &Mask,
        paint: Paint<'_>,
        comp: Composite,
        f: &mut Fuel,
    ) -> Result<()> {
        self.paint_mask::<false>(mask, paint, comp, f)
    }
    /// Interpolate gradient colors independently of alpha, as in SVG.
    /// The canvas still stores premultiplied pixels. Other paints are unchanged.
    pub fn paint_straight_alpha(
        &mut self,
        mask: &Mask,
        paint: Paint<'_>,
        comp: Composite,
        f: &mut Fuel,
    ) -> Result<()> {
        self.paint_mask::<true>(mask, paint, comp, f)
    }
    fn paint_mask<const STRAIGHT: bool>(
        &mut self,
        mask: &Mask,
        paint: Paint<'_>,
        comp: Composite,
        f: &mut Fuel,
    ) -> Result<()> {
        let cost = paint.cost(f)?;
        let intersection = Mask::intersection(Some(mask), &self.layer.masks, f)?;
        let region = intersection.as_ref().unwrap_or(mask);
        self.charge(region.data.len(), cost, f)?;
        for (left, y, row) in region.rows() {
            if y >= self.h || left >= self.w {
                continue;
            }
            for (j, &coverage) in row.iter().take(self.w - left).enumerate() {
                if coverage == 0 {
                    continue;
                }
                let x = left + j;
                let coverage = if mask.soft && intersection.is_some() {
                    mul(coverage, mask.at(x, y))
                } else {
                    coverage
                };
                let p = Point(x as f64 + 0.5, y as f64 + 0.5);
                self.plot(
                    y * self.w + x,
                    coverage,
                    paint.pixel::<STRAIGHT>(p),
                    comp,
                    intersection.is_some(),
                );
            }
        }
        Ok(())
    }
    fn charge(&self, n: usize, cost: usize, f: &mut Fuel) -> Result<()> {
        let per = cost
            .checked_add(self.layer.masks.len())
            .ok_or(BudgetError::Overflow)?;
        f.step(n.checked_mul(per).ok_or(BudgetError::Overflow)?)?;
        Ok(())
    }
    fn plot(&mut self, i: usize, mut shape: u8, src: [u8; 4], mut comp: Composite, clipped: bool) {
        for mask in &self.layer.masks {
            if clipped && !mask.soft {
                continue;
            }
            let value = mask.at(i % self.w, i / self.w);
            if mask.soft {
                comp.opacity = mul(comp.opacity, value);
            } else {
                shape = mul(shape, value);
            }
        }
        if shape == 0 {
            return;
        }
        let current = get(&self.layer.rgba, i);
        let base = self.backdrop().map_or([0; 4], |rgba| get(rgba, i));
        let result = mix(current, comp.apply(base, src), shape);
        self.layer.rgba[4 * i..4 * i + 4].copy_from_slice(&result);
        if !self.stack.is_empty() {
            let old = self.layer.shape[i];
            self.layer.shape[i] = shape + mul(old, 255 - shape);
            let a = self.layer.alpha[i];
            let back = if self.layer.options.knockout { 0 } else { a };
            let next = comp.apply([0, 0, 0, back], src)[3];
            self.layer.alpha[i] = mul(next, shape).saturating_add(mul(a, 255 - shape));
        }
    }
    fn backdrop(&self) -> Option<&[u8]> {
        if self.layer.options.knockout {
            self.layer
                .initial
                .map(|index| self.stack[index].rgba.as_slice())
        } else {
            Some(self.pixels())
        }
    }
    pub fn push_clip(
        &mut self,
        path: &[Command],
        matrix: Affine,
        rule: FillRule,
        f: &mut Fuel,
    ) -> Result<()> {
        let mask = Mask::fill(self.size(), path, matrix, rule, f)?;
        self.push_mask(mask, f)
    }
    pub fn push_mask(&mut self, mask: Mask, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        push(&mut self.layer.masks, mask, f)
    }
    pub fn pop_mask(&mut self) -> Result<()> {
        self.layer.masks.pop().map(|_| ()).ok_or(Error::State)
    }
    pub fn soft_mask(&self, mode: MaskMode, f: &mut Fuel) -> Result<Mask> {
        let mut data = sized(self.w * self.h, 0, f)?;
        for (v, p) in data.iter_mut().zip(self.pixels().as_chunks::<4>().0) {
            *v = match mode {
                MaskMode::Alpha => p[3],
                MaskMode::Luminosity => {
                    ((30 * u16::from(p[0]) + 59 * u16::from(p[1]) + 11 * u16::from(p[2]) + 50)
                        / 100) as u8
                }
            };
        }
        Ok(Mask::soft(self.w, data))
    }
    /// A group inherits the parent's clipping when it is composited back.
    pub fn begin_group(&mut self, options: Group, f: &mut Fuel) -> Result<()> {
        if self.stack.len() >= 64 {
            return Err(BudgetError::DepthExceeded.into());
        }
        let n = self.w * self.h;
        let mut child = Layer {
            rgba: sized(4 * n, 0, f)?,
            shape: sized(n, 0, f)?,
            alpha: sized(n, 0, f)?,
            options,
            ..Layer::default()
        };
        if !options.isolated
            && let Some(rgba) = self.backdrop()
        {
            child.rgba.copy_from_slice(rgba);
            child.initial = if self.layer.options.knockout {
                self.layer.initial
            } else {
                Some(self.stack.len())
            };
        }
        push(&mut self.stack, Layer::default(), f)?;
        let top = self.stack.last_mut().ok_or(Error::State)?;
        *top = core::mem::replace(&mut self.layer, child);
        Ok(())
    }
    pub fn end_group(&mut self, comp: Composite, f: &mut Fuel) -> Result<()> {
        let parent = self.stack.last().ok_or(Error::State)?;
        let n = self.w * self.h;
        f.step(
            n.checked_mul(parent.masks.len() + 1)
                .ok_or(BudgetError::Overflow)?,
        )?;
        let clips = Mask::intersection(None, &parent.masks, f)?;
        let parent = self.stack.pop().ok_or(Error::State)?;
        let child = core::mem::replace(&mut self.layer, parent);
        for (i, &shape) in child.shape.iter().enumerate() {
            if shape == 0 {
                continue;
            }
            let mut src = get(&child.rgba, i);
            let alpha = if child.options.isolated {
                src[3]
            } else {
                child.alpha[i]
            };
            let backdrop = self.backdrop().map_or([0; 4], |rgba| get(rgba, i));
            for j in 0..3 {
                if !child.options.isolated {
                    src[j] = src[j].saturating_sub(mul(backdrop[j], 255 - alpha));
                }
                src[j] = src[j].min(alpha);
            }
            src[3] = alpha;
            if shape != 255 {
                for c in &mut src {
                    *c = ((u32::from(*c) * 255 + u32::from(shape) / 2) / u32::from(shape)).min(255)
                        as u8;
                }
            }
            let coverage = clips
                .as_ref()
                .map_or(shape, |mask| mul(shape, mask.at(i % self.w, i / self.w)));
            self.plot(i, coverage, src, comp, clips.is_some());
        }
        Ok(())
    }
}
