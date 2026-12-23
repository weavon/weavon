//! Coordinate assignment for the layered layout.

use crate::diagrams::budget::Budget;
use crate::diagrams::graph::Direction;

use super::Item;
use crate::diagrams::metrics::Metrics;
use weavon_ast::SortCold as _;

pub(super) struct Grid {
    pub(super) direction: Direction,
    pub(super) centers: Vec<Vec<(f64, f64)>>,
    total_across: f64,
    /// The start of each rank along the rank axis.
    layer_starts: Vec<f64>,
    /// The thickness of each rank along the rank axis.
    layer_thickness: Vec<f64>,
    /// The gap after each rank along the rank axis.
    layer_gaps: Vec<f64>,
}

impl Grid {
    /// The bounds of the space after a rank along the rank axis.
    pub(super) fn channel_bounds(&self, layer: usize) -> Option<(f64, f64)> {
        let start = *self.layer_starts.get(layer)?;
        let thickness = *self.layer_thickness.get(layer)?;
        let gap = *self.layer_gaps.get(layer)?;
        self.layer_thickness.get(layer + 1)?;
        Some((start + thickness, start + thickness + gap))
    }

    /// The middle of the space after a rank along the rank axis.
    pub(super) fn channel(&self, layer: usize) -> Option<f64> {
        let (low, high) = self.channel_bounds(layer)?;
        Some((low + high) / 2.0)
    }

    /// Converts a final coordinate on the rank axis back to its internal value.
    pub(super) fn rank_of(&self, value: f64) -> f64 {
        match self.direction {
            Direction::TopBottom | Direction::LeftRight => value,
            Direction::BottomTop | Direction::RightLeft => self.total_across - value,
        }
    }

    pub(super) fn to_xy(&self, (along, across): (f64, f64)) -> (f64, f64) {
        let total_across = self.total_across;
        match self.direction {
            Direction::TopBottom => (along, across),
            Direction::BottomTop => (along, total_across - across),
            Direction::LeftRight => (across, along),
            Direction::RightLeft => (total_across - across, along),
        }
    }
}

/// Whether two neighbouring ranks belong to different groups, so a group
/// title and border need room between them.
fn group_boundary(ranks: &[Vec<Item>]) -> bool {
    let mut group: Option<Option<usize>> = None;
    for item in ranks.iter().flatten() {
        match group {
            None => group = Some(item.group),
            Some(first) if first != item.group => return true,
            Some(_) => {}
        }
    }
    false
}

