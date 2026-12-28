//! Coordinate assignment for the layered layout.
//!
//! `along` is the axis in a rank and `across` is the axis from rank to rank.
//! Each item wants to be at the weighted mean of its neighbours. One pass
//! gives the items of a rank the places that are nearest to their wishes and
//! that keep the order and the gaps (an isotonic regression). The items of
//! the other ranks limit that pass where a group box reaches over the rank.

use crate::diagrams::budget::Budget;
use crate::diagrams::graph::Direction;

use super::group::Bounds;
use super::{Item, Ranks};
use weavon_ast::SortCold as _;

/// How many down and up passes the items do.
const PASSES: usize = 16;
/// The gap at a virtual point.
const VIRTUAL_GAP: f64 = 16.0;

pub(super) struct Grid {
    pub(super) direction: Direction,
    /// The `(along, across)` centers of the items, for each layer.
    pub(super) centers: Vec<Vec<(f64, f64)>>,
    /// The size of each layer across the ranks.
    pub(super) thickness: Vec<f64>,
    total_across: f64,
}

impl Grid {
    pub(super) fn channel_bounds(&self, layer: usize) -> Option<(f64, f64)> {
        let low = self.centers.get(layer)?.first()?.1 + self.thickness[layer] / 2.0;
        let high = self.centers.get(layer + 1)?.first()?.1 - self.thickness[layer + 1] / 2.0;
        Some((low, high))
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

/// The weight of the edge part between two items. A part between two
/// virtual points weighs the most, so a long edge becomes straight.
fn weight(a: &Item, b: &Item) -> f64 {
    match (a.node, b.node) {
        (None, None) => 8.0,
        (Some(_), Some(_)) => 1.0,
        _ => 2.0,
    }
}

/// The smallest distance between the centers of two neighbours in a rank.
pub(super) fn separation(a: &Item, b: &Item, node_gap: f64) -> f64 {
    let gap = if a.node.is_some() && b.node.is_some() {
        node_gap
    } else {
        VIRTUAL_GAP
    };
    (a.along + b.along) / 2.0 + gap
}

/// Places the items in the order of `place`.
pub(super) fn assign_coordinates(
    direction: Direction,
    label_room: f64,
    layers: &[Vec<Item>],
    place: &[Vec<f64>],
    chains: &[Vec<(usize, usize)>],
    bounds: &mut Bounds<'_>,
    budget: &Budget,
) -> Grid {
    let metrics = bounds.metrics;
    let rank_gap = metrics.rank_gap + label_room;
    let mut lanes = vec![0usize; layers.len()];
    if metrics.orthogonal_edges {
        for chain in chains {
            if let (Some(&(first, _)), Some(&(last, _))) = (chain.first(), chain.last())
                && first < last
            {
                lanes[first] += 1;
                if last > first + 1 {
                    lanes[last - 1] += 1;
                }
            }
        }
    }
    let orders: Vec<Vec<usize>> = place
        .iter()
        .map(|place| {
            let mut order: Vec<usize> = (0..place.len()).collect();
            order.sort_cold_by(|&a, &b| place[a].total_cmp(&place[b]));
            order
        })
        .collect();
    let mut along: Vec<Vec<f64>> = layers.iter().map(|layer| vec![0.0; layer.len()]).collect();
    bounds.start(&orders, &mut along, budget);
    let links = links(layers, chains);
    let count = layers.len();
    let mut chain_of: Vec<Vec<Option<usize>>> =
        layers.iter().map(|layer| vec![None; layer.len()]).collect();
    for (index, chain) in chains
        .iter()
        .enumerate()
        .filter(|(_, chain)| chain.len() > 3)
    {
        for &(layer, slot) in &chain[1..chain.len() - 1] {
            chain_of[layer][slot] = Some(index);
        }
    }
    'passes: for pass in 0..PASSES * 2 {
        // The last passes look at the ranks on both sides.
        let both = pass + 8 >= PASSES * 2;
        let down = pass % 2 == 0;
        // In the last passes, all points of a long edge want one place.
        let straight: Vec<f64> = if both {
            chains.iter().map(|chain| middle(chain, &along)).collect()
        } else {
            Vec::new()
        };
        for step in 0..count {
            if budget.status().is_err() {
                break 'passes;
            }
            let layer = if down { step } else { count - 1 - step };
            let wishes: Vec<(f64, f64)> = links[layer]
                .iter()
                .zip(&along[layer])
                .zip(&layers[layer])
                .zip(&chain_of[layer])
                .map(|(((list, &own), item), chain)| {
                    if let Some(&place) = chain.and_then(|chain| straight.get(chain)) {
                        return (place, 16.0);
                    }
                    if let Some(group) = item.group.filter(|_| item.is_empty()) {
                        return (bounds.middle(group), 1.0);
                    }
                    let (mut sum, mut total) = (0.0, 0.0);
                    for &(other, slot, weight) in list {
                        if both || (other < layer) == down {
                            sum += along[other][slot] * weight;
                            total += weight;
                        }
                    }
                    if total > 0.0 {
                        (sum / total, total)
                    } else {
                        (own, 0.01)
                    }
                })
                .collect();
            bounds.settle(layer, &orders[layer], &wishes, &mut along);
        }
    }
    let min =
        if metrics.orthogonal_edges && layers.iter().flatten().all(|item| item.group.is_none()) {
            along
                .iter()
                .flatten()
                .copied()
                .fold(f64::INFINITY, f64::min)
        } else {
            bounds.min_along(&along)
        };
    let mut centers = Vec::with_capacity(count);
    let mut thickness = Vec::with_capacity(count);
    let mut start = 0.0;
    let mut total_across = 0.0;
    for (index, (layer, along)) in layers.iter().zip(&along).enumerate() {
        let size = layer.iter().map(|item| item.across).fold(0.0, f64::max);
        let middle = start + size / 2.0;
        centers.push(along.iter().map(|at| (at - min, middle)).collect());
        thickness.push(size);
        total_across = start + size;
        let mut gap = rank_gap.max(bounds.rank_gap(index, label_room));
        if metrics.orthogonal_edges {
            if layers.get(index..=index + 1).is_some_and(group_boundary) {
                gap = gap.max(rank_gap + metrics.group_rank_extra);
            }
            gap = gap.max(12.0 + metrics.lane_spacing * lanes[index].saturating_sub(1) as f64);
        }
        start = total_across + gap;
    }
    bounds.shift(-min);
    Grid {
        direction,
        centers,
        thickness,
        total_across,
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

pub(super) fn align_chains(ranks: &Ranks, grid: &mut Grid, budget: &Budget) {
    let mut incoming = vec![Vec::new(); ranks.position.len()];
    let mut outgoing = incoming.clone();
    for chain in &ranks.chains {
        if budget.spent() {
            return;
        }
        let (Some(&(first, i)), Some(&(last, j))) = (chain.first(), chain.last()) else {
            continue;
        };
        if let (Some(a), Some(b)) = (ranks.layers[first][i].node, ranks.layers[last][j].node)
            && a != b
            && !outgoing[a].contains(&b)
        {
            outgoing[a].push(b);
            incoming[b].push(a);
        }
    }
    let single: Vec<_> = ranks
        .layers
        .iter()
        .map(|layer| layer.iter().filter(|item| item.node.is_some()).count() == 1)
        .collect();
    let mut chained = vec![false; ranks.position.len()];
    let shift = |grid: &mut Grid, node: usize, x: f64| {
        let (layer, slot) = ranks.position[node];
        if single[layer] {
            let delta = x - grid.centers[layer][slot].0;
            for point in &mut grid.centers[layer] {
                point.0 += delta;
            }
        }
    };
    let x = |grid: &Grid, node: usize| {
        let (layer, slot) = ranks.position[node];
        grid.centers[layer][slot].0
    };
    for start in 0..ranks.position.len() {
        if budget.spent() {
            return;
        }
        if outgoing[start].len() != 1
            || !matches!(incoming[start].as_slice(), [] | [_])
            || incoming[start]
                .first()
                .is_some_and(|&prev| outgoing[prev].len() == 1)
        {
            continue;
        }
        let mut chain = vec![start];
        let mut current = start;
        while let [next] = outgoing[current].as_slice() {
            if incoming[*next].len() != 1 || chained[*next] {
                break;
            }
            current = *next;
            chained[current] = true;
            chain.push(current);
        }
        if chain.len() > 1 {
            chained[start] = true;
            let target = x(grid, current);
            for &node in &chain[..chain.len() - 1] {
                shift(grid, node, target);
            }
        }
    }
    for layer in &ranks.layers {
        if budget.spent() {
            return;
        }
        for node in layer.iter().filter_map(|item| item.node) {
            if chained[node] || incoming[node].len() + outgoing[node].len() != 2 {
                continue;
            }
            let own = x(grid, node);
            let mut neighbours = incoming[node]
                .iter()
                .chain(&outgoing[node])
                .map(|&n| x(grid, n));
            if let (Some(a), Some(b)) = (neighbours.next(), neighbours.next())
                && a.min(b) < own - 16.0
                && a.max(b) > own + 16.0
            {
                shift(grid, node, f64::midpoint(a, b));
            }
        }
    }
}

/// The mean place of the virtual points of an edge.
fn middle(chain: &[(usize, usize)], along: &[Vec<f64>]) -> f64 {
    let points = chain.get(1..chain.len() - 1).unwrap_or_default();
    let sum: f64 = points.iter().map(|&(layer, slot)| along[layer][slot]).sum();
    sum / points.len().max(1) as f64
}

/// The neighbours of each item: the layer, the slot and the weight.
fn links(
    layers: &[Vec<Item>],
    chains: &[Vec<(usize, usize)>],
) -> Vec<Vec<Vec<(usize, usize, f64)>>> {
    let mut links: Vec<Vec<Vec<(usize, usize, f64)>>> = layers
        .iter()
        .map(|layer| vec![Vec::new(); layer.len()])
        .collect();
    for chain in chains {
        for pair in chain.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.0 != b.0 {
                let weight = weight(&layers[a.0][a.1], &layers[b.0][b.1]);
                links[a.0][a.1].push((b.0, b.1, weight));
                links[b.0][b.1].push((a.0, a.1, weight));
            }
        }
    }
    links
}

/// The non-decreasing values that are nearest to the wishes, each a value
/// with a weight (pool adjacent violators).
pub(super) fn isotonic(wishes: &[(f64, f64)]) -> Vec<f64> {
    let mut pools: Vec<(f64, f64, usize)> = Vec::with_capacity(wishes.len());
    for &(value, weight) in wishes {
        let mut pool = (value, weight, 1);
        while let Some(&(before, total, count)) = pools.last()
            && before >= pool.0
        {
            pools.pop();
            let sum = total + pool.1;
            pool = (
                (before * total + pool.0 * pool.1) / sum,
                sum,
                count + pool.2,
            );
        }
        pools.push(pool);
    }
    pools
        .into_iter()
        .flat_map(|(value, _, count)| std::iter::repeat_n(value, count))
        .collect()
}

pub(super) fn node_centers(grid: &Grid, position: &[(usize, usize)]) -> Vec<(f64, f64)> {
    position
        .iter()
        .map(|&(layer, slot)| grid.to_xy(grid.centers[layer][slot]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::Group;
    use super::*;
    use crate::diagrams::budget::{ending_at, past};

    #[test]
    fn isotonic_values_keep_the_order_and_share_a_conflict() {
        assert_eq!(isotonic(&[(1.0, 1.0), (2.0, 1.0)]), [1.0, 2.0]);
        assert_eq!(isotonic(&[(4.0, 1.0), (0.0, 1.0)]), [2.0, 2.0]);
        assert_eq!(isotonic(&[(4.0, 3.0), (0.0, 1.0)]), [3.0, 3.0]);
    }
    #[test]
    fn a_passed_deadline_stops_the_passes_over_the_groups() {
        let layers: Vec<Vec<Item>> = [0, 2]
            .map(|first| {
                let item = |group| Item {
                    node: Some(first + group),
                    order: first + group,
                    along: 40.0,
                    across: 20.0,
                    group: Some(group),
                };
                vec![item(0), item(1)]
            })
            .to_vec();
        let groups = [0, 1].map(|group| Group {
            title: "group".into(),
            members: vec![group, group + 2],
            depth: 0,
        });
        let paths = [vec![0], vec![1]];
        let chains = [vec![(0, 0), (1, 0)], vec![(0, 1), (1, 1)]];
        let centers = |budget: &Budget| {
            let direction = Direction::TopBottom;
            let metrics = super::super::Metrics::weavon();
            let mut bounds = Bounds::new(
                super::super::Layout {
                    direction,
                    metrics: &metrics,
                },
                &layers,
                &groups,
                &paths,
            );
            let place = [vec![0.0, 1.0], vec![0.0, 1.0]];
            assign_coordinates(
                direction,
                0.0,
                &layers,
                &place,
                &chains,
                &mut bounds,
                budget,
            )
            .centers
        };
        let apart = |centers: &[Vec<(f64, f64)>]| centers[0][0].0 < centers[0][1].0;
        assert!(apart(&centers(&Budget::none())));
        assert!(!apart(&centers(&ending_at(past()))));
    }
}
