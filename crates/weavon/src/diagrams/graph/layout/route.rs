//! Edge waypoints for the layered layout.

use super::coordinate::Grid;
use super::{Ranks, Rect};
use crate::StrResult;
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::{Endpoint, Group};
use crate::diagrams::metrics::Metrics;
use weavon_ast::SortCold as _;

/// The bend points of each edge, in edge direction. An edge goes straight
/// through a rank that it only passes, so it does not touch the nodes there.
pub(super) fn edge_middle(
    chains: &[Vec<(usize, usize)>],
    reversed: &[bool],
    grid: &Grid,
) -> Vec<Vec<(f64, f64)>> {
    let mut middle = vec![Vec::new(); chains.len()];
    for (points, chain) in middle.iter_mut().zip(chains) {
        for &(layer, slot) in &chain[1..chain.len() - 1] {
            let along = grid.along[layer][slot];
            let across = grid.bands[layer].center;
            let half = grid.bands[layer].half;
            points.push((along, across - half));
            points.push((along, across + half));
        }
    }
    to_xy(&mut middle, grid, reversed);
    middle
}

/// A waypoint in the internal coordinates of [`Grid`].
type Point = (f64, f64);

/// The inputs of the orthogonal router.
pub(super) struct Router<'a> {
    pub(super) ranks: &'a Ranks,
    pub(super) reversed: &'a [bool],
    pub(super) edges: &'a [(Endpoint, Endpoint)],
    pub(super) sizes: &'a [Point],
    pub(super) metrics: &'a Metrics,
    pub(super) groups: &'a [Group],
    pub(super) budget: &'a Budget,
}

struct OrthogonalInput<'a> {
    router: &'a Router<'a>,
    node_center: &'a [Point],
    grid: &'a Grid,
    group_boxes: &'a [Option<Rect>],
}

#[derive(Clone, Copy, Default)]
struct Span {
    first: usize,
    last: usize,
    ports: [f64; 2],
}

#[derive(Clone, Copy)]
struct Port {
    edge: usize,
    side: usize,
    base: f64,
    other: f64,
    opposite: usize,
    extent: f64,
}

