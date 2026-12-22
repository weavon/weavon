use std::sync::Arc;

use super::{ClipPath, Color, Item, Transform};
use crate::stroke_font::fallback_text_advance;
use crate::svg_path::{path_bounds, transform_seg};

pub(crate) type Bounds = [f64; 4];

/// Items that are drawn as one image, which then gets the effects of the
/// group. The filter comes first, then the clip, the mask and the opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The content in painter's order, in scene coordinates.
    pub items: Vec<Item>,
    /// Optional filter on the content.
    pub filter: Option<Filter>,
    /// Clip paths in scene coordinates.
    pub clip: Option<Arc<[ClipPath]>>,
    /// Optional mask on the content.
    pub mask: Option<Mask>,
    /// Opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f64,
}

/// A drawing whose pixels scale the alpha channel of a [`Group`].
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// The drawing, in scene coordinates.
    pub items: Vec<Item>,
    /// The channel that gives the mask value.
    pub kind: MaskKind,
}

/// The channel of a [`Mask`] that scales the alpha of the masked group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskKind {
    /// The luminance of the color times the alpha.
    #[default]
    Luminance,
    /// The alpha alone.
    Alpha,
}

/// A chain of filter primitives. The last primitive gives the result.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    /// The filter region as `[x, y, width, height]`, in the user space of the element.
    pub region: [f64; 4],
    /// Maps the user space of the element to scene coordinates.
    pub transform: Transform,
    /// The primitives in evaluation order.
    pub primitives: Vec<FilterPrimitive>,
}

/// One step of a [`Filter`]. Its lengths are in the user space of the filter.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterPrimitive {
    /// The operation and its inputs.
    pub effect: FilterEffect,
    /// Whether the operation uses linear RGB values, and not sRGB values.
    pub linear_rgb: bool,
    /// The optional subregion `[x, y, width, height]` outside which the result is clear.
    pub region: Option<[f64; 4]>,
}

/// The image that a filter primitive reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterInput {
    /// The content of the group.
    SourceGraphic,
    /// The alpha channel of the content, with black as its color.
    SourceAlpha,
    /// The result of the primitive with this index.
    Result(usize),
}

/// The operation of a filter primitive.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterEffect {
    /// Gaussian blur with one standard deviation for each axis.
    Blur(FilterInput, [f64; 2]),
    /// Moves the input by `[dx, dy]`.
    Offset(FilterInput, [f64; 2]),
    /// Multiplies each color `[r, g, b, a, 1]` by a matrix of 4 rows and 5 columns.
    ColorMatrix(FilterInput, [f64; 20]),
    /// Fills the region with one color.
    Flood(Color),
    /// Combines `input` with `backdrop`.
    Composite {
        /// The upper image (`in`).
        input: FilterInput,
        /// The lower image (`in2`).
        backdrop: FilterInput,
        /// The Porter-Duff or arithmetic operator.
        operator: CompositeOperator,
    },
    /// Draws the inputs over each other, the first one at the bottom.
    Merge(Vec<FilterInput>),
}

/// The operator of [`FilterEffect::Composite`]. [`FilterEffect::Merge`] does `over`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CompositeOperator {
    /// The input where the backdrop is opaque.
    In,
    /// The input where the backdrop is clear.
    Out,
    /// The input over the backdrop, inside the backdrop.
    Atop,
    /// The parts that only one of the two images covers.
    Xor,
    /// The sum of the two images.
    Lighter,
    /// `k1 * in * in2 + k2 * in + k3 * in2 + k4` for each channel.
    Arithmetic([f64; 4]),
}

impl FilterEffect {
    pub(crate) fn inputs(&self) -> Vec<FilterInput> {
        match self {
            Self::Blur(input, _) | Self::Offset(input, _) | Self::ColorMatrix(input, _) => {
                vec![*input]
            }
            Self::Flood(_) => Vec::new(),
            Self::Composite {
                input, backdrop, ..
            } => vec![*input, *backdrop],
            Self::Merge(inputs) => inputs.clone(),
        }
    }

