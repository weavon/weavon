//! Edge waypoints for the layered layout.

use super::Item;
use super::coordinate::Grid;
use crate::StrResult;
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::Endpoint;
use crate::diagrams::metrics::Metrics;
use weavon_ast::SortCold as _;

/// The bend points of each edge, in edge direction. An edge goes straight
/// through a rank that it only passes, so it does not touch the nodes there.
pub(super) fn edge_middle(
    chains: &[Vec<(usize, usize)>],
    reversed: &[bool],
    grid: &Grid,
) -> Vec<Vec<(f64, f64)>> {
    chains
        .iter()
        .zip(reversed)
        .map(|(chain, &backward)| {
            let mut middle: Vec<(f64, f64)> = chain
                .iter()
                .skip(1)
                .take(chain.len().saturating_sub(2))
                .flat_map(|&(layer, slot)| {
                    let (along, across) = grid.centers[layer][slot];
                    let half = grid.thickness[layer] / 2.0;
                    [(along, across - half), (along, across + half)]
                })
                .map(|point| grid.to_xy(point))
                .collect();
            if backward {
                middle.reverse();
            }
            middle
        })
        .collect()
}

/// A waypoint in the internal coordinates of [`Grid`].
type Point = (f64, f64);

/// The inputs of the orthogonal router.
pub(super) struct OrthogonalInput<'a> {
    pub(super) chains: &'a [Vec<(usize, usize)>],
    pub(super) reversed: &'a [bool],
    pub(super) edges: &'a [(Endpoint, Endpoint)],
    pub(super) node_center: &'a [(f64, f64)],
    pub(super) sizes: &'a [(f64, f64)],
    pub(super) group_boxes: &'a [Option<(f64, f64, f64, f64)>],
    pub(super) layers: &'a [Vec<Item>],
    pub(super) grid: &'a Grid,
    pub(super) metrics: &'a Metrics,
    pub(super) budget: &'a Budget,
}

/// The endpoints of one edge on one side of a node, for port assignment.
#[derive(Clone, Copy)]
struct PortEntry {
    edge: usize,
    from: bool,
    other: f64,
    other_side: usize,
    extent: f64,
}

/// A horizontal run at a rank boundary, for channel lane assignment.
struct BoundaryRun {
    edge: usize,
    slot: u8,
    source: f64,
    target: f64,
}

/// The lanes of one horizontal run on its source and target sides.
#[derive(Clone, Copy)]
struct ChannelLane {
    source: f64,
    target: f64,
    split: Option<f64>,
}

type ChannelLanes = Vec<Option<ChannelLane>>;

impl ChannelLane {
    fn single(at: f64) -> Self {
        Self {
            source: at,
            target: at,
            split: None,
        }
    }
}

/// The orthogonal waypoints of each edge, in edge direction.
///
/// Each edge leaves its own port on the node side, turns in the channel
/// after the first rank and enters the target at its own port. A long edge
/// keeps one lateral lane through the intermediate ranks instead of
/// following the virtual points of each rank, so its run stays straight.
/// Parallel runs at one rank boundary take separate lanes in the channel.
pub(super) fn orthogonal_edge_middle(input: &OrthogonalInput<'_>) -> StrResult<Vec<Vec<Point>>> {
    let mut router = Router::new(input);
    router.assign_ports();
    let lanes = router.long_lanes()?;
    let (first_channel, last_channel) = router.channels(&lanes)?;
    Ok(router.waypoints(&lanes, &first_channel, &last_channel))
}

/// The state of one orthogonal routing pass.
struct Router<'a, 'b> {
    input: &'a OrthogonalInput<'b>,
    from_at: Vec<Option<(f64, f64)>>,
    to_at: Vec<Option<(f64, f64)>>,
    from_port: Vec<f64>,
    to_port: Vec<f64>,
}