pub(super) fn assign_coordinates(
    direction: Direction,
    has_labels: bool,
    layers: &[Vec<Item>],
    place: &[Vec<f64>],
    chains: &[Vec<(usize, usize)>],
    metrics: &Metrics,
    budget: &Budget,
) -> Grid {
    let rank_gap = if has_labels {
        metrics.rank_gap + 24.0
    } else {
        metrics.rank_gap
    };
    let mut lane_count = vec![0usize; layers.len().saturating_sub(1)];
    for chain in chains {
        if budget.spent() {
            break;
        }
        let (Some(&(first_layer, _)), Some(&(last_layer, _))) = (chain.first(), chain.last())
        else {
            continue;
        };
        if first_layer >= last_layer {
            continue;
        }
        if last_layer == first_layer + 1 {
            if let Some(count) = lane_count.get_mut(first_layer) {
                *count += 1;
            }
        } else {
            if let Some(count) = lane_count.get_mut(first_layer) {
                *count += 1;
            }
            if let Some(count) = lane_count.get_mut(last_layer - 1) {
                *count += 1;
            }
        }
    }
    let mut starts = Vec::with_capacity(layers.len());
    let mut thicknesses = Vec::with_capacity(layers.len());
    let mut gaps = Vec::with_capacity(layers.len());
    let mut centers = Vec::with_capacity(layers.len());
    let mut start = 0.0;
    let mut widest = 0.0_f64;
    for (index, (layer, layer_place)) in layers.iter().zip(place).enumerate() {
        if budget.spent() {
            break;
        }
        let thickness = layer.iter().map(|item| item.across).fold(0.0, f64::max);
        starts.push(start);
        thicknesses.push(thickness);
        let middle = start + thickness / 2.0;
        let mut gap = if index + 1 < layers.len() {
            rank_gap
        } else {
            0.0
        };
        if metrics.group_rank_extra > 0.0
            && layers.get(index..=index + 1).is_some_and(group_boundary)
        {
            gap += metrics.group_rank_extra;
        }
        if metrics.lane_spacing > 0.0 {
            let lanes = lane_count.get(index).copied().unwrap_or(0);
            if lanes > 1 {
                let needed = 12.0 + metrics.lane_spacing * (lanes - 1) as f64;
                gap = gap.max(needed);
            }
        }
        gaps.push(gap);
        start += thickness + gap;
        let mut slots: Vec<usize> = (0..layer.len()).collect();
        let p_of = |i: usize| layer_place.get(i).copied().unwrap_or(0.0);
        slots.sort_cold_by(|a, b| p_of(*a).total_cmp(&p_of(*b)));
        let mut points = vec![(0.0, middle); layer.len()];
        let mut cursor = 0.0;
        let mut previous_group: Option<Option<usize>> = None;
        for slot in slots {
            if budget.spent() {
                break;
            }
            let Some(&item) = layer.get(slot) else {
                continue;
            };
            if let Some(previous) = previous_group {
                cursor += metrics.node_gap;
                if previous != item.group {
                    cursor += metrics.group_pad * 2.0;
                }
            }
            if let Some(point) = points.get_mut(slot) {
                point.0 = cursor + item.along / 2.0;
            }
            cursor += item.along;
            previous_group = Some(item.group);
        }
        widest = widest.max(cursor);
        centers.push(points);
    }
    align_layers(chains, widest, &mut centers, budget);
    if metrics.orthogonal_edges {
        let chained = straighten_chains(layers, chains, &mut centers, budget);
        recenter_single_nodes(&chained, chains, layers, &mut centers, budget);
    }
    normalize(&mut centers);
    Grid {
        direction,
        centers,
        total_across: start - gaps.last().copied().unwrap_or(0.0),
        layer_starts: starts,
        layer_thickness: thicknesses,
        layer_gaps: gaps,
    }
}

/// How many sweeps the rank alignment does.
const ALIGN_SWEEPS: usize = 4;

/// Shifts each rank to the median position that its neighbours prefer, without
/// making the drawing wider than the widest rank.
fn align_layers(
    chains: &[Vec<(usize, usize)>],
    widest: f64,
    centers: &mut [Vec<(f64, f64)>],
    budget: &Budget,
) {
    let mut neighbours: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); centers.len()];
    for chain in chains {
        for pair in chain.windows(2) {
            if budget.spent() {
                return;
            }
            let &[(upper_layer, upper), (lower_layer, lower)] = pair else {
                continue;
            };
            if upper_layer + 1 != lower_layer {
                continue;
            }
            if let Some(list) = neighbours.get_mut(upper_layer) {
                list.push((lower_layer, upper, lower));
            }
            if let Some(list) = neighbours.get_mut(lower_layer) {
                list.push((upper_layer, lower, upper));
            }
        }
    }
    let mut offset = vec![0.0; centers.len()];
    for _ in 0..ALIGN_SWEEPS {
        if budget.spent() {
            break;
        }
        for layer in 1..centers.len() {
            relax(layer, &neighbours, centers, &mut offset);
        }
        for layer in (0..centers.len().saturating_sub(1)).rev() {
            relax(layer, &neighbours, centers, &mut offset);
        }
    }
    let (min, max) = centers
        .iter()
        .zip(&offset)
        .flat_map(|(points, &shift)| points.iter().map(move |point| point.0 + shift))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| {
            (min.min(value), max.max(value))
        });
    if max - min > widest && max > min {
        let scale = widest / (max - min);
        for shift in &mut offset {
            *shift *= scale;
        }
    }
    for (points, &shift) in centers.iter_mut().zip(&offset) {
        for point in points {
            point.0 += shift;
        }
    }
}

