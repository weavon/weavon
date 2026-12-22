use super::filter::last_uses;
use super::group::LayerSource;
use crate::scene::{
    Bounds, Extent, Filter, FilterAreas, FilterEffect, FilterInput, Item, Transform, blur_reach,
    clipped, grown, intersect, items_bounds, moved, union,
};

/// The bytes of one pixel of a layer.
const PIXEL: f64 = 4.0;

/// The bytes of one pixel while a filter runs.
const FILTER_PIXEL: f64 = 8.0;

/// The rasterizer keeps this many bytes for each column while it draws items.
const COLUMN: f64 = 8.0 * super::STRIP_HEIGHT as f64;

/// The six passes of a blur read and write each pixel.
const BLUR_PASSES: f64 = 12.0;

/// The pixels that a layer and each step of its filter have, and their cost in
/// bytes. All areas have whole pixels of one grid.
#[derive(Default)]
pub(super) struct Plan {
    pub(super) areas: FilterAreas,
    /// The memory in use while the items of the layer or of its mask are drawn.
    pub(super) held: f64,
    /// The largest memory that is in use at one time.
    pub(super) peak: f64,
    /// The sum of what all steps read and write.
    pub(super) work: f64,
    /// The longest side of an area.
    pub(super) side: f64,
}

impl Plan {
    /// Returns `None` when `visible` shows no part of the layer. `ink` has the
    /// items of the layer, and `xform` maps scene coordinates to pixels.
    pub(super) fn new(
        source: LayerSource<'_>,
        ink: Option<Bounds>,
        xform: Transform,
        visible: Bounds,
    ) -> Option<Self> {
        let mut plan = Self::default();
        match source.filter {
            Some(filter) => plan.need(filter, ink, xform, visible),
            None => plan.areas.source = whole_pixels(intersect(ink?, visible)?),
        }
        let result = plan.areas.last()?;
        let drawn = plan.areas.source.map_or(0.0, |area| plan.add(area, PIXEL));
        let columns = |area: Bounds| (area[2] - area[0]) * COLUMN;
        plan.held = drawn + plan.areas.source.map_or(0.0, columns);
        if source.mask.is_some() {
            let image_and_mask = 2.0 * plan.add(result, PIXEL) + columns(result);
            plan.held = plan.held.max(image_and_mask);
        }
        if let Some(filter) = source.filter {
            plan.count_steps(filter, drawn, xform);
        }
        plan.peak = plan.peak.max(plan.held);
        Some(plan)
    }

    /// Finds the pixels of each step that `visible` needs, from the last step back.
    fn need(&mut self, filter: &Filter, ink: Option<Bounds>, xform: Transform, visible: Bounds) {
        let ink = filter.ink(ink, xform);
        let xform = xform.multiply(filter.transform);
        let mut source = None;
        let mut results = vec![None; ink.results.len()];
        match results.last_mut() {
            Some(last) => *last = Some(visible),
            None => source = Some(visible),
        }
        for (index, primitive) in filter.primitives.iter().enumerate().rev() {
            let has_ink = ink.results.get(index).copied().flatten();
            let Some(slot) = results.get_mut(index) else {
                continue;
            };
            *slot = slot
                .zip(has_ink)
                .and_then(|(area, ink)| whole_pixels(intersect(area, ink)?));
            let Some(area) = *slot else {
                continue;
            };
            let read = read_area(&primitive.effect, area, xform);
            for input in primitive.effect.inputs() {
                let slot = match input {
                    FilterInput::Result(earlier) => match results.get_mut(earlier) {
                        Some(slot) if earlier < index => slot,
                        _ => continue,
                    },
                    FilterInput::SourceGraphic | FilterInput::SourceAlpha => &mut source,
                };
                let needed = ink.of(input).and_then(|ink| intersect(read, ink));
                *slot = union(*slot, needed);
            }
        }
        let needed = source.zip(ink.source);
        self.areas = FilterAreas {
            source: needed.and_then(|(area, ink)| whole_pixels(intersect(area, ink)?)),
            results,
        };
    }

