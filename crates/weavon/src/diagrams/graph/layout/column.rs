//! Small horizontal placement search that reduces edge crossings.

use crate::diagrams::budget::Budget;
use crate::diagrams::metrics::Metrics;
use weavon_ast::SortCold as _;

use super::coordinate::node_centers;
use super::route::{self, OrthogonalInput};
use super::{Endpoint, Ranks};
use crate::diagrams::graph::{Direction, orthogonal_rect_boundary};

/// The number of nodes and edges below which the search is worth its cost.
const MAX_NODES: usize = 24;
const MAX_EDGES: usize = 48;
const SEARCH_PASSES: usize = 4;

/// Shifts single-node ranks within the current width when that removes
/// crossings between routed edges.
pub(super) fn optimize_columns(
    ranks: &Ranks,
    reversed: &[bool],
    edges: &[(Endpoint, Endpoint)],
    sizes: &[(f64, f64)],
    metrics: &Metrics,
    grid: &mut super::coordinate::Grid,
    budget: &Budget,
) {
    if sizes.len() > MAX_NODES || edges.len() > MAX_EDGES || grid.direction != Direction::TopBottom
    {
        return;
    }
    let Some(initial) = evaluate(ranks, reversed, edges, sizes, metrics, grid, budget) else {
        return;
    };
    let mut best_cost = initial;
    let mut columns: Vec<f64> = ranks
        .position
        .iter()
        .filter_map(|&(layer, slot)| grid.centers.get(layer)?.get(slot).map(|point| point.0))
        .collect();
    if let (Some(&left), Some(&right)) = (
        columns.iter().min_by(|a, b| a.total_cmp(b)),
        columns.iter().max_by(|a, b| a.total_cmp(b)),
    ) {
        let step = (right - left) / sizes.len() as f64;
        columns.extend((1..sizes.len()).map(|i| left + step * i as f64));
    }
    columns.sort_cold_by(f64::total_cmp);
    columns.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    let singles: Vec<_> = ranks
        .layers
        .iter()
        .enumerate()
        .filter_map(|(layer, items)| {
            let mut real = items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.node.is_some());
            let (slot, _) = real.next()?;
            real.next().is_none().then_some((layer, slot))
        })
        .collect();
    for pass in 0..SEARCH_PASSES {
        let mut improved = false;
        for i in 0..singles.len() {
            let (layer, slot) = singles[if pass == 0 { i } else { singles.len() - 1 - i }];
            let original = grid.centers[layer][slot].0;
            let mut best_x = original;
            for &column in &columns {
                if budget.spent() {
                    break;
                }
                if (column - original).abs() < 0.5 {
                    continue;
                }
                grid.centers[layer][slot].0 = column;
                let Some(cost) = evaluate(ranks, reversed, edges, sizes, metrics, grid, budget)
                else {
                    break;
                };
                if cost < best_cost {
                    best_cost = cost;
                    best_x = column;
                    improved = true;
                }
            }
            grid.centers[layer][slot].0 = best_x;
        }
        if !improved {
            break;
        }
    }
}

/// A cost of one routed layout: crossings, overlaps, bends and length.
type Cost = (usize, usize, usize, f64);

/// The crossings, overlaps, bends and length of the routed edges for the current grid.
fn evaluate(
    ranks: &Ranks,
    reversed: &[bool],
    edges: &[(Endpoint, Endpoint)],
    sizes: &[(f64, f64)],
    metrics: &Metrics,
    grid: &super::coordinate::Grid,
    budget: &Budget,
) -> Option<Cost> {
    if budget.spent() {
        return None;
    }
    let node_center = node_centers(grid, &ranks.position);
    let input = OrthogonalInput {
        chains: &ranks.chains,
        reversed,
        edges,
        node_center: &node_center,
        sizes,
        group_boxes: &[],
        layers: &ranks.layers,
        grid,
        metrics,
        budget,
    };
    let middle = route::orthogonal_edge_middle(&input).ok()?;
    let mut routes: Vec<Vec<(f64, f64)>> = Vec::with_capacity(edges.len());
    for (index, &(from, to)) in edges.iter().enumerate() {
        let (Endpoint::Node(from), Endpoint::Node(to)) = (from, to) else {
            routes.push(Vec::new());
            continue;
        };
        let (Some(&from_center), Some(&to_center)) = (node_center.get(from), node_center.get(to))
        else {
            routes.push(Vec::new());
            continue;
        };
        let (Some(&from_size), Some(&to_size)) = (sizes.get(from), sizes.get(to)) else {
            routes.push(Vec::new());
            continue;
        };
        if from == to {
            routes.push(Vec::new());
            continue;
        }
        let mid = middle.get(index).map(Vec::as_slice).unwrap_or(&[]);
        let first = mid.first().copied().unwrap_or(to_center);
        let last = mid.last().copied().unwrap_or(from_center);
        let start = orthogonal_rect_boundary(from_size, from_center, first, grid.direction);
        let end = orthogonal_rect_boundary(to_size, to_center, last, grid.direction);
        let mut points = vec![start];
        points.extend_from_slice(mid);
        points.push(end);
        points.dedup_by(|a, b| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05);
        routes.push(points);
    }
    let mut bends = 0usize;
    let mut length = 0.0_f64;
    for points in &routes {
        for pair in points.windows(2) {
            length += (pair[0].0 - pair[1].0).abs() + (pair[0].1 - pair[1].1).abs();
        }
        if points.len() > 2 {
            bends += points.len() - 2;
        }
    }
    let mut overlaps = 0usize;
    for (index, points) in routes.iter().enumerate() {
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let vertical = (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() >= 0.05;
            let horizontal = (a.1 - b.1).abs() < 0.05 && (a.0 - b.0).abs() >= 0.05;
            if !vertical && !horizontal {
                continue;
            }
            for (other_index, other) in routes.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                for other_pair in other.windows(2) {
                    let (c, d) = (other_pair[0], other_pair[1]);
                    if vertical && (c.0 - d.0).abs() < 0.05 && (a.0 - c.0).abs() < 0.5 {
                        let overlap =
                            a.1.max(b.1).min(c.1.max(d.1)) - a.1.min(b.1).max(c.1.min(d.1));
                        if overlap > 0.5 {
                            overlaps += 1;
                        }
                    }
                    if horizontal && (c.1 - d.1).abs() < 0.05 && (a.1 - c.1).abs() < 0.5 {
                        let overlap =
                            a.0.max(b.0).min(c.0.max(d.0)) - a.0.min(b.0).max(c.0.min(d.0));
                        if overlap > 0.5 {
                            overlaps += 1;
                        }
                    }
                }
            }
        }
    }
    let crossings = super::super::geometry::edge_bridges(&routes, budget)
        .ok()?
        .iter()
        .map(Vec::len)
        .sum::<usize>();
    Some((crossings + 2 * overlaps, crossings, bends, length))
}