impl<'a, 'b> Router<'a, 'b> {
    fn new(input: &'a OrthogonalInput<'b>) -> Self {
        let horizontal = input.grid.direction.horizontal();
        let lateral = |center: (f64, f64)| if horizontal { center.1 } else { center.0 };
        let lateral_span = |size: (f64, f64)| if horizontal { size.1 } else { size.0 };
        let count = input.chains.len();
        let mut from_at = vec![None; count];
        let mut to_at = vec![None; count];
        for (index, &(from, to)) in input.edges.iter().enumerate() {
            from_at[index] = endpoint_geometry(from, input, lateral, lateral_span);
            to_at[index] = endpoint_geometry(to, input, lateral, lateral_span);
        }
        Self {
            input,
            from_at,
            to_at,
            from_port: vec![0.0; count],
            to_port: vec![0.0; count],
        }
    }

    /// Gives each edge a port on each present side of its node.
    fn assign_ports(&mut self) {
        let input = self.input;
        let nodes = input.node_center.len();
        let side = |end: Endpoint, after: bool| {
            let id = match end {
                Endpoint::Node(i) => i,
                Endpoint::Group(i) => nodes + i,
            };
            2 * id + usize::from(after)
        };
        let mut sides = vec![Vec::new(); 2 * (nodes + input.group_boxes.len())];
        for (index, chain) in input.chains.iter().enumerate() {
            let (Some(&(first_layer, _)), Some(&(last_layer, _))) = (chain.first(), chain.last())
            else {
                continue;
            };
            if first_layer == last_layer {
                continue;
            }
            let backward = input.reversed.get(index).copied().unwrap_or(false);
            let (Some((from_lat, from_extent)), Some((to_lat, to_extent))) =
                (self.from_at[index], self.to_at[index])
            else {
                continue;
            };
            let Some(&(from, to)) = input.edges.get(index) else {
                continue;
            };
            let source = side(from, !backward);
            let target = side(to, backward);
            sides[source].push(PortEntry {
                edge: index,
                from: true,
                other: to_lat,
                other_side: target,
                extent: from_extent,
            });
            sides[target].push(PortEntry {
                edge: index,
                from: false,
                other: from_lat,
                other_side: source,
                extent: to_extent,
            });
        }
        let base = input.metrics.port_spacing;
        let group_sides = &sides[2 * nodes..];
        let single: Vec<_> = group_sides
            .iter()
            .map(|entries| entries.len() == 1)
            .collect();
        for (side, entries) in sides.iter_mut().enumerate() {
            if entries.is_empty() {
                continue;
            }
            for entry in entries.iter_mut() {
                if entry.other_side >= 2 * nodes && single[entry.other_side - 2 * nodes] {
                    entry.other += base / 2.0;
                }
            }
            entries.sort_cold_by(|a, b| {
                a.other
                    .total_cmp(&b.other)
                    .then(a.edge.cmp(&b.edge))
                    .then(a.from.cmp(&b.from))
            });
            let count = entries.len();
            let span = (count - 1) as f64;
            let step = if count > 1 {
                (base * count as f64).min((entries[0].extent - 16.0).max(0.0)) / span
            } else {
                0.0
            };
            for (rank, entry) in entries.iter().enumerate() {
                let offset = if count == 1 && side >= 2 * nodes {
                    base / 2.0
                } else {
                    (rank as f64 - span / 2.0) * step
                };
                if entry.from {
                    self.from_port[entry.edge] = offset;
                } else {
                    self.to_port[entry.edge] = offset;
                }
            }
        }
    }

    /// Returns the first and last rank, the low and high lateral coordinates,
    /// and the backward direction of one edge.
    fn bounds(
        &self,
        index: usize,
        chain: &[(usize, usize)],
    ) -> Option<(usize, usize, f64, f64, bool)> {
        let (&(first_layer, _), &(last_layer, _)) = (chain.first()?, chain.last()?);
        let (Some((from_lat, _)), Some((to_lat, _))) = (self.from_at[index], self.to_at[index])
        else {
            return None;
        };
        let backward = self.input.reversed.get(index).copied().unwrap_or(false);
        let low = if backward {
            to_lat + self.to_port[index]
        } else {
            from_lat + self.from_port[index]
        };
        let high = if backward {
            from_lat + self.from_port[index]
        } else {
            to_lat + self.to_port[index]
        };
        Some((first_layer, last_layer, low, high, backward))
    }

