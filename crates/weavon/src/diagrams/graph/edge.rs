//! Edge lines and edge labels of the graph diagrams.

use weavon_ast::SortCold as _;

use super::{Endpoint, Layout, Shape};
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::layout::{BoxLayout, Rect};
use crate::diagrams::svg::{Anchor, LINE_HEIGHT, Paint, Svg, label_lines, label_size};

type Point = (f64, f64);

/// The largest distance between two parallel edges.
const PARALLEL_GAP: f64 = 16.0;

/// The largest distance between the labels of two parallel edges.
const MAX_BOW: f64 = 160.0;

/// The edges that link the same two nodes with no virtual point.
#[derive(Clone, Copy, Default)]
struct Parallel {
    total: usize,
    number: usize,
    /// The largest size of a label across the edges.
    label: f64,
}

/// The points of an edge from a node to itself, on the right side of its box.
fn self_loop(center: Point, (width, height): Point, shape: Shape, number: usize) -> Vec<Point> {
    let (x, y) = center;
    let start = x + reach_at(shape, true, (height / 2.0, width / 2.0), height / 4.0);
    let right = x + width / 2.0 + 24.0 + 8.0 * number as f64;
    let (top, bottom) = (y - height / 4.0, y + height / 4.0);
    vec![(start, top), (right, top), (right, bottom), (start, bottom)]
}

/// The distance that the largest of `labels` adds between two ranks.
pub(crate) fn label_room(labels: &[Option<&str>]) -> f64 {
    const MAX_LINES: usize = 5;
    let lines = labels
        .iter()
        .flatten()
        .map(|label| label_lines(label).len());
    match lines.max() {
        Some(lines) => lines.min(MAX_LINES) as f64 * LINE_HEIGHT + 6.0,
        None => 0.0,
    }
}

/// Draws an edge label centered at `(x, y)`.
fn draw_edge_label(svg: &mut Svg, x: f64, y: f64, lines: &[String], (width, height): Point) {
    // Mermaid draws the label background in light gray at half opacity.
    svg.rect_painted(
        x - width / 2.0 - 6.0,
        y - height / 2.0 - 2.0,
        width + 12.0,
        height + 4.0,
        (height + 4.0) / 2.0,
        "#cccccc",
        Paint {
            stroke: Some("none"),
            opacity: Some("0.5"),
            ..Paint::default()
        },
        false,
    );
    svg.text(x, y, lines, Anchor::Middle, false);
}

/// The place and the outline of the end of an edge.
pub(crate) struct End {
    pub(crate) center: Point,
    pub(crate) size: Point,
    pub(crate) shape: Shape,
    /// A group box takes an edge at each place of its side.
    pub(crate) wide: bool,
}

impl BoxLayout {
    pub(crate) fn node_end(&self, index: usize, sizes: &[Point], shape: Shape) -> Option<End> {
        Some(End {
            center: *self.node_center.get(index)?,
            size: *sizes.get(index)?,
            shape,
            wide: false,
        })
    }

    pub(crate) fn group_end(&self, group: usize) -> Option<End> {
        let (x0, y0, x1, y1) = self.group_boxes.get(group).copied().flatten()?;
        Some(End {
            center: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            size: (x1 - x0, y1 - y0),
            shape: Shape::Box,
            wide: true,
        })
    }
}

/// How far an outline reaches from the center at `offset` along a side.
/// `half` is half the size along the side and half the size away from it.
fn reach_at(shape: Shape, horizontal: bool, half: Point, offset: f64) -> f64 {
    let part = (offset / half.0).abs().min(1.0);
    match shape {
        Shape::Diamond => half.1 * (1.0 - part),
        Shape::Circle | Shape::Ellipse => half.1 * (1.0 - part * part).sqrt(),
        Shape::Stadium if horizontal => half.1 - half.0 * (1.0 - (1.0 - part * part).sqrt()),
        Shape::Hexagon if horizontal => half.1 - 12.0 * part,
        _ => half.1,
    }
}