impl OrthogonalInput<'_> {
    fn endpoint(&self, end: Endpoint) -> Option<(usize, f64, f64)> {
        let lateral = |(x, y)| {
            if self.grid.direction.horizontal() {
                y
            } else {
                x
            }
        };
        match end {
            Endpoint::Node(i) => Some((
                i,
                lateral(*self.node_center.get(i)?),
                lateral(*self.router.sizes.get(i)?),
            )),
            Endpoint::Group(i) => {
                let (x0, y0, x1, y1) = self.group_boxes.get(i).copied().flatten()?;
                Some((
                    self.node_center.len() + i,
                    lateral(((x0 + x1) / 2.0, (y0 + y1) / 2.0)),
                    lateral((x1 - x0, y1 - y0)),
                ))
            }
        }
    }

    fn spans(&self) -> (Vec<Span>, Vec<Port>) {
        let mut ports = Vec::with_capacity(2 * self.router.ranks.chains.len());
        let mut spans = vec![Span::default(); self.router.ranks.chains.len()];
        for (edge, chain) in self.router.ranks.chains.iter().enumerate() {
            let first = chain[0].0;
            let last = chain[chain.len() - 1].0;
            if first == last {
                continue;
            }
            let (a, b) = self.router.edges[edge];
            let (Some(a), Some(b)) = (self.endpoint(a), self.endpoint(b)) else {
                continue;
            };
            let ends = if self.router.reversed[edge] {
                [b, a]
            } else {
                [a, b]
            };
            spans[edge] = Span {
                first,
                last,
                ports: [ends[0].1, ends[1].1],
            };
            for (side, &(id, base, extent)) in ends.iter().enumerate() {
                let (other_id, other, _) = ends[1 - side];
                ports.push(Port {
                    side: 2 * id + side,
                    edge,
                    base,
                    other,
                    opposite: 2 * other_id + (1 - side),
                    extent,
                });
            }
        }
        self.assign_ports(&mut spans, &ports);
        (spans, ports)
    }

    fn assign_ports(&self, spans: &mut [Span], ports: &[Port]) {
        let nodes = self.node_center.len();
        let mut counts = vec![0usize; 2 * (nodes + self.group_boxes.len())];
        for port in ports {
            if let Some(count) = counts.get_mut(port.side) {
                *count += 1;
            }
        }
        let spacing = self.router.metrics.port_spacing;
        let single = |side: usize| side >= 2 * nodes && counts.get(side) == Some(&1);
        let mut keys: Vec<f64> = ports.iter().map(|port| port.other).collect();
        for (index, port) in ports.iter().enumerate() {
            if single(port.opposite) {
                keys[index] += spacing / 2.0;
            }
        }
        for port in ports {
            spans[port.edge].ports[port.side % 2] = port.base;
        }
        let mut order: Vec<usize> = (0..ports.len()).collect();
        order.sort_cold_by(|&a, &b| {
            ports[a]
                .side
                .cmp(&ports[b].side)
                .then(keys[a].total_cmp(&keys[b]))
        });
        for group in order.chunk_by(|&a, &b| ports[a].side == ports[b].side) {
            let side = ports[group[0]].side;
            let count = group.len() as f64;
            let extent = ports[group[0]].extent;
            let step = (spacing * count).min((extent - 16.0).max(0.0)) / (count - 1.0).max(1.0);
            for (rank, &index) in group.iter().enumerate() {
                let port = ports[index];
                let offset = if single(side) {
                    spacing / 2.0
                } else {
                    (rank as f64 - (count - 1.0) / 2.0) * step
                };
                spans[port.edge].ports[port.side % 2] = port.base + offset;
            }
        }
    }

    fn long_lane(&self, span: &Span, used: &[f64]) -> StrResult<Option<f64>> {
        const CLEARANCE: f64 = 8.0;
        const GAP: f64 = 14.0;
        let [low, high] = span.ports;
        let mut obstacles = Vec::new();
        for layer in span.first + 1..span.last {
            for (item, center) in self.router.ranks.layers[layer]
                .iter()
                .zip(&self.grid.along[layer])
            {
                if item.node.is_some() {
                    let a = center - item.along / 2.0 - CLEARANCE;
                    let b = center + item.along / 2.0 + CLEARANCE;
                    obstacles.push((a, b));
                }
            }
        }
        let horizontal = self.grid.direction.horizontal();
        let across_span = (|| {
            let first = self.grid.bands.get(span.first)?;
            let last = self.grid.bands.get(span.last)?;
            Some((first.center.min(last.center), first.center.max(last.center)))
        })();
        if let Some((across_low, across_high)) = across_span {
            for box_rect in self.group_boxes.iter() {
                let Some(&(x0, y0, x1, y1)) = box_rect.as_ref() else {
                    continue;
                };
                let (along, across) = if horizontal {
                    ((y0, y1), (x0, x1))
                } else {
                    ((x0, x1), (y0, y1))
                };
                let across_a = self.grid.rank_of(across.0);
                let across_b = self.grid.rank_of(across.1);
                let across_low_group = across_a.min(across_b);
                let across_high_group = across_a.max(across_b);
                if across_high_group <= across_low || across_low_group >= across_high {
                    continue;
                }
                obstacles.push((along.0 - CLEARANCE, along.1 + CLEARANCE));
            }
        }
        let free = |x: f64| {
            !obstacles.iter().any(|&(a, b)| x > a && x < b)
                && !used.iter().any(|&other| (x - other).abs() < GAP)
        };
        for x in [high, low] {
            if free(x) {
                return Ok(Some(x));
            }
        }
        if self.router.groups.is_empty() {
            let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
            for &(a, b) in &obstacles {
                left = left.min(a);
                right = right.max(b);
            }
            let (left, right) = if left.is_finite() {
                (left + CLEARANCE, right - CLEARANCE)
            } else {
                interval_of(low, high)
            };
            let prefer_left = (low + high) / 2.0 < (left + right) / 2.0;
            for go_left in [prefer_left, !prefer_left] {
                for attempt in 0..=self.router.ranks.chains.len() {
                    self.router.budget.step()?;
                    let step = GAP * attempt as f64;
                    let x = if go_left {
                        left - GAP - step
                    } else {
                        right + GAP + step
                    };
                    if free(x) {
                        return Ok(Some(x));
                    }
                }
            }
            return Ok(None);
        }
        self.router.budget.step()?;
        let mut blocked: Vec<Point> = obstacles;
        for &lane in used {
            blocked.push((lane - GAP, lane + GAP));
        }
        blocked.sort_cold_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut merged: Vec<Point> = Vec::with_capacity(blocked.len());
        for interval in blocked {
            if let Some(last) = merged.last_mut()
                && interval.0 < last.1
            {
                last.1 = last.1.max(interval.1);
            } else {
                merged.push(interval);
            }
        }
        let target = (low + high) / 2.0;
        let inside = |x: f64| merged.iter().any(|&(a, b)| x > a && x < b);
        if !inside(target) {
            return Ok(Some(target));
        }
        let mut best: Option<(f64, f64)> = None;
        for &(a, b) in &merged {
            if target > a && target < b {
                for x in [a, b] {
                    if !inside(x) {
                        let distance = (x - target).abs();
                        if best.is_none_or(|(closest, _)| distance < closest) {
                            best = Some((distance, x));
                        }
                    }
                }
            }
        }
        Ok(best.map(|(_, x)| x))
    }
}