    /// Gives a long edge one lateral lane through its intermediate ranks.
    fn long_lanes(&self) -> StrResult<Vec<Option<f64>>> {
        let count = self.input.chains.len();
        let clearance = 8.0;
        let lane_gap = 14.0;
        let mut used_lanes: Vec<f64> = Vec::new();
        let mut lanes: Vec<Option<f64>> = vec![None; count];
        for (index, chain) in self.input.chains.iter().enumerate() {
            self.input.budget.step()?;
            let Some((first_layer, last_layer, low, high, _)) = self.bounds(index, chain) else {
                continue;
            };
            if last_layer <= first_layer + 1 {
                continue;
            }
            let mut obstacles: Vec<(f64, f64)> = Vec::new();
            for layer in first_layer + 1..last_layer {
                let Some(items) = self.input.layers.get(layer) else {
                    continue;
                };
                let Some(centers) = self.input.grid.centers.get(layer) else {
                    continue;
                };
                for (item, &center) in items.iter().zip(centers) {
                    if item.node.is_none() {
                        continue;
                    }
                    obstacles.push((
                        center.0 - item.along / 2.0 - clearance,
                        center.0 + item.along / 2.0 + clearance,
                    ));
                }
            }
            let free = |x: f64, used: &[f64]| -> bool {
                !obstacles.iter().any(|&(low, high)| x > low && x < high)
                    && !used.iter().any(|&other| (x - other).abs() < lane_gap)
            };
            let mut chosen = None;
            for candidate in [high, low] {
                if free(candidate, &used_lanes) {
                    chosen = Some(candidate);
                    break;
                }
            }
            if chosen.is_none() {
                let (min_low, max_high) = obstacles.iter().fold(
                    (f64::INFINITY, f64::NEG_INFINITY),
                    |(low, high), &(l, r)| (low.min(l), high.max(r)),
                );
                let (min_low, max_high) = if min_low.is_finite() {
                    (min_low + clearance, max_high - clearance)
                } else {
                    ((low.min(high)), (low.max(high)))
                };
                let mid = (low + high) / 2.0;
                let left = min_low - lane_gap;
                let right = max_high + lane_gap;
                let prefer_left = mid < (min_low + max_high) / 2.0;
                let sides = if prefer_left {
                    [-1.0, 1.0]
                } else {
                    [1.0, -1.0]
                };
                for side in sides {
                    for attempt in 0..=count {
                        self.input.budget.step()?;
                        let step = lane_gap * attempt as f64;
                        let x = if side < 0.0 {
                            left - step
                        } else {
                            right + step
                        };
                        if free(x, &used_lanes) {
                            chosen = Some(x);
                            break;
                        }
                    }
                    if chosen.is_some() {
                        break;
                    }
                }
            }
            if let Some(lane) = chosen {
                used_lanes.push(lane);
                lanes[index] = Some(lane);
            }
        }
        Ok(lanes)
    }