/// Moves one rank to the median of the positions its neighbours prefer.
fn relax(
    layer: usize,
    neighbours: &[Vec<(usize, usize, usize)>],
    centers: &[Vec<(f64, f64)>],
    offset: &mut [f64],
) {
    let (Some(list), Some(points)) = (neighbours.get(layer), centers.get(layer)) else {
        return;
    };
    let targets: Vec<f64> = list
        .iter()
        .filter_map(|&(other, own_slot, other_slot)| {
            let own = points.get(own_slot)?.0;
            let theirs =
                centers.get(other)?.get(other_slot)?.0 + offset.get(other).copied().unwrap_or(0.0);
            Some(theirs - own)
        })
        .collect();
    if !targets.is_empty()
        && let Some(slot) = offset.get_mut(layer)
    {
        *slot = targets.iter().sum::<f64>() / targets.len() as f64;
    }
}

/// Shifts single-node layers so that a chain of one neighbor per rank stays
/// in one column, which removes the bends between the ranks of that chain.
fn straighten_chains(
    layers: &[Vec<Item>],
    chains: &[Vec<(usize, usize)>],
    centers: &mut [Vec<(f64, f64)>],
    budget: &Budget,
) -> Vec<bool> {
    let mut chained = Vec::new();
    let mut count = 0usize;
    for layer in layers {
        for item in layer {
            if let Some(node) = item.node {
                count = count.max(node + 1);
            }
        }
    }
    chained.resize(count, false);
    if count == 0 {
        return chained;
    }
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); count];
    for chain in chains {
        if budget.spent() {
            return chained;
        }
        let (Some(&(first_layer, first_slot)), Some(&(last_layer, last_slot))) =
            (chain.first(), chain.last())
        else {
            continue;
        };
        let (Some(from), Some(to)) = (
            layers
                .get(first_layer)
                .and_then(|layer| layer.get(first_slot))
                .and_then(|item| item.node),
            layers
                .get(last_layer)
                .and_then(|layer| layer.get(last_slot))
                .and_then(|item| item.node),
        ) else {
            continue;
        };
        if from == to || out.get(from).is_some_and(|list| list.contains(&to)) {
            continue;
        }
        if let Some(list) = out.get_mut(from) {
            list.push(to);
        }
        if let Some(list) = incoming.get_mut(to) {
            list.push(from);
        }
    }
    let mut position: Vec<Option<(usize, usize)>> = vec![None; count];
    let mut real_count: Vec<usize> = vec![0; layers.len()];
    for (layer_index, layer) in layers.iter().enumerate() {
        for (slot, item) in layer.iter().enumerate() {
            if let Some(node) = item.node
                && let Some(slot_ref) = position.get_mut(node)
            {
                *slot_ref = Some((layer_index, slot));
                if let Some(real) = real_count.get_mut(layer_index) {
                    *real += 1;
                }
            }
        }
    }
    let unique_next = |node: usize| -> Option<usize> {
        let list = out.get(node)?;
        (list.len() == 1).then(|| list[0])
    };
    let starts = |node: usize| -> bool {
        if out.get(node).map_or(0, Vec::len) != 1 {
            return false;
        }
        match incoming.get(node).map(Vec::as_slice).unwrap_or(&[]) {
            [] => true,
            [previous] => out.get(*previous).map_or(0, Vec::len) != 1,
            _ => false,
        }
    };
    for start in 0..count {
        if budget.spent() {
            return chained;
        }
        if !starts(start) {
            continue;
        }
        let mut chain = vec![start];
        let mut current = start;
        while !budget.spent() {
            let Some(next) = unique_next(current) else {
                break;
            };
            if incoming.get(next).map_or(0, Vec::len) != 1 || chain.contains(&next) {
                break;
            }
            chain.push(next);
            current = next;
        }
        if budget.spent() {
            return chained;
        }
        if chain.len() < 2 {
            continue;
        }
        for &node in &chain {
            if let Some(slot) = chained.get_mut(node) {
                *slot = true;
            }
        }
        let Some(&(last_layer, last_slot)) = chain
            .last()
            .and_then(|node| position.get(*node))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let Some(&target) = centers
            .get(last_layer)
            .and_then(|points| points.get(last_slot))
            .map(|point| &point.0)
        else {
            continue;
        };
        for &node in &chain[..chain.len() - 1] {
            let _ = budget.step();
            let Some(&(layer, slot)) = position.get(node).and_then(Option::as_ref) else {
                continue;
            };
            if real_count.get(layer).copied().unwrap_or(0) != 1 {
                continue;
            }
            let Some(current_x) = centers
                .get(layer)
                .and_then(|points| points.get(slot))
                .map(|point| point.0)
            else {
                continue;
            };
            let delta = target - current_x;
            if let Some(points) = centers.get_mut(layer) {
                for point in points {
                    point.0 += delta;
                }
            }
        }
    }
    chained
}

