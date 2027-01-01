//! Small horizontal placement search that reduces edge crossings.

use weavon_ast::SortColdFn as _;

use super::super::geometry::{self, Cost};
use super::Endpoint;
use super::coordinate::{Grid, node_centers, single_node};
use super::route::Router;
use crate::diagrams::graph::{Direction, edge};

/// The number of nodes and edges below which the search is worth its cost.
const MAX_NODES: usize = 24;
const MAX_EDGES: usize = 48;
const SEARCH_PASSES: usize = 4;

impl Router<'_> {
    pub(super) fn optimize_columns(&self, grid: &mut Grid) {
        let ranks = self.ranks;
        let sizes = self.sizes;
        let edges = self.edges;
        if sizes.len() > MAX_NODES
            || edges.len() > MAX_EDGES
            || grid.direction != Direction::TopBottom
        {
            return;
        }
        let Some(initial) = self.evaluate(grid) else {
            return;
        };
        let mut best_cost = initial;
        let mut columns = Vec::with_capacity(sizes.len() * 2);
        let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(layer, slot) in &ranks.position {
            let x = grid.along[layer][slot];
            columns.push(x);
            left = left.min(x);
            right = right.max(x);
        }
        let step = (right - left) / sizes.len() as f64;
        for i in 1..sizes.len() {
            columns.push(left + step * i as f64);
        }
        columns.sort_cold_fn(f64::total_cmp);
        columns.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        for pass in 0..SEARCH_PASSES {
            let mut improved = false;
            for i in 0..ranks.layers.len() {
                let layer = if pass == 0 {
                    i
                } else {
                    ranks.layers.len() - 1 - i
                };
                if single_node(&ranks.layers[layer]).is_none() {
                    continue;
                }
                let original = grid.along[layer][0];
                let mut best_x = original;
                for &column in &columns {
                    if self.budget.spent() {
                        break;
                    }
                    if (column - original).abs() < 0.5 {
                        continue;
                    }
                    grid.along[layer][0] = column;
                    let Some(cost) = self.evaluate(grid) else {
                        break;
                    };
                    if cost < best_cost {
                        best_cost = cost;
                        best_x = column;
                        improved = true;
                    }
                }
                grid.along[layer][0] = best_x;
            }
            if !improved {
                break;
            }
        }
    }

    fn evaluate(&self, grid: &Grid) -> Option<Cost> {
        let sizes = self.sizes;
        let edges = self.edges;
        let budget = self.budget;
        if budget.spent() {
            return None;
        }
        let node_center = node_centers(grid, &self.ranks.position);
        let mut routes = self.route(grid, &node_center, &[]).ok()?;
        for (&(from, to), mid) in edges.iter().zip(&mut routes) {
            let (Endpoint::Node(a), Endpoint::Node(b)) = (from, to) else {
                mid.clear();
                continue;
            };
            if a == b || a >= sizes.len() || b >= sizes.len() {
                mid.clear();
                continue;
            }
            let start = boundary(
                sizes[a],
                node_center[a],
                mid.first().copied().unwrap_or(node_center[b]),
            );
            let end = boundary(
                sizes[b],
                node_center[b],
                mid.last().copied().unwrap_or(node_center[a]),
            );
            mid.insert(0, start);
            mid.push(end);
            edge::dedup(mid);
        }
        Some(geometry::analyze(&routes, true, budget).ok()?.cost)
    }
}

fn boundary((width, height): (f64, f64), center: (f64, f64), toward: (f64, f64)) -> (f64, f64) {
    let offset = (toward.0 - center.0).clamp(-width / 2.0, width / 2.0);
    let sign = if toward.1 >= center.1 { 1.0 } else { -1.0 };
    (center.0 + offset, center.1 + sign * height / 2.0)
}
