use super::filter::last_uses;
use super::group::LayerSource;
use crate::scene::{
    Bounds, Extent, Filter, FilterAreas, FilterEffect, FilterInput, Item, Transform, blur_reach,
    clipped, grown, intersect, items_bounds, moved, union,
};

const PIXEL_BYTES: f64 = 4.0;
const FILTER_PIXEL_BYTES: f64 = 8.0;
const STRIP_COLUMN_BYTES: f64 = 8.0 * super::STRIP_HEIGHT as f64;
const BLUR_READS_AND_WRITES: f64 = 12.0;

#[derive(Default)]
pub(super) struct Plan {
    pub(super) areas: FilterAreas,
    pub(super) held_bytes: f64,
    pub(super) peak_bytes: f64,
    pub(super) work_bytes: f64,
    pub(super) longest_side: f64,
}

impl Plan {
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
        let drawn = plan
            .areas
            .source
            .map_or(0.0, |area| plan.add(area, PIXEL_BYTES));
        let columns = |area: Bounds| (area[2] - area[0]) * STRIP_COLUMN_BYTES;
        plan.held_bytes = drawn + plan.areas.source.map_or(0.0, columns);
        if source.mask.is_some() {
            let image_and_mask = 2.0 * plan.add(result, PIXEL_BYTES) + columns(result);
            plan.held_bytes = plan.held_bytes.max(image_and_mask);
        }
        if let Some(filter) = source.filter {
            plan.count_steps(filter, drawn, xform);
        }
        plan.peak_bytes = plan.peak_bytes.max(plan.held_bytes);
        Some(plan)
    }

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
            .map(|area| area.map_or(0.0, |area| pixels(area) * FILTER_PIXEL_BYTES))
            .collect();
        for (index, primitive) in filter.primitives.iter().enumerate() {
            let Some(area) = self.areas.results.get(index).copied().flatten() else {
                continue;
            };
            let area = work_area(&primitive.effect, area, &self.areas, xform);
            let bytes = self.add(area, FILTER_PIXEL_BYTES);
            self.peak_bytes = self.peak_bytes.max(source + kept + 2.0 * bytes);
            let passes = match primitive.effect {
                FilterEffect::Blur(..) => BLUR_READS_AND_WRITES,
                _ => primitive.effect.inputs().len() as f64,
            };
            self.work_bytes += passes * bytes;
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
        self.longest_side = self
            .longest_side
            .max(area[2] - area[0])
            .max(area[3] - area[1]);
        self.work_bytes += bytes;
        bytes
    }
}

fn read_area(effect: &FilterEffect, area: Bounds, xform: Transform) -> Bounds {
    match effect {
        FilterEffect::Blur(_, deviation) => {
            grown(area, blur_reach(xform.ellipse_half_extents(*deviation)))
        }
        FilterEffect::Offset(_, by) => moved(area, xform.map_direction(*by).map(|v| -v.round())),
        _ => area,
    }
}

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

#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    pub(crate) by_layers: f64,
    pub(crate) in_stream: bool,
}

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
                let by_layers = drawn.by_layers + f64::from(u8::from(drawn.in_stream));
                let in_stream = drawn.in_stream && filter.has_source_on_top();
                (
                    by_layers,
                    Drawn {
                        by_layers,
                        in_stream,
                    },
                )
            }
            None => (drawn.by_layers, drawn),
        };
        let of = |items: &[Item], area: Option<Bounds>| {
            area.map_or(0.0, |area| layers_work(items, xform, area, inside, share))
        };
        let mask = group.mask.as_ref();
        plan.work_bytes * own * share(&plan, levels(source))
            + of(&group.items, plan.areas.source)
            + mask.map_or(0.0, |mask| of(&mask.items, plan.areas.last()))
    });
    work.sum()
}

pub(super) fn levels(source: LayerSource<'_>) -> usize {
    let mask = source.mask.map_or(&[][..], |mask| &mask.items);
    let inside = source.items.iter().chain(mask).map(|item| match item {
        Item::Group(group) => levels(group.into()),
        _ => 0,
    });
    1 + inside.max().unwrap_or(0)
}