    /// Collects the horizontal runs at each rank boundary and gives each a lane.
    fn channels(&self, lanes: &[Option<f64>]) -> StrResult<(ChannelLanes, ChannelLanes)> {
        let count = self.input.chains.len();
        let mut runs: Vec<Vec<BoundaryRun>> =
            (0..self.input.layers.len()).map(|_| Vec::new()).collect();
        for (index, chain) in self.input.chains.iter().enumerate() {
            self.input.budget.step()?;
            let Some((first_layer, last_layer, low, high, _)) = self.bounds(index, chain) else {
                continue;
            };
            if first_layer == last_layer {
                continue;
            }
            if last_layer == first_layer + 1 {
                if (high - low).abs() > 0.5 {
                    runs[first_layer].push(BoundaryRun {
                        edge: index,
                        slot: 0,
                        source: low,
                        target: high,
                    });
                }
            } else if let Some(lane) = lanes[index] {
                if (lane - low).abs() > 0.5 {
                    runs[first_layer].push(BoundaryRun {
                        edge: index,
                        slot: 0,
                        source: low,
                        target: lane,
                    });
                }
                if (high - lane).abs() > 0.5 {
                    runs[last_layer - 1].push(BoundaryRun {
                        edge: index,
                        slot: 1,
                        source: lane,
                        target: high,
                    });
                }
            }
        }
        let mut first_channel: Vec<Option<ChannelLane>> = vec![None; count];
        let mut last_channel: Vec<Option<ChannelLane>> = vec![None; count];
        for (boundary, list) in runs.iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            let Some((low, high)) = free_channel(self.input, boundary) else {
                continue;
            };
            let gap = (high - low).max(0.0);
            let order = best_run_order(list, self.input.budget)?;
            let mut order_rank = vec![0usize; list.len()];
            for (rank, &position) in order.iter().enumerate() {
                order_rank[position] = rank;
            }
            let mut split = vec![false; list.len()];
            let mut follows: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
            for first in 0..list.len() {
                self.input.budget.step()?;
                for second in first + 1..list.len() {
                    if split[first] || split[second] || !runs_swapped(&list[first], &list[second]) {
                        continue;
                    }
                    let (early, late) = if order_rank[first] < order_rank[second] {
                        (first, second)
                    } else {
                        (second, first)
                    };
                    split[early] = true;
                    follows[late].push(early);
                }
            }
            let mut segments: Vec<(usize, Segment)> = Vec::new();
            for &position in &order {
                if split[position] {
                    segments.push((position, Segment::Source));
                } else {
                    segments.push((position, Segment::Full));
                    for &target in &follows[position] {
                        segments.push((target, Segment::Target));
                    }
                }
            }
            let mut placed: Vec<((f64, f64), usize)> = Vec::new();
            let mut source_level = vec![0usize; list.len()];
            let mut target_level = vec![0usize; list.len()];
            for (position, part) in segments {
                self.input.budget.step()?;
                let run = &list[position];
                let mid = (run.source + run.target) / 2.0;
                let interval = match part {
                    Segment::Full => interval_of(run.source, run.target),
                    Segment::Source => interval_of(run.source, mid),
                    Segment::Target => interval_of(mid, run.target),
                };
                let level = placed
                    .iter()
                    .filter(|(other, _)| intervals_overlap(interval, *other))
                    .map(|&(_, level)| level + 1)
                    .max()
                    .unwrap_or(0);
                placed.push((interval, level));
                match part {
                    Segment::Full => {
                        source_level[position] = level;
                        target_level[position] = level;
                    }
                    Segment::Source => source_level[position] = level,
                    Segment::Target => target_level[position] = level,
                }
            }
            let used = placed
                .iter()
                .map(|&(_, level)| level + 1)
                .max()
                .unwrap_or(0);
            let spacing = if used <= 1 {
                0.0
            } else {
                ((gap - 2.0 * CHANNEL_MARGIN) / (used - 1) as f64).clamp(4.0, 18.0)
            };
            let at = |level: usize| {
                let offset = if used <= 1 {
                    0.0
                } else {
                    (level as f64 - (used - 1) as f64 / 2.0) * spacing
                };
                (low + high) / 2.0 + offset
            };
            for position in 0..list.len() {
                let run = &list[position];
                let lane = ChannelLane {
                    source: at(source_level[position]),
                    target: at(target_level[position]),
                    split: split[position].then(|| (run.source + run.target) / 2.0),
                };
                let slot = if run.slot == 0 {
                    &mut first_channel[run.edge]
                } else {
                    &mut last_channel[run.edge]
                };
                *slot = Some(lane);
            }
        }
        Ok((first_channel, last_channel))
    }

    /// Builds the waypoints of each edge in the low-to-high rank direction.
    fn waypoints(
        &self,
        lanes: &[Option<f64>],
        first_channel: &[Option<ChannelLane>],
        last_channel: &[Option<ChannelLane>],
    ) -> Vec<Vec<(f64, f64)>> {
        let count = self.input.chains.len();
        let mut middle = Vec::with_capacity(count);
        for (index, chain) in self.input.chains.iter().enumerate() {
            let Some((first_layer, last_layer, low, high, backward)) = self.bounds(index, chain)
            else {
                middle.push(Vec::new());
                continue;
            };
            if first_layer == last_layer {
                middle.push(Vec::new());
                continue;
            }
            let mut points: Vec<Point> = Vec::new();
            if last_layer == first_layer + 1 {
                let Some(lane) = first_channel[index].or_else(|| {
                    self.input
                        .grid
                        .channel(first_layer)
                        .map(ChannelLane::single)
                }) else {
                    middle.push(Vec::new());
                    continue;
                };
                push_channel_run(&mut points, low, high, lane);
            } else {
                let Some(long_lane) = lanes[index] else {
                    middle.push(Vec::new());
                    continue;
                };
                let Some(lane) = first_channel[index].or_else(|| {
                    self.input
                        .grid
                        .channel(first_layer)
                        .map(ChannelLane::single)
                }) else {
                    middle.push(Vec::new());
                    continue;
                };
                push_channel_run(&mut points, low, long_lane, lane);
                if (high - long_lane).abs() > 0.5 {
                    let Some(lane) = last_channel[index].or_else(|| {
                        self.input
                            .grid
                            .channel(last_layer - 1)
                            .map(ChannelLane::single)
                    }) else {
                        middle.push(Vec::new());
                        continue;
                    };
                    push_channel_run(&mut points, long_lane, high, lane);
                }
            }
            let mut converted: Vec<(f64, f64)> = points
                .into_iter()
                .map(|point| self.input.grid.to_xy(point))
                .collect();
            if backward {
                converted.reverse();
            }
            middle.push(converted);
        }
        middle
    }
}