/// Moves a layer that holds one node to the mean lateral position of its
/// connected nodes, so its edges go out to both sides in balance.
fn recenter_single_nodes(
    chained: &[bool],
    chains: &[Vec<(usize, usize)>],
    layers: &[Vec<Item>],
    centers: &mut [Vec<(f64, f64)>],
    budget: &Budget,
) {
    let mut edges: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for chain in chains {
        let _ = budget.step();
        let (Some(&(first_layer, first_slot)), Some(&(last_layer, last_slot))) =
            (chain.first(), chain.last())
        else {
            continue;
        };
        let from = layers
            .get(first_layer)
            .and_then(|layer| layer.get(first_slot))
            .and_then(|item| item.node);
        let to = layers
            .get(last_layer)
            .and_then(|layer| layer.get(last_slot))
            .and_then(|item| item.node);
        if let (Some(from), Some(to)) = (from, to)
            && from != to
        {
            edges.push(((first_layer, first_slot), (last_layer, last_slot)));
        }
    }
    for (layer_index, layer) in layers.iter().enumerate() {
        if budget.spent() {
            return;
        }
        let real: Vec<(usize, (usize, usize))> = layer
            .iter()
            .enumerate()
            .filter_map(|(slot, item)| item.node.map(|node| (node, (layer_index, slot))))
            .collect();
        if real.len() != 1 {
            continue;
        }
        let (node, own) = real[0];
        if chained.get(node).copied().unwrap_or(false) {
            continue;
        }
        let Some(&current) = centers
            .get(layer_index)
            .and_then(|points| points.get(own.1))
            .map(|point| &point.0)
        else {
            continue;
        };
        let mut left = false;
        let mut right = false;
        let mut sum = 0.0;
        let mut ready = 0usize;
        for &(from, to) in &edges {
            let _ = budget.step();
            let other = if from == own {
                to
            } else if to == own {
                from
            } else {
                continue;
            };
            let Some(&value) = centers
                .get(other.0)
                .and_then(|points| points.get(other.1))
                .map(|point| &point.0)
            else {
                continue;
            };
            sum += value;
            ready += 1;
            if value < current - 16.0 {
                left = true;
            } else if value > current + 16.0 {
                right = true;
            }
        }
        if ready != 2 || !left || !right {
            continue;
        }
        let target = sum / ready as f64;
        let delta = target - current;
        if let Some(points) = centers.get_mut(layer_index) {
            for point in points {
                point.0 += delta;
            }
        }
    }
}

/// Moves the drawing so that its leftmost point is at 0.
fn normalize(centers: &mut [Vec<(f64, f64)>]) {
    let min = centers
        .iter()
        .flatten()
        .map(|point| point.0)
        .fold(f64::INFINITY, f64::min);
    if !min.is_finite() {
        return;
    }
    for points in centers {
        for point in points {
            point.0 -= min;
        }
    }
}

pub(super) fn node_centers(grid: &Grid, position: &[(usize, usize)]) -> Vec<(f64, f64)> {
    position
        .iter()
        .map(|&(layer, slot)| {
            grid.to_xy(
                grid.centers
                    .get(layer)
                    .and_then(|points| points.get(slot))
                    .copied()
                    .unwrap_or((0.0, 0.0)),
            )
        })
        .collect()
}
