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

/// How many down and up passes the items do.
const PASSES: usize = 16;
/// The gap at a virtual point.
const VIRTUAL_GAP: f64 = 16.0;

pub(super) struct Band {
    pub(super) center: f64,
    pub(super) half: f64,
}

pub(super) struct Grid {
    pub(super) direction: Direction,
    pub(super) along: Vec<Vec<f64>>,
    pub(super) bands: Vec<Band>,
    total_across: f64,
}

impl Grid {
    pub(super) fn channel_bounds(&self, layer: usize) -> (f64, f64) {
        let a = &self.bands[layer];
        let b = &self.bands[layer + 1];
        (a.center + a.half, b.center - b.half)
    }

    /// The middle of the space after a rank along the rank axis.
    pub(super) fn channel(&self, layer: usize) -> f64 {
        let (low, high) = self.channel_bounds(layer);
        (low + high) / 2.0
    }

    /// Converts a final coordinate on the rank axis back to its internal value.
    pub(super) fn rank_of(&self, value: f64) -> f64 {
        match self.direction {
            Direction::TopBottom | Direction::LeftRight => value,
            Direction::BottomTop | Direction::RightLeft => self.total_across - value,
        }
    }

    pub(super) fn to_xy(&self, (along, across): (f64, f64)) -> (f64, f64) {
        let across = self.rank_of(across);
        if self.direction.horizontal() {
            (across, along)
        } else {
            (along, across)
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

pub(super) fn thickness(layer: &[Item]) -> f64 {
    layer.iter().map(|item| item.across).fold(0.0, f64::max)
}

/// Places the items in the order of `place`.
pub(super) fn assign_coordinates(
    direction: Direction,
    label_room: f64,
    layers: &[Vec<Item>],
    place: Vec<Vec<f64>>,
    chains: &[Vec<(usize, usize)>],
    bounds: &mut Bounds<'_>,
    budget: &Budget,
) -> Grid {
    let metrics = bounds.metrics;
    let rank_gap = metrics.rank_gap + label_room;
    let mut lanes = vec![0usize; layers.len()];
    let links = links(layers, chains, &mut lanes);
    let orders: Vec<_> = place
        .iter()
        .map(|row| super::order::slots_by_place(row))
        .collect();
    let mut along = place;
    for row in &mut along {
        row.fill(0.0);
    }
    bounds.start(orders, &mut along, budget);
    let count = layers.len();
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
            let wishes = bounds.wishes(layer, |slot| {
                let link = &links[layer][slot];
                let item = &layers[layer][slot];
                let own = along[layer][slot];
                if let Some(&place) = link.chain.and_then(|index| straight.get(index)) {
                    return (place, 16.0);
                }
                if let Some(group) = item.group.filter(|_| item.is_empty()) {
                    return (bounds.middle(group), 1.0);
                }
                let (mut sum, mut total) = (0.0, 0.0);
                for &(other, slot, weight) in &link.neighbours {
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
            });
            bounds.settle(layer, &wishes, &mut along);
        }
    }
    let min = bounds.min_along(&along);
    let mut bands = Vec::with_capacity(count);
    let mut start = 0.0;
    let mut total_across = 0.0;
    for (index, (layer, row)) in layers.iter().zip(&mut along).enumerate() {
        let size = thickness(layer);
        for at in row {
            *at -= min;
        }
        bands.push(Band {
            center: start + size / 2.0,
            half: size / 2.0,
        });
        total_across = start + size;
        let mut gap = rank_gap.max(bounds.rank_gap(index, label_room));
        if metrics.drawing.orthogonal_edges {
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
        along,
        bands,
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

pub(super) fn single_node(layer: &[Item]) -> Option<usize> {
    let node = layer.first()?.node?;
    layer
        .get(1)
        .is_none_or(|item| item.node.is_none())
        .then_some(node)
}

#[derive(Clone, Copy, Default)]
enum Neighbours {
    #[default]
    None,
    One(usize),
    Two(usize, usize),
    Many,
}

impl Neighbours {
    fn add(&mut self, node: usize) {
        *self = match *self {
            Self::None => Self::One(node),
            Self::One(a) if a != node => Self::Two(a, node),
            Self::Two(a, b) if a != node && b != node => Self::Many,
            other => other,
        };
    }
}

#[derive(Clone, Copy, Default)]
struct ChainNode {
    incoming: Neighbours,
    outgoing: Neighbours,
    chained: bool,
}

pub(super) fn align_chains(
    ranks: &Ranks,
    oriented: &[(usize, usize)],
    grid: &mut Grid,
    budget: &Budget,
) {
    use Neighbours::{One, Two};
    let mut links = vec![ChainNode::default(); ranks.position.len()];
    for &(a, b) in oriented {
        if budget.spent() {
            return;
        }
        if a != b {
            links[a].outgoing.add(b);
            links[b].incoming.add(a);
        }
    }
    let shift = |grid: &mut Grid, node: usize, x: f64| {
        let (layer, slot) = ranks.position[node];
        if single_node(&ranks.layers[layer]).is_some() {
            let delta = x - grid.along[layer][slot];
            for at in &mut grid.along[layer] {
                *at += delta;
            }
        }
    };
    let x = |grid: &Grid, node: usize| {
        let (layer, slot) = ranks.position[node];
        grid.along[layer][slot]
    };
    for start in 0..ranks.position.len() {
        if budget.spent() {
            return;
        }
        match links[start].incoming {
            Neighbours::None => {}
            One(prev) if !matches!(links[prev].outgoing, One(_)) => {}
            _ => continue,
        }
        let mut last = start;
        while let One(next) = links[last].outgoing {
            if !matches!(links[next].incoming, One(_)) || links[next].chained {
                break;
            }
            last = next;
            links[last].chained = true;
        }
        if last != start {
            links[start].chained = true;
            let target = x(grid, last);
            let mut node = start;
            while let One(next) = links[node].outgoing {
                shift(grid, node, target);
                node = next;
                if node == last {
                    break;
                }
            }
        }
    }
    for layer in &ranks.layers {
        if budget.spent() {
            return;
        }
        let Some(node) = single_node(layer) else {
            continue;
        };
        if links[node].chained {
            continue;
        }
        let (a, b) = match (links[node].incoming, links[node].outgoing) {
            (Two(a, b), Neighbours::None) | (One(a), One(b)) | (Neighbours::None, Two(a, b)) => {
                (a, b)
            }
            _ => continue,
        };
        let (a, b, own) = (x(grid, a), x(grid, b), x(grid, node));
        if a.min(b) < own - 16.0 && a.max(b) > own + 16.0 {
            shift(grid, node, f64::midpoint(a, b));
        }
    }
}

/// The mean place of the virtual points of an edge.
fn middle(chain: &[(usize, usize)], along: &[Vec<f64>]) -> f64 {
    let points = chain.get(1..chain.len() - 1).unwrap_or_default();
    let sum: f64 = points.iter().map(|&(layer, slot)| along[layer][slot]).sum();
    sum / points.len().max(1) as f64
}

#[derive(Default)]
struct Links {
    chain: Option<usize>,
    neighbours: Vec<(usize, usize, f64)>,
}

fn links(
    layers: &[Vec<Item>],
    chains: &[Vec<(usize, usize)>],
    lanes: &mut [usize],
) -> Vec<Vec<Links>> {
    let mut links: Vec<Vec<Links>> = layers
        .iter()
        .map(|layer| layer.iter().map(|_| Links::default()).collect())
        .collect();
    for (edge, chain) in chains.iter().enumerate() {
        let first = chain[0].0;
        let last = chain[chain.len() - 1].0;
        if first == last {
            continue;
        }
        lanes[first] += 1;
        if last > first + 1 {
            lanes[last - 1] += 1;
        }
        for pair in chain.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let weight = weight(&layers[a.0][a.1], &layers[b.0][b.1]);
            if chain.len() > 3 && a.0 != first {
                links[a.0][a.1].chain = Some(edge);
            }
            links[a.0][a.1].neighbours.push((b.0, b.1, weight));
            links[b.0][b.1].neighbours.push((a.0, a.1, weight));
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
    let mut values = Vec::with_capacity(wishes.len());
    for (value, _, count) in pools {
        values.resize(values.len() + count, value);
    }
    values
}

pub(super) fn node_centers(grid: &Grid, position: &[(usize, usize)]) -> Vec<(f64, f64)> {
    position
        .iter()
        .map(|&(layer, slot)| grid.to_xy((grid.along[layer][slot], grid.bands[layer].center)))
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
            let place = vec![vec![0.0, 1.0], vec![0.0, 1.0]];
            assign_coordinates(direction, 0.0, &layers, place, &chains, &mut bounds, budget).along
        };
        let apart = |centers: &[Vec<f64>]| centers[0][0] < centers[0][1];
        assert!(apart(&centers(&Budget::none())));
        assert!(!apart(&centers(&ending_at(past()))));
    }
}
