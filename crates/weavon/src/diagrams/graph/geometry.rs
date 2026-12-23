//! Node outline and edge crossing geometry of the shared graph renderer.

use super::super::budget::Budget;
use super::layout::BoxLayout;
use super::{Direction, Endpoint, Graph, Shape};

/// Returns the point where the line from `center` toward `toward` leaves
/// a rectangular box of `(width, height)`.
pub(crate) fn rect_boundary(
    (width, height): (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
) -> (f64, f64) {
    let (dx, dy) = (toward.0 - center.0, toward.1 - center.1);
    if dx.abs() < 1e-9 && dy.abs() < 1e-9 {
        return center;
    }
    let (half_w, half_h) = (width / 2.0, height / 2.0);
    let sx = if dx.abs() < 1e-9 {
        f64::INFINITY
    } else {
        half_w / dx.abs()
    };
    let sy = if dy.abs() < 1e-9 {
        f64::INFINITY
    } else {
        half_h / dy.abs()
    };
    let scale = sx.min(sy);
    (center.0 + dx * scale, center.1 + dy * scale)
}

/// Finds the points where a horizontal segment of one edge crosses a
/// vertical segment of another edge.
pub(super) fn edge_bridges(
    routes: &[Option<Vec<(f64, f64)>>],
    budget: &Budget,
) -> crate::StrResult<Vec<Vec<(f64, f64)>>> {
    let mut bridges: Vec<Vec<(f64, f64)>> = vec![Vec::new(); routes.len()];
    for (index, route) in routes.iter().enumerate() {
        let Some(points) = route else {
            continue;
        };
        for pair in points.windows(2) {
            budget.step()?;
            let (a, b) = (pair[0], pair[1]);
            if (a.1 - b.1).abs() >= 0.05 || (a.0 - b.0).abs() < 0.05 {
                continue;
            }
            let (low, high) = if a.0 < b.0 { (a.0, b.0) } else { (b.0, a.0) };
            for (other_index, other) in routes.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                let Some(other_points) = other else {
                    continue;
                };
                for other_pair in other_points.windows(2) {
                    budget.step()?;
                    let (c, d) = (other_pair[0], other_pair[1]);
                    if (c.0 - d.0).abs() >= 0.05 || (c.1 - d.1).abs() < 0.05 {
                        continue;
                    }
                    let x = c.0;
                    let y = a.1;
                    let (bottom, top) = if c.1 < d.1 { (c.1, d.1) } else { (d.1, c.1) };
                    if x > low + 0.5
                        && x < high - 0.5
                        && y > bottom + 0.5
                        && y < top - 0.5
                        && !bridges[index]
                            .iter()
                            .any(|&(px, py)| (px - x).abs() < 0.05 && (py - y).abs() < 0.05)
                    {
                        bridges[index].push((x, y));
                    }
                }
            }
        }
    }
    Ok(bridges)
}

pub(super) struct EndGeometry {
    pub(super) center: (f64, f64),
    pub(super) size: (f64, f64),
    pub(super) shape: Shape,
}

pub(super) fn end_geometry(
    end: Endpoint,
    graph: &Graph,
    layout: &BoxLayout,
    sizes: &[(f64, f64)],
) -> Option<EndGeometry> {
    match end {
        Endpoint::Node(index) => Some(EndGeometry {
            center: *layout.node_center.get(index)?,
            size: *sizes.get(index)?,
            shape: graph.nodes.get(index)?.shape,
        }),
        Endpoint::Group(group) => {
            let (x0, y0, x1, y1) = layout.group_boxes.get(group).copied().flatten()?;
            Some(EndGeometry {
                center: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
                size: (x1 - x0, y1 - y0),
                shape: Shape::Box,
            })
        }
    }
}

/// Returns the point where the line from `center` toward `toward` leaves
/// the outline of a node shape.
pub(super) fn boundary(
    shape: Shape,
    (width, height): (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
) -> (f64, f64) {
    let (dx, dy) = (toward.0 - center.0, toward.1 - center.1);
    if dx.abs() < 1e-9 && dy.abs() < 1e-9 {
        return center;
    }
    let (half_w, half_h) = (width / 2.0, height / 2.0);
    let scale = match shape {
        Shape::Diamond => 1.0 / (dx.abs() / half_w + dy.abs() / half_h),
        Shape::Circle | Shape::Ellipse => {
            1.0 / ((dx / half_w).powi(2) + (dy / half_h).powi(2)).sqrt()
        }
        _ => {
            let sx = if dx.abs() < 1e-9 {
                f64::INFINITY
            } else {
                half_w / dx.abs()
            };
            let sy = if dy.abs() < 1e-9 {
                f64::INFINITY
            } else {
                half_h / dy.abs()
            };
            sx.min(sy)
        }
    };
    (center.0 + dx * scale, center.1 + dy * scale)
}

/// Returns the point where a rectangular box meets a straight line along
/// `direction` at the lateral coordinate of `toward`.
pub(crate) fn orthogonal_rect_boundary(
    (width, height): (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
    direction: Direction,
) -> (f64, f64) {
    let (half_w, half_h) = (width / 2.0, height / 2.0);
    if direction.horizontal() {
        let lateral = (toward.1 - center.1).clamp(-half_h, half_h);
        let sign = if toward.0 >= center.0 { 1.0 } else { -1.0 };
        (center.0 + sign * half_w, center.1 + lateral)
    } else {
        let lateral = (toward.0 - center.0).clamp(-half_w, half_w);
        let sign = if toward.1 >= center.1 { 1.0 } else { -1.0 };
        (center.0 + lateral, center.1 + sign * half_h)
    }
}

/// Returns the point where the outline of a node shape meets a straight
/// line along `direction` at the lateral coordinate of `toward`.
pub(super) fn orthogonal_boundary(
    shape: Shape,
    size: (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
    direction: Direction,
) -> (f64, f64) {
    let (width, height) = size;
    let (half_lateral, half_rank, lateral, sign) = if direction.horizontal() {
        (
            height / 2.0,
            width / 2.0,
            toward.1 - center.1,
            if toward.0 >= center.0 { 1.0 } else { -1.0 },
        )
    } else {
        (
            width / 2.0,
            height / 2.0,
            toward.0 - center.0,
            if toward.1 >= center.1 { 1.0 } else { -1.0 },
        )
    };
    let lateral = lateral.clamp(-half_lateral, half_lateral);
    let depth = match shape {
        Shape::Diamond => half_rank * (1.0 - (lateral / half_lateral).abs()).max(0.0),
        Shape::Circle | Shape::Ellipse => {
            half_rank * (1.0 - (lateral / half_lateral).powi(2)).max(0.0).sqrt()
        }
        _ => half_rank,
    };
    if direction.horizontal() {
        (center.0 + sign * depth, center.1 + lateral)
    } else {
        (center.0 + lateral, center.1 + sign * depth)
    }
}