#[derive(Default)]
struct BoundaryRun {
    edge: usize,
    boundary: usize,
    source: f64,
    target: f64,
    rank: usize,
    split_after: Option<usize>,
    levels: [usize; 2],
}

impl Router<'_> {
    pub(super) fn route(
        &self,
        grid: &Grid,
        node_center: &[Point],
        group_boxes: &[Option<Rect>],
    ) -> StrResult<Vec<Vec<Point>>> {
        let input = &OrthogonalInput {
            router: self,
            grid,
            node_center,
            group_boxes,
        };
        let mut middle = vec![Vec::new(); self.ranks.chains.len()];
        let mut runs: Vec<BoundaryRun> = Vec::new();
        let (mut spans, mut ports) = input.spans();
        let mut lanes = vec![None; spans.len()];
        if !self.groups.is_empty() {
            let mut used = Vec::new();
            for (edge, span) in spans.iter().enumerate() {
                self.budget.step()?;
                if span.last > span.first + 1
                    && let Some(x) = input.long_lane(span, &used)?
                {
                    used.push(x);
                    lanes[edge] = Some(x);
                }
            }
            for port in &mut ports {
                let span = spans[port.edge];
                if span.last > span.first + 1
                    && let Some(lane) = lanes[port.edge]
                {
                    port.other = lane;
                }
            }
            input.assign_ports(&mut spans, &ports);
        }
        let mut used = Vec::new();
        for (edge, span) in spans.iter().enumerate() {
            self.budget.step()?;
            let [low, high] = span.ports;
            let lane = if span.last > span.first + 1 {
                let Some(x) = (match lanes[edge] {
                    Some(x) => Some(x),
                    None => input.long_lane(span, &used)?,
                }) else {
                    continue;
                };
                used.push(x);
                x
            } else if span.last == span.first + 1 {
                high
            } else {
                continue;
            };
            for (first, boundary, source, target) in [
                (true, span.first, low, lane),
                (false, span.last - 1, lane, high),
            ] {
                if (target - source).abs() > 0.5 {
                    runs.push(BoundaryRun {
                        boundary,
                        edge,
                        source,
                        target,
                        ..Default::default()
                    });
                } else if first {
                    let at = grid.channel(boundary);
                    middle[edge].push(((source + target) / 2.0, at));
                }
            }
        }
        runs.sort_cold_by_key(|run| run.boundary);
        for list in runs.chunk_by_mut(|a, b| a.boundary == b.boundary) {
            let bounds = free_channel(input, list[0].boundary);
            place_runs(list, bounds, &mut middle, self.budget)?;
        }
        to_xy(&mut middle, grid, self.reversed);
        Ok(middle)
    }
}

fn to_xy(middle: &mut [Vec<Point>], grid: &Grid, reversed: &[bool]) {
    for (points, &backward) in middle.iter_mut().zip(reversed) {
        for point in &mut *points {
            *point = grid.to_xy(*point);
        }
        if backward {
            points.reverse();
        }
    }
}

