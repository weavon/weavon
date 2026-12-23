//! Edge waypoints for the layered layout.

use std::collections::HashMap;

use super::Item;
use super::coordinate::Grid;
use crate::diagrams::graph::Endpoint;
use crate::diagrams::metrics::Metrics;

/// The bend points of each edge, in edge direction.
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
                .filter_map(|&(layer, slot)| grid.centers.get(layer)?.get(slot).copied())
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
}

/// The endpoints of one edge on one side of a node, for port assignment.
#[derive(Clone, Copy)]
struct PortEntry {
    edge: usize,
    from: bool,
    other: f64,
    extent: f64,
}

/// A horizontal run at a rank boundary, for channel lane assignment.
struct BoundaryRun {
    edge: usize,
    slot: u8,
    source: f64,
    target: f64,
}

/// The orthogonal waypoints of each edge, in edge direction.
///
/// Each edge leaves its own port on the node side, turns in the channel
/// after the first rank and enters the target at its own port. A long edge
/// keeps one lateral lane through the intermediate ranks instead of
/// following the virtual points of each rank, so its run stays straight.
/// Parallel runs at one rank boundary take separate lanes in the channel.
pub(super) fn orthogonal_edge_middle(input: &OrthogonalInput<'_>) -> Vec<Vec<(f64, f64)>> {
    let mut router = Router::new(input);
    router.assign_ports();
    let lanes = router.long_lanes();
    let (first_channel, last_channel) = router.channels(&lanes);
    router.waypoints(&lanes, &first_channel, &last_channel)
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
        let count = input.chains.len();
        let mut sides: HashMap<(u8, usize, bool), Vec<PortEntry>> = HashMap::new();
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
            let low_key = |end: Endpoint, id: usize| {
                let kind = match end {
                    Endpoint::Node(_) => 0,
                    Endpoint::Group(_) => 1,
                };
                (kind, id)
            };
            let (kind, id) = low_key(from, endpoint_id(from));
            sides
                .entry((kind, id, !backward))
                .or_default()
                .push(PortEntry {
                    edge: index,
                    from: true,
                    other: to_lat,
                    extent: from_extent,
                });
            let (kind, id) = low_key(to, endpoint_id(to));
            sides
                .entry((kind, id, backward))
                .or_default()
                .push(PortEntry {
                    edge: index,
                    from: false,
                    other: from_lat,
                    extent: to_extent,
                });
        }
        let mut from_port = vec![0.0; count];
        let mut to_port = vec![0.0; count];
        let base = input.metrics.port_spacing;
        for (&(kind, _, _), entries) in sides.iter_mut() {
            entries.sort_by(|a, b| {
                a.other
                    .total_cmp(&b.other)
                    .then(a.edge.cmp(&b.edge))
                    .then(a.from.cmp(&b.from))
            });
            let count = entries.len();
            if count == 0 || base <= 0.0 {
                continue;
            }
            if count == 1 {
                if kind == 1 {
                    let entry = entries[0];
                    let slot = if entry.from {
                        &mut from_port[entry.edge]
                    } else {
                        &mut to_port[entry.edge]
                    };
                    *slot = base / 2.0;
                }
                continue;
            }
            let step = base * count as f64 / (count - 1) as f64;
            let raw_max = step * (count - 1) as f64 / 2.0;
            let extent = entries.first().map_or(0.0, |entry| entry.extent);
            let max_offset = (extent / 2.0 - 8.0).max(0.0);
            let scale = if raw_max > max_offset && raw_max > 0.0 {
                max_offset / raw_max
            } else {
                1.0
            };
            for (rank, entry) in entries.iter().enumerate() {
                let offset = (rank as f64 - (count - 1) as f64 / 2.0) * step * scale;
                if entry.from {
                    if let Some(slot) = from_port.get_mut(entry.edge) {
                        *slot = offset;
                    }
                } else if let Some(slot) = to_port.get_mut(entry.edge) {
                    *slot = offset;
                }
            }
        }
        self.from_port = from_port;
        self.to_port = to_port;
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
    fn long_lanes(&self) -> Vec<Option<f64>> {
        let count = self.input.chains.len();
        let clearance = 8.0;
        let lane_gap = 14.0;
        let mut used_lanes: Vec<f64> = Vec::new();
        let mut lanes: Vec<Option<f64>> = vec![None; count];
        for (index, chain) in self.input.chains.iter().enumerate() {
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
                for attempt in 0..=count {
                    let step = lane_gap * attempt as f64;
                    let candidates = if prefer_left {
                        [left - step, right + step]
                    } else {
                        [right + step, left - step]
                    };
                    if let Some(&x) = candidates.iter().find(|&&x| free(x, &used_lanes)) {
                        chosen = Some(x);
                        break;
                    }
                }
            }
            if let Some(lane) = chosen {
                used_lanes.push(lane);
                lanes[index] = Some(lane);
            }
        }
        lanes
    }

    /// Collects the horizontal runs at each rank boundary and gives each a lane.
    fn channels(&self, lanes: &[Option<f64>]) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
        let count = self.input.chains.len();
        let mut runs: HashMap<usize, Vec<BoundaryRun>> = HashMap::new();
        for (index, chain) in self.input.chains.iter().enumerate() {
            let Some((first_layer, last_layer, low, high, _)) = self.bounds(index, chain) else {
                continue;
            };
            if first_layer == last_layer {
                continue;
            }
            if last_layer == first_layer + 1 {
                if (high - low).abs() > 0.01 {
                    runs.entry(first_layer).or_default().push(BoundaryRun {
                        edge: index,
                        slot: 0,
                        source: low,
                        target: high,
                    });
                }
            } else if let Some(lane) = lanes[index] {
                if (lane - low).abs() > 0.01 {
                    runs.entry(first_layer).or_default().push(BoundaryRun {
                        edge: index,
                        slot: 0,
                        source: low,
                        target: lane,
                    });
                }
                if (high - lane).abs() > 0.01 {
                    runs.entry(last_layer - 1).or_default().push(BoundaryRun {
                        edge: index,
                        slot: 1,
                        source: lane,
                        target: high,
                    });
                }
            }
        }
        let mut first_channel = vec![None; count];
        let mut last_channel = vec![None; count];
        for (&boundary, list) in runs.iter_mut() {
            let Some((low, high)) = free_channel(self.input, boundary) else {
                continue;
            };
            let gap = (high - low).max(0.0);
            list.sort_by(|a, b| {
                a.edge
                    .cmp(&b.edge)
                    .then(a.slot.cmp(&b.slot))
                    .then(a.source.total_cmp(&b.source))
                    .then(a.target.total_cmp(&b.target))
            });
            let count = list.len();
            let spacing = if count <= 1 {
                0.0
            } else {
                ((gap - 12.0) / (count - 1) as f64).clamp(4.0, 18.0)
            };
            let order = best_run_order(list);
            for (rank, &position) in order.iter().enumerate() {
                let run = &list[position];
                let offset = if count <= 1 {
                    0.0
                } else {
                    (rank as f64 - (count - 1) as f64 / 2.0) * spacing
                };
                let at = (low + high) / 2.0 + offset;
                let slot = if run.slot == 0 {
                    &mut first_channel[run.edge]
                } else {
                    &mut last_channel[run.edge]
                };
                *slot = Some(at);
            }
        }
        (first_channel, last_channel)
    }

    /// Builds the waypoints of each edge in the low-to-high rank direction.
    fn waypoints(
        &self,
        lanes: &[Option<f64>],
        first_channel: &[Option<f64>],
        last_channel: &[Option<f64>],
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
                let Some(at) =
                    first_channel[index].or_else(|| self.input.grid.channel(first_layer))
                else {
                    middle.push(Vec::new());
                    continue;
                };
                points.push((low, at));
                if (high - low).abs() > 0.01 {
                    points.push((high, at));
                }
            } else {
                let Some(lane) = lanes[index] else {
                    middle.push(Vec::new());
                    continue;
                };
                let Some(at) =
                    first_channel[index].or_else(|| self.input.grid.channel(first_layer))
                else {
                    middle.push(Vec::new());
                    continue;
                };
                points.push((low, at));
                if (lane - low).abs() > 0.01 {
                    points.push((lane, at));
                }
                if (high - lane).abs() > 0.01 {
                    let Some(at) =
                        last_channel[index].or_else(|| self.input.grid.channel(last_layer - 1))
                    else {
                        middle.push(Vec::new());
                        continue;
                    };
                    points.push((lane, at));
                    points.push((high, at));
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

fn run_order_cost(list: &[BoundaryRun], order: &[usize]) -> usize {
    let mut crossings = 0;
    for (index, &first) in order.iter().enumerate() {
        for &second in &order[index + 1..] {
            crossings += run_crossings(&list[first], &list[second]);
        }
    }
    crossings
}

/// Orders the runs of one channel from the source rank to the target rank
/// so that the horizontal lanes cross as few vertical edge segments as
/// possible.
fn best_run_order(list: &[BoundaryRun]) -> Vec<usize> {
    let count = list.len();
    if count <= 1 {
        return (0..count).collect();
    }
    if count <= 6 {
        let initial: Vec<usize> = (0..count).collect();
        let mut best_cost = run_order_cost(list, &initial);
        let mut best = initial;
        let mut chosen = Vec::with_capacity(count);
        let mut used = vec![false; count];
        search_run_order(list, &mut chosen, &mut used, &mut best_cost, &mut best, 0);
        return best;
    }
    let mut order: Vec<usize> = Vec::with_capacity(count);
    for candidate in 0..count {
        let mut best_position = order.len();
        let mut best_added = usize::MAX;
        for position in 0..=order.len() {
            let mut added = 0;
            for (slot, &other) in order.iter().enumerate() {
                let (shallow, deep) = if slot < position {
                    (other, candidate)
                } else {
                    (candidate, other)
                };
                added += run_crossings(&list[shallow], &list[deep]);
            }
            if added < best_added {
                best_added = added;
                best_position = position;
            }
        }
        order.insert(best_position, candidate);
    }
    order
}

fn search_run_order(
    list: &[BoundaryRun],
    chosen: &mut Vec<usize>,
    used: &mut [bool],
    best_cost: &mut usize,
    best: &mut Vec<usize>,
    partial: usize,
) {
    if chosen.len() == list.len() {
        if partial < *best_cost {
            *best_cost = partial;
            best.clone_from(chosen);
        }
        return;
    }
    for candidate in 0..list.len() {
        if used[candidate] {
            continue;
        }
        let added: usize = chosen
            .iter()
            .map(|&prior| run_crossings(&list[prior], &list[candidate]))
            .sum();
        if partial + added > *best_cost {
            continue;
        }
        used[candidate] = true;
        chosen.push(candidate);
        search_run_order(list, chosen, used, best_cost, best, partial + added);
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
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut best = None;
    let mut cursor = low;
    for (lo, hi) in blocked.into_iter().chain(std::iter::once((high, high))) {
        if lo - cursor >= 8.0 && best.is_none_or(|(a, b): (f64, f64)| lo - cursor > b - a) {
            best = Some((cursor, lo));
        }
        cursor = cursor.max(hi);
    }
    if high - cursor >= 8.0 && best.is_none_or(|(a, b): (f64, f64)| high - cursor > b - a) {
        best = Some((cursor, high));
    }
    Some(best.unwrap_or((low, high)))
}

fn endpoint_id(end: Endpoint) -> usize {
    match end {
        Endpoint::Node(index) | Endpoint::Group(index) => index,
    }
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