    fn count_steps(&mut self, filter: &Filter, source: f64, xform: Transform) {
        let xform = xform.multiply(filter.transform);
        let last_uses = last_uses(&filter.primitives);
        let mut kept = 0.0;
        let sizes: Vec<f64> = (self.areas.results.iter())
            .map(|area| area.map_or(0.0, |area| pixels(area) * FILTER_PIXEL))
            .collect();
        for (index, primitive) in filter.primitives.iter().enumerate() {
            let Some(area) = self.areas.results.get(index).copied().flatten() else {
                continue;
            };
            let area = work_area(&primitive.effect, area, &self.areas, xform);
            let bytes = self.add(area, FILTER_PIXEL);
            self.peak = self.peak.max(source + kept + 2.0 * bytes);
            let passes = match primitive.effect {
                FilterEffect::Blur(..) => BLUR_PASSES,
                _ => primitive.effect.inputs().len() as f64,
            };
            self.work += passes * bytes;
            let ends = last_uses.iter().zip(&sizes).take(index);
            let ended: f64 = ends
                .filter(|(last, _)| **last == index)
                .map(|(_, bytes)| bytes)
                .sum();
            kept += sizes.get(index).copied().unwrap_or(0.0) - ended;
        }
    }

    fn add(&mut self, area: Bounds, pixel: f64) -> f64 {
        let bytes = pixels(area) * pixel;
        self.side = self.side.max(area[2] - area[0]).max(area[3] - area[1]);
        self.work += bytes;
        bytes
    }
}

/// The part of the inputs that `area` of the result needs.
fn read_area(effect: &FilterEffect, area: Bounds, xform: Transform) -> Bounds {
    match effect {
        FilterEffect::Blur(_, deviation) => grown(area, blur_reach(xform.axis_lengths(*deviation))),
        FilterEffect::Offset(_, by) => moved(area, xform.turn(*by).map(|v| -v.round())),
        _ => area,
    }
}

/// The pixels of the buffer that `effect` changes to get `area` of its result.
pub(super) fn work_area(
    effect: &FilterEffect,
    area: Bounds,
    areas: &FilterAreas,
    xform: Transform,
) -> Bounds {
    let read = read_area(effect, area, xform);
    match effect {
        FilterEffect::Blur(input, _) => {
            let input = areas.of(*input).and_then(|input| intersect(read, input));
            let both = union(Some(area), input).unwrap_or(area);
            whole_pixels(both).unwrap_or(both)
        }
        _ => read,
    }
}

fn whole_pixels([x0, y0, x1, y1]: Bounds) -> Option<Bounds> {
    let area = [x0.floor(), y0.floor(), x1.ceil(), y1.ceil()];
    let is_area = area.iter().all(|v| v.is_finite()) && area[0] < area[2] && area[1] < area[3];
    is_area.then_some(area)
}

fn pixels([x0, y0, x1, y1]: Bounds) -> f64 {
    (x1 - x0) * (y1 - y0)
}

/// Who draws the layers of a list of items.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    /// How many layers around the items draw them.
    pub(crate) times: f64,
    /// Whether a PDF stream also draws them. It has a form, and no layer, for a
    /// group without a filter.
    pub(crate) in_stream: bool,
}

/// The sum of the work of the layers of `items`. `share` returns the part of
/// its pixels that a layer can have.
pub(super) fn layers_work(
    items: &[Item],
    xform: Transform,
    visible: Bounds,
    drawn: Drawn,
    share: &impl Fn(&Plan, usize) -> f64,
) -> f64 {
    let groups = items.iter().filter_map(|item| match item {
        Item::Group(group) if group.opacity > 0.0 => Some(group),
        _ => None,
    });
    let work = groups.map(|group| {
        let source = LayerSource::from(group);
        let ink = items_bounds(source.items, xform, Extent::Ink);
        let visible = clipped(visible, source.clip, xform);
        let Some(plan) = visible.and_then(|visible| Plan::new(source, ink, xform, visible)) else {
            return 0.0;
        };
        let (own, inside) = match &group.filter {
            Some(filter) => {
                let times = drawn.times + f64::from(u8::from(drawn.in_stream));
                let in_stream = drawn.in_stream && filter.has_source_on_top();
                (times, Drawn { times, in_stream })
            }
            None => (drawn.times, drawn),
        };
        let of = |items: &[Item], area: Option<Bounds>| {
            area.map_or(0.0, |area| layers_work(items, xform, area, inside, share))
        };
        let mask = group.mask.as_ref();
        plan.work * own * share(&plan, levels(source))
            + of(&group.items, plan.areas.source)
            + mask.map_or(0.0, |mask| of(&mask.items, plan.areas.last()))
    });
    work.sum()
}

/// The number of layers that are in memory while the innermost one is drawn.
pub(super) fn levels(source: LayerSource<'_>) -> usize {
    let mask = source.mask.map_or(&[][..], |mask| &mask.items);
    let inside = source.items.iter().chain(mask).map(|item| match item {
        Item::Group(group) => levels(group.into()),
        _ => 0,
    });
    1 + inside.max().unwrap_or(0)
}