/// The smallest margin between a channel lane and the edge of the channel.
const CHANNEL_MARGIN: f64 = 19.0;

#[derive(Clone, Copy)]
enum Segment {
    Full,
    Source,
    Target,
}

fn interval_of(first: f64, second: f64) -> (f64, f64) {
    (first.min(second), first.max(second))
}

fn intervals_overlap(first: (f64, f64), second: (f64, f64)) -> bool {
    first.0 <= second.1 + 0.5 && second.0 <= first.1 + 0.5
}

fn runs_swapped(first: &BoundaryRun, second: &BoundaryRun) -> bool {
    const STROKE_WIDTH: f64 = 1.5;
    (first.source - second.target).abs() < STROKE_WIDTH
        && (first.target - second.source).abs() < STROKE_WIDTH
        && (first.source - first.target).abs() > STROKE_WIDTH
}

fn push_channel_run(points: &mut Vec<Point>, from: f64, to: f64, lane: ChannelLane) {
    if (to - from).abs() <= 0.5 && lane.split.is_none() {
        points.push(((from + to) / 2.0, lane.source));
        return;
    }
    points.push((from, lane.source));
    if let Some(mid) = lane.split {
        points.push((mid, lane.source));
        points.push((mid, lane.target));
    }
    points.push((to, lane.target));
}

fn run_contains(run: &BoundaryRun, lateral: f64) -> bool {
    let low = run.source.min(run.target);
    let high = run.source.max(run.target);
    lateral > low + 0.05 && lateral < high - 0.05
}

/// The crossings when `shallow` takes the lane nearer the source rank and
/// `deep` takes the lane nearer the target rank.
fn run_crossings(shallow: &BoundaryRun, deep: &BoundaryRun) -> usize {
    usize::from(run_contains(shallow, deep.source))
        + usize::from(run_contains(deep, shallow.target))
}