    /// Whether the result can have color where each input is clear.
    fn colors_clear_pixels(&self) -> bool {
        match self {
            Self::Flood(_) => true,
            Self::ColorMatrix(_, matrix) => matrix[19] > 0.0,
            Self::Composite {
                operator: CompositeOperator::Arithmetic([.., constant]),
                ..
            } => *constant > 0.0,
            _ => false,
        }
    }
}

/// One area for the source of a filter, and one for the result of each primitive.
#[derive(Default)]
pub(crate) struct FilterAreas {
    pub(crate) source: Option<Bounds>,
    pub(crate) results: Vec<Option<Bounds>>,
}

impl FilterAreas {
    pub(crate) fn of(&self, input: FilterInput) -> Option<Bounds> {
        match input {
            FilterInput::Result(index) => self.results.get(index).copied().flatten(),
            FilterInput::SourceGraphic | FilterInput::SourceAlpha => self.source,
        }
    }

    /// The area of the last result, or of the source of a filter without primitives.
    pub(crate) fn last(&self) -> Option<Bounds> {
        self.results.last().copied().unwrap_or(self.source)
    }
}

impl Filter {
    /// Whether the last step draws the content over the other results, as a shadow does.
    pub(crate) fn has_source_on_top(&self) -> bool {
        self.primitives.last().is_some_and(|last| {
            let FilterEffect::Merge(inputs) = &last.effect else {
                return false;
            };
            last.region.is_none() && inputs.last() == Some(&FilterInput::SourceGraphic)
        })
    }

    /// The areas that can have color when the content has color only in `source`.
    /// `xform` maps scene coordinates to the space of the areas.
    pub(crate) fn ink(&self, source: Option<Bounds>, xform: Transform) -> FilterAreas {
        let xform = xform.multiply(self.transform);
        let region = rect_bounds(self.region, xform);
        let both = |a: Option<Bounds>, b: Option<Bounds>| intersect(a?, b?);
        let mut ink = FilterAreas {
            source: both(source, region),
            results: Vec::with_capacity(self.primitives.len()),
        };
        for primitive in &self.primitives {
            let limit = match primitive.region {
                Some(part) => both(rect_bounds(part, xform), region),
                None => region,
            };
            let area = match &primitive.effect {
                effect if effect.colors_clear_pixels() => region,
                FilterEffect::Blur(input, deviation) => ink
                    .of(*input)
                    .map(|area| grown(area, blur_reach(xform.axis_lengths(*deviation)))),
                // The pixels move by a whole number.
                FilterEffect::Offset(input, by) => ink
                    .of(*input)
                    .map(|area| grown(moved(area, xform.turn(*by)), [0.5; 2])),
                FilterEffect::Composite {
                    input,
                    backdrop,
                    operator: CompositeOperator::In,
                } => both(ink.of(*input), ink.of(*backdrop)),
                effect => effect
                    .inputs()
                    .into_iter()
                    .fold(None, |area, input| union(area, ink.of(input))),
            };
            ink.results.push(both(area, limit));
        }
        ink
    }
}

/// How far a blur with this standard deviation in pixels spreads color. It is
/// never less than what the kernels of the rasterizer do.
pub(crate) fn blur_reach(deviation: [f64; 2]) -> [f64; 2] {
    deviation.map(|deviation| 3.0 * deviation + 2.0)
}

pub(crate) fn grown([x0, y0, x1, y1]: Bounds, [x, y]: [f64; 2]) -> Bounds {
    [x0 - x, y0 - y, x1 + x, y1 + y]
}

pub(crate) fn moved([x0, y0, x1, y1]: Bounds, [x, y]: [f64; 2]) -> Bounds {
    [x0 + x, y0 + y, x1 + x, y1 + y]
}

/// The part of `area` that the clip paths show.
pub(crate) fn clipped(
    area: Bounds,
    clips: Option<&[ClipPath]>,
    xform: Transform,
) -> Option<Bounds> {
    let clips = clips.unwrap_or_default();
    clips.iter().try_fold(area, |area, clip| {
        intersect(area, clip_bounds(clip, xform)?)
    })
}

pub(crate) fn rect_bounds([x, y, w, h]: [f64; 4], xform: Transform) -> Option<Bounds> {
    let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    path_bounds(&corners.map(|(x, y)| {
        let (x, y) = xform.apply(x, y);
        super::PathSeg::LineTo(x, y)
    }))
}