/// Returns the point where the line from `center` toward `toward` leaves
/// the outline of a node shape.
fn boundary(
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

/// Swaps the axes when the ranks go from left to right, so that the first
/// value is along the rank and the second is across it.
fn turn((x, y): Point, horizontal: bool) -> Point {
    if horizontal { (y, x) } else { (x, y) }
}

/// The point where an edge toward `toward` leaves the side of `end` that
/// faces the next rank. The point moves a little toward the target, so the
/// edges of one node spread over its side.
fn port(end: &End, toward: Point, shift: Option<f64>, horizontal: bool) -> Point {
    let center = turn(end.center, horizontal);
    let size = turn(end.size, horizontal);
    let half = (size.0 / 2.0, size.1 / 2.0);
    let target = turn(toward, horizontal);
    let away = target.1 - center.1;
    let offset = if let Some(shift) = shift {
        if away.abs() <= half.1 {
            return boundary(end.shape, end.size, end.center, toward);
        }
        let (pull, limit) = if end.wide { (1.0, 0.9) } else { (0.2, 0.6) };
        ((target.0 - center.0) * pull).clamp(-half.0 * limit, half.0 * limit) + shift
    } else {
        (target.0 - center.0).clamp(-half.0, half.0)
    };
    let reach = reach_at(end.shape, horizontal, half, offset);
    turn(
        (center.0 + offset, center.1 + reach * away.signum()),
        horizontal,
    )
}

/// Whether the segment from `a` to `b` enters a box.
pub(super) fn enters(a: Point, b: Point, rect: &Rect) -> bool {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (from, to, min, max) in [(a.0, b.0, rect.0, rect.2), (a.1, b.1, rect.1, rect.3)] {
        let delta = to - from;
        if delta.abs() < 1e-9 {
            if from <= min || from >= max {
                return false;
            }
            continue;
        }
        let (enter, leave) = ((min - from) / delta, (max - from) / delta);
        low = low.max(enter.min(leave));
        high = high.min(enter.max(leave));
    }
    low < high
}

/// The bends that keep the segment from `port` to `next` out of the nodes.
/// A node beside the node of the port needs one bend after it. A node in the
/// way needs one bend before it and one bend after it.
fn detour(
    points: &mut Vec<Point>,
    port: Point,
    next: Point,
    own: &End,
    nodes: &[Rect],
    horizontal: bool,
) {
    let (start, target) = (turn(port, horizontal), turn(next, horizontal));
    let away = (target.1 - start.1).signum();
    let hit = nodes
        .iter()
        .filter(|rect| {
            let inside = rect.0 < own.center.0
                && own.center.0 < rect.2
                && rect.1 < own.center.1
                && own.center.1 < rect.3;
            !inside && enters(port, next, rect)
        })
        .map(|rect| {
            let (low, high) = (
                turn((rect.0, rect.1), horizontal),
                turn((rect.2, rect.3), horizontal),
            );
            let (near, far) = if away < 0.0 {
                (-high.1, -low.1)
            } else {
                (low.1, high.1)
            };
            (low.0, near, high.0, far)
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let Some((left, near, right, far)) = hit else {
        return;
    };
    let (near, far) = (near - 4.0, far + 4.0);
    if far >= target.1 * away {
        return;
    }
    let bend = |across: f64, along: f64| turn((across, along * away), horizontal);
    if near < start.1 * away {
        points.push(bend(start.0, far));
        return;
    }
    let middle = f64::midpoint(start.0, target.0);
    let side = if middle - left < right - middle {
        left - 12.0
    } else {
        right + 12.0
    };
    points.push(bend(side, near));
    points.push(bend(side, far));
}

/// The points of each edge, or an empty list for an edge with no place.
pub(crate) fn route(
    layout: Layout<'_>,
    pairs: &[(Endpoint, Endpoint)],
    middles: &[Vec<Point>],
    end: &dyn Fn(Endpoint) -> Option<End>,
    labels: &[Option<&str>],
    nodes: &[Rect],
    budget: &Budget,
) -> crate::StrResult<Vec<Vec<Point>>> {
    let horizontal = layout.direction.horizontal();
    let key = |index: usize| {
        let (a, b) = pairs[index];
        if a <= b { (a, b) } else { (b, a) }
    };
    let mut direct = Vec::new();
    for (index, middle) in middles.iter().take(pairs.len()).enumerate() {
        if middle.is_empty() {
            direct.push(index);
        }
    }
    direct.sort_cold_by_key(|&i| key(i));
    let mut parallel = vec![Parallel::default(); pairs.len()];
    for group in direct.chunk_by(|&a, &b| key(a) == key(b)) {
        let mut width = 0.0_f64;
        for &i in group {
            if let Some(&Some(label)) = labels.get(i) {
                width = width.max(turn(label_size(&label_lines(label)), horizontal).0 + 16.0);
            }
        }
        for (number, &i) in group.iter().enumerate() {
            parallel[i] = Parallel {
                total: group.len(),
                number,
                label: width,
            };
        }
    }
    let mut routes = Vec::with_capacity(pairs.len());
    for ((&(source, target), middle), group) in pairs.iter().zip(middles).zip(parallel) {
        budget.step()?;
        let (Some(from), Some(to)) = (end(source), end(target)) else {
            routes.push(Vec::new());
            continue;
        };
        let (number, total) = (group.number, group.total.max(1));
        if source == target {
            routes.push(self_loop(from.center, from.size, from.shape, number));
            continue;
        }
        let side = turn(from.size, horizontal)
            .0
            .min(turn(to.size, horizontal).0);
        let gap = PARALLEL_GAP.min(side * 0.7 / total as f64);
        let place = number as f64 - (total - 1) as f64 / 2.0;
        let shift =
            (!layout.metrics.drawing.orthogonal_edges || middle.is_empty()).then_some(place * gap);
        let first = middle.first().copied().unwrap_or(to.center);
        let start = port(&from, first, shift, horizontal);
        let last = middle.last().copied().unwrap_or(from.center);
        let finish = port(&to, last, shift, horizontal);
        let mut points = Vec::with_capacity(middle.len() + 6);
        points.push(start);
        if shift.is_none() {
            points.extend_from_slice(middle);
            points.push(finish);
            dedup(&mut points);
            routes.push(simplify(points));
            continue;
        }
        let next = middle.first().copied().unwrap_or(finish);
        detour(&mut points, start, next, &from, nodes, horizontal);
        points.extend_from_slice(middle);
        let last = points[points.len() - 1];
        let from_end = points.len();
        detour(&mut points, finish, last, &to, nodes, horizontal);
        points[from_end..].reverse();
        // Parallel edges with labels bow out, so each label is on its edge.
        if total > 1 && group.label > gap && points.len() == 1 {
            let middle = turn(
                (
                    f64::midpoint(start.0, finish.0),
                    f64::midpoint(start.1, finish.1),
                ),
                horizontal,
            );
            let bow = place * (group.label.min(MAX_BOW) - gap);
            points.push(turn((middle.0 + bow, middle.1), horizontal));
        }
        points.push(finish);
        routes.push(simplify(points));
    }
    Ok(routes)
}

pub(super) fn dedup(points: &mut Vec<Point>) {
    points.dedup_by(|a, b| (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05);
}

/// Removes each point that is on the line between its neighbours, so a line
/// has a bend only where its direction changes.
fn simplify(mut points: Vec<Point>) -> Vec<Point> {
    let mut kept = 0;
    for index in 0..points.len() {
        let point = points[index];
        if kept > 0 && index + 1 < points.len() {
            let before: Point = points[kept - 1];
            let after = points[index + 1];
            let (dx, dy) = (after.0 - before.0, after.1 - before.1);
            let length = dx.hypot(dy);
            let off = (dx * (point.1 - before.1) - dy * (point.0 - before.0)).abs();
            if off <= length * 0.75 || length < 0.05 {
                continue;
            }
        }
        points[kept] = point;
        kept += 1;
    }
    points.truncate(kept);
    points
}

/// A label of an edge, the edge index among the routes, and the label text.
pub(crate) struct EdgeLabel<'a> {
    pub(crate) route: usize,
    pub(crate) points: Vec<Point>,
    pub(crate) label: &'a str,
}

/// The fractions of an edge that a label tries, nearest to the middle first.
const LABEL_FRACTIONS: [f64; 7] = [0.5, 0.38, 0.62, 0.26, 0.74, 0.16, 0.84];
const LABEL_ACROSS_FACTORS: [f64; 9] = [0.0, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];

/// The labels go last, so a line does not cross them.
pub(crate) fn draw_edge_labels(
    svg: &mut Svg,
    labels: Vec<EdgeLabel>,
    obstacles: &[Rect],
    routes: &[Vec<Point>],
    budget: &Budget,
) -> crate::StrResult<()> {
    let mut taken: Vec<Rect> = Vec::new();

    for EdgeLabel {
        route,
        points,
        label,
    } in labels
    {
        if budget.spent() {
            break;
        }
        let lines = label_lines(label);
        let (width, height) = svg.metrics.label_size(&lines);
        let size = (width + 12.0, height + 4.0);
        let anchor = free_anchor(
            &points,
            LabelRoutes {
                own: route,
                all: routes,
            },
            size,
            &taken,
            obstacles,
            svg.metrics.orthogonal_edges,
            budget,
        );
        taken.push((
            anchor.0 - size.0 / 2.0,
            anchor.1 - size.1 / 2.0,
            anchor.0 + size.0 / 2.0,
            anchor.1 + size.1 / 2.0,
        ));
        draw_edge_label(svg, anchor.0, anchor.1, &lines, (width, height));
    }
    budget.check()
}

fn boxes_overlap(a: &Rect, b: &Rect) -> bool {
    a.2.min(b.2) > a.0.max(b.0) && a.3.min(b.3) > a.1.max(b.1)
}

/// The boxes `(x0, y0, x1, y1)` of the nodes at `centers` with `sizes`.
pub(crate) fn node_boxes(centers: &[(f64, f64)], sizes: &[(f64, f64)]) -> Vec<Rect> {
    centers
        .iter()
        .zip(sizes)
        .map(|(&(x, y), &(width, height))| {
            (
                x - width / 2.0,
                y - height / 2.0,
                x + width / 2.0,
                y + height / 2.0,
            )
        })
        .collect()
}

/// Returns a place for the center of a label box of `size` near the edge
/// `points` that overlaps no box in `taken` and no box in `obstacles`.
struct LabelRoutes<'a> {
    own: usize,
    all: &'a [Vec<Point>],
}

fn free_anchor(
    points: &[(f64, f64)],
    routes: LabelRoutes<'_>,
    size: (f64, f64),
    taken: &[Rect],
    obstacles: &[Rect],
    orthogonal: bool,
    budget: &Budget,
) -> (f64, f64) {
    let path = EdgePath::new(points);
    let free = |anchor: (f64, f64)| {
        let candidate = (
            anchor.0 - size.0 / 2.0,
            anchor.1 - size.1 / 2.0,
            anchor.0 + size.0 / 2.0,
            anchor.1 + size.1 / 2.0,
        );
        !taken.iter().any(|other| boxes_overlap(&candidate, other))
            && !obstacles
                .iter()
                .any(|other| boxes_overlap(&candidate, other))
            && !routes.all.iter().enumerate().any(|(index, other)| {
                index != routes.own
                    && other
                        .windows(2)
                        .any(|pair| enters(pair[0], pair[1], &candidate))
            })
    };
    let margin = ((size.1 + 8.0) / path.total).min(0.12);
    for (ring, factor) in LABEL_ACROSS_FACTORS.into_iter().enumerate() {
        let factor = if orthogonal {
            factor
        } else {
            ring as f64 / 2.0
        };
        if budget.spent() {
            break;
        }
        for &fraction in &LABEL_FRACTIONS {
            let (point, direction) = path.at(fraction.clamp(margin, 1.0 - margin));
            let normal = (-direction.1, direction.0);
            let step = size.0 * normal.0.abs() + size.1 * normal.1.abs() + 8.0;
            let sides = [factor, -factor];
            let sides = if factor == 0.0 {
                &sides[..1]
            } else {
                &sides[..]
            };
            for &side in sides {
                let anchor = (
                    point.0 + normal.0 * step * side,
                    point.1 + normal.1 * step * side,
                );
                if free(anchor) {
                    return anchor;
                }
            }
        }
    }
    // Stack the label below every box, so it overlaps none.
    let bottom = taken
        .iter()
        .chain(obstacles)
        .map(|other| other.3)
        .fold(f64::NEG_INFINITY, f64::max);
    let ((x, _), _) = path.at(0.5);
    let y = if bottom.is_finite() {
        bottom + size.1 / 2.0 + 8.0
    } else {
        0.0
    };
    (x, y)
}

/// A polyline with the length of each segment, to find a place on it.
struct EdgePath<'a> {
    points: &'a [(f64, f64)],
    lengths: Vec<f64>,
    total: f64,
}

impl<'a> EdgePath<'a> {
    fn new(points: &'a [(f64, f64)]) -> EdgePath<'a> {
        let lengths: Vec<f64> = points
            .windows(2)
            .map(|pair| ((pair[1].0 - pair[0].0).powi(2) + (pair[1].1 - pair[0].1).powi(2)).sqrt())
            .collect();
        let total = lengths.iter().sum();
        EdgePath {
            points,
            lengths,
            total,
        }
    }

    /// Returns the point at `fraction` of the length and the unit direction
    /// of the segment there.
    fn at(&self, fraction: f64) -> ((f64, f64), (f64, f64)) {
        let first = self.points.first().copied().unwrap_or((0.0, 0.0));
        if self.total <= 0.0 {
            return (first, (0.0, 0.0));
        }
        let mut left = self.total * fraction.clamp(0.0, 1.0);
        for (pair, &length) in self.points.windows(2).zip(&self.lengths) {
            if left <= length && length > 0.0 {
                let t = left / length;
                let direction = (
                    (pair[1].0 - pair[0].0) / length,
                    (pair[1].1 - pair[0].1) / length,
                );
                return (
                    (
                        pair[0].0 + (pair[1].0 - pair[0].0) * t,
                        pair[0].1 + (pair[1].1 - pair[0].1) * t,
                    ),
                    direction,
                );
            }
            left -= length;
        }
        (self.points.last().copied().unwrap_or(first), (0.0, 0.0))
    }
}