/// Orders the runs of one channel from the source rank to the target rank
/// so that the horizontal lanes cross as few vertical edge segments as
/// possible.
fn best_run_order(list: &[BoundaryRun], budget: &Budget) -> StrResult<Vec<usize>> {
    let count = list.len();
    if count <= 1 {
        return Ok((0..count).collect());
    }
    if count <= 6 {
        let mut crossing = vec![vec![0usize; count]; count];
        for first in 0..count {
            for second in 0..count {
                crossing[first][second] = run_crossings(&list[first], &list[second]);
            }
        }
        let mut best_cost = 0usize;
        for (first, row) in crossing.iter().enumerate() {
            for &cost in row.iter().skip(first + 1) {
                best_cost += cost;
            }
        }
        let mut best: Vec<usize> = (0..count).collect();
        let mut chosen = Vec::with_capacity(count);
        let mut used = vec![false; count];
        search_run_order(
            &crossing,
            &mut chosen,
            &mut used,
            &mut best_cost,
            &mut best,
            0,
        );
        return Ok(best);
    }
    let mut order: Vec<usize> = Vec::with_capacity(count);
    for candidate in 0..count {
        let mut added: usize = order
            .iter()
            .map(|&other| run_crossings(&list[candidate], &list[other]))
            .sum();
        let (mut best_added, mut best_position) = (added, 0);
        for (slot, &other) in order.iter().enumerate() {
            budget.step()?;
            added -= run_crossings(&list[candidate], &list[other]);
            added += run_crossings(&list[other], &list[candidate]);
            if added < best_added {
                best_added = added;
                best_position = slot + 1;
            }
        }
        order.insert(best_position, candidate);
    }
    Ok(order)
}

fn search_run_order(
    crossing: &[Vec<usize>],
    chosen: &mut Vec<usize>,
    used: &mut [bool],
    best_cost: &mut usize,
    best: &mut Vec<usize>,
    partial: usize,
) {
    if chosen.len() == crossing.len() {
        if partial < *best_cost {
            *best_cost = partial;
            best.clone_from(chosen);
        }
        return;
    }
    for candidate in 0..crossing.len() {
        if used[candidate] {
            continue;
        }
        let added: usize = chosen.iter().map(|&prior| crossing[prior][candidate]).sum();
        if partial + added > *best_cost {
            continue;
        }
        used[candidate] = true;
        chosen.push(candidate);
        search_run_order(crossing, chosen, used, best_cost, best, partial + added);
        chosen.pop();
        used[candidate] = false;
    }
}

/// The part of the channel after `boundary` that lies outside group boxes.
fn free_channel(input: &OrthogonalInput<'_>, boundary: usize) -> Option<(f64, f64)> {
    let grid = input.grid;
    let (low, high) = grid.channel_bounds(boundary)?;
    let horizontal = grid.direction.horizontal();
    let mut blocked: Vec<(f64, f64)> = Vec::new();
    for &(x0, y0, x1, y1) in input.group_boxes.iter().flatten() {
        let (a, b) = if horizontal {
            (grid.rank_of(x0), grid.rank_of(x1))
        } else {
            (grid.rank_of(y0), grid.rank_of(y1))
        };
        let (a, b) = (a.min(b), b.max(a));
        let lo = a.max(low);
        let hi = b.min(high);
        if hi - lo > 0.5 {
            blocked.push((lo, hi));
        }
    }
    blocked.sort_cold_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut best = None;
    let mut cursor = low;
    for (lo, hi) in blocked.into_iter().chain(std::iter::once((high, high))) {
        if lo - cursor >= 8.0 && best.is_none_or(|(a, b): (f64, f64)| lo - cursor > b - a) {
            best = Some((cursor, lo));
        }
        cursor = cursor.max(hi);
    }
    Some(best.unwrap_or((low, high)))
}

fn endpoint_geometry(
    end: Endpoint,
    input: &OrthogonalInput<'_>,
    lateral: impl Fn((f64, f64)) -> f64,
    lateral_span: impl Fn((f64, f64)) -> f64,
) -> Option<(f64, f64)> {
    match end {
        Endpoint::Node(index) => {
            let center = *input.node_center.get(index)?;
            let size = *input.sizes.get(index)?;
            Some((lateral(center), lateral_span(size)))
        }
        Endpoint::Group(index) => {
            let (x0, y0, x1, y1) = input.group_boxes.get(index).copied().flatten()?;
            Some((
                lateral(((x0 + x1) / 2.0, (y0 + y1) / 2.0)),
                lateral_span((x1 - x0, y1 - y0)),
            ))
        }
    }
}