fn place_runs(
    list: &mut [BoundaryRun],
    (low, high): Point,
    middle: &mut [Vec<Point>],
    budget: &Budget,
) -> StrResult<()> {
    let order = best_run_order(list, budget)?;
    for (rank, &index) in order.iter().enumerate() {
        list[index].rank = rank;
    }
    let mut splits = 0;
    for first in 0..list.len() {
        budget.step()?;
        for second in first + 1..list.len() {
            let a = &list[first];
            let b = &list[second];
            if a.split_after.is_some() || b.split_after.is_some() || !runs_swapped(a, b) {
                continue;
            }
            let (early, late) = if a.rank < b.rank {
                (first, second)
            } else {
                (second, first)
            };
            list[early].split_after = Some(late);
            splits += 1;
        }
    }
    let mut placed: Vec<(Point, usize)> = Vec::with_capacity(list.len());
    let mut used = 0;
    let mut place = |a, b| -> StrResult<usize> {
        budget.step()?;
        let interval = interval_of(a, b);
        let mut level = 0;
        for &(other, prior) in &placed {
            if intervals_overlap(interval, other) {
                level = level.max(prior + 1);
            }
        }
        placed.push((interval, level));
        used = used.max(level + 1);
        Ok(level)
    };
    for index in order {
        let run = &mut list[index];
        if run.split_after.is_some() {
            run.levels[0] = place(run.source, run.midpoint())?;
        } else {
            run.levels = [place(run.source, run.target)?; 2];
            if splits == 0 {
                continue;
            }
            for other in &mut *list {
                if other.split_after == Some(index) {
                    splits -= 1;
                    other.levels[1] = place(other.midpoint(), other.target)?;
                }
            }
        }
    }
    let spacing = if used <= 1 {
        0.0
    } else {
        (((high - low).max(0.0) - 2.0 * CHANNEL_MARGIN) / (used - 1) as f64).clamp(4.0, 18.0)
    };
    for run in list {
        let [a, b] = run
            .levels
            .map(|level| (low + high) / 2.0 + (level as f64 - (used - 1) as f64 / 2.0) * spacing);
        let points = &mut middle[run.edge];
        points.push((run.source, a));
        if run.split_after.is_some() {
            let mid = run.midpoint();
            points.push((mid, a));
            points.push((mid, b));
        }
        points.push((run.target, b));
    }
    Ok(())
}

impl BoundaryRun {
    fn midpoint(&self) -> f64 {
        (self.source + self.target) / 2.0
    }
}

/// The smallest margin between a channel lane and the edge of the channel.
const CHANNEL_MARGIN: f64 = 19.0;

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
    let mut order = Vec::with_capacity(count);
    if count <= 6 {
        order.resize(count, 0);
        let mut costs = [[0; 6]; 6];
        for (i, a) in list.iter().enumerate() {
            for (j, b) in list.iter().enumerate() {
                costs[i][j] = run_crossings(a, b);
            }
        }
        let mut best_cost = usize::MAX;
        search_run_order(&costs, &mut [0; 6], 0, 0, &mut best_cost, &mut order);
        return Ok(order);
    }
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
    costs: &[[usize; 6]; 6],
    chosen: &mut [usize; 6],
    depth: usize,
    partial: usize,
    best_cost: &mut usize,
    best: &mut [usize],
) {
    if depth == best.len() {
        *best_cost = partial;
        best.copy_from_slice(&chosen[..depth]);
        return;
    }
    for next in 0..best.len() {
        let prefix = &chosen[..depth];
        if prefix.contains(&next) {
            continue;
        }
        let cost = partial + prefix.iter().map(|&prev| costs[prev][next]).sum::<usize>();
        if cost < *best_cost {
            chosen[depth] = next;
            search_run_order(costs, chosen, depth + 1, cost, best_cost, best);
        }
    }
}

/// The part of the channel after `boundary` that lies outside group boxes.
fn free_channel(input: &OrthogonalInput<'_>, boundary: usize) -> (f64, f64) {
    let grid = input.grid;
    let (low, high) = grid.channel_bounds(boundary);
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
    best.unwrap_or((low, high))
}