pub(crate) fn union(a: Option<Bounds>, b: Option<Bounds>) -> Option<Bounds> {
    match (a, b) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (a, b) => a.or(b),
    }
}

pub(crate) fn intersect(a: Bounds, b: Bounds) -> Option<Bounds> {
    let [x0, y0, x1, y1] = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

fn clip_bounds(clip: &ClipPath, xform: Transform) -> Option<Bounds> {
    let xform = xform.multiply(clip.transform);
    clip.paths.iter().fold(None, |bounds, (segs, _)| {
        union(bounds, segs_bounds(segs, xform))
    })
}

fn segs_bounds(segs: &[super::PathSeg], xform: Transform) -> Option<Bounds> {
    segs.iter().fold(None, |bounds, seg| {
        union(bounds, path_bounds(&[transform_seg(*seg, xform)]))
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Extent {
    /// The fill geometry, as the SVG object bounding box needs it.
    Geometry,
    Ink,
}

pub(crate) fn items_bounds(items: &[Item], xform: Transform, extent: Extent) -> Option<Bounds> {
    items.iter().fold(None, |bounds, item| {
        union(bounds, item_bounds(item, xform, extent))
    })
}

fn item_bounds(item: &Item, xform: Transform, extent: Extent) -> Option<Bounds> {
    match item {
        Item::Path {
            segs,
            stroke,
            transform,
            ..
        } => {
            let xform = xform.multiply(*transform);
            match stroke {
                Some(stroke) if extent == Extent::Ink => {
                    rect_bounds(stroked_rect(path_bounds(segs)?, stroke), xform)
                }
                _ => segs_bounds(segs, xform),
            }
        }
        Item::Text(text) => {
            let run = text_run(&text.text, text.font_size, extent);
            let x = text.anchor.start_x(text.x, run.advance);
            rect_bounds(run.rect(x, text.y), xform.multiply(text.transform))
        }
        Item::TextChunk(chunk) => {
            let runs = chunk.spans.iter().map(|span| {
                let run = text_run(&span.text, span.font_size, extent);
                (span.dx, span.y_offset, run)
            });
            let total = runs.clone().map(|(dx, _, run)| dx + run.advance).sum();
            let mut x = chunk.anchor.start_x(chunk.x, total);
            runs.fold(None, |bounds, (dx, dy, run)| {
                let rect = run.rect(x + dx, chunk.y + dy);
                x += dx + run.advance;
                union(bounds, rect_bounds(rect, xform.multiply(chunk.transform)))
            })
        }
        Item::Image {
            x,
            y,
            width,
            height,
            transform,
            ..
        } => rect_bounds([*x, *y, *width, *height], xform.multiply(*transform)),
        Item::Group(group) => match &group.filter {
            Some(filter) if extent == Extent::Ink => {
                let source = items_bounds(&group.items, xform, extent);
                filter.ink(source, xform).last()
            }
            _ => items_bounds(&group.items, xform, extent),
        },
    }
}

pub(crate) fn stroked_rect([x0, y0, x1, y1]: Bounds, stroke: &super::Stroke) -> [f64; 4] {
    let reach = 0.5 * stroke.width * stroke.miter_limit.max(std::f64::consts::SQRT_2);
    [
        x0 - reach,
        y0 - reach,
        x1 - x0 + 2.0 * reach,
        y1 - y0 + 2.0 * reach,
    ]
}

struct TextExtent {
    advance: f64,
    em: f64,
    margin: f64,
}

impl TextExtent {
    fn rect(&self, x: f64, baseline: f64) -> [f64; 4] {
        [
            x - self.margin,
            baseline - 0.8 * self.em - self.margin,
            self.advance + 2.0 * self.margin,
            self.em + 2.0 * self.margin,
        ]
    }
}

/// The font that draws the text is not known here, so [`Extent::Ink`] allows
/// one em more for each character on both sides.
fn text_run(text: &str, font_size: f64, extent: Extent) -> TextExtent {
    TextExtent {
        advance: fallback_text_advance(text, font_size),
        em: font_size,
        margin: match extent {
            Extent::Geometry => 0.0,
            Extent::Ink => font_size * (1 + text.chars().count()) as f64,
        },
    }
}
