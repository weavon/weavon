//! Edge lines and edge labels of the graph diagrams.

use weavon_ast::SortCold as _;

use super::{Direction, Endpoint, Layout, Shape};
use crate::diagrams::budget::Budget;
use crate::diagrams::chart::wrap;
use crate::diagrams::graph::layout::{BoxLayout, Rect};
use crate::diagrams::svg::{
    Anchor, FONT_SIZE, LINE_HEIGHT, Paint, Svg, label_lines, label_size, text_width,
};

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

/// The widest line of an edge label before the label wraps.
const EDGE_LABEL_WIDTH: f64 = 160.0;

/// The lines of an edge label, with long lines wrapped to fit a lane.
fn edge_label_lines(label: &str, mermaid: bool) -> Vec<String> {
    let source = label_lines(label);
    if !mermaid
        || source
            .iter()
            .all(|line| text_width(line) <= EDGE_LABEL_WIDTH)
    {
        return source;
    }
    let mut lines = Vec::new();
    for line in source {
        if text_width(&line) > EDGE_LABEL_WIDTH {
            lines.extend(wrap(&line, EDGE_LABEL_WIDTH, FONT_SIZE));
        } else {
            lines.push(line);
        }
    }
    lines
}

/// The distance that the largest of `labels` adds between two ranks.
pub(crate) fn label_room(labels: &[Option<&str>], layout: Layout<'_>) -> f64 {
    const MAX_LINES: usize = 5;
    const MARKER_ROOM: f64 = 14.0;
    let mermaid = layout.metrics.drawing.orthogonal_edges;
    let mut room = 0.0_f64;
    for label in labels.iter().flatten() {
        let lines = edge_label_lines(label, mermaid);
        room = room.max(lines.len().min(MAX_LINES) as f64 * LINE_HEIGHT + 6.0);
        if mermaid && layout.direction.horizontal() {
            let width = label_size(&lines).0 + 12.0;
            room = room.max(width + 2.0 * MARKER_ROOM - layout.metrics.rank_gap);
        }
    }
    room
}

/// Draws an edge label centered at `(x, y)`.
fn draw_edge_label(svg: &mut Svg, x: f64, y: f64, lines: &[String], (width, height): Point) {
    let theme = svg.theme();
    let mermaid = svg.metrics.orthogonal_edges;
    let (w, h) = (width + 12., height + 4.);
    let (left, top) = (x - w / 2., y - h / 2.);
    // Mask the label's own route before painting its translucent tint.
    svg.rect_styled(
        left,
        top,
        w,
        h,
        h / 2.,
        theme.background,
        if mermaid { "none" } else { theme.ink },
        false,
    );
    const TINT: &str = "#cccccc";
    if mermaid && theme.ink != TINT {
        svg.rect_painted(
            left,
            top,
            w,
            h,
            h / 2.,
            TINT,
            Paint {
                stroke: Some("none"),
                opacity: Some("0.5"),
                ..Paint::default()
            },
            false,
        );
    }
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
                width = width.max(
                    turn(
                        label_size(&edge_label_lines(
                            label,
                            layout.metrics.drawing.orthogonal_edges,
                        )),
                        horizontal,
                    )
                    .0 + 16.0,
                );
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

pub(crate) struct EdgeLabel<'a> {
    pub(crate) route: usize,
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
    group_boxes: &[Option<Rect>],
    routes: &[Vec<Point>],
    direction: Direction,
    budget: &Budget,
) -> crate::StrResult<()> {
    let areas = LabelAreas {
        obstacles,
        group_boxes,
        routes,
    };
    let aligned = if svg.metrics.orthogonal_edges {
        aligned_anchors(&labels, svg, direction, areas, budget)?
    } else {
        Vec::new()
    };
    let mut taken = Vec::with_capacity(labels.len());

    for (index, EdgeLabel { route, label }) in labels.into_iter().enumerate() {
        if budget.spent() {
            break;
        }
        let lines = edge_label_lines(label, svg.metrics.orthogonal_edges);
        let (width, height) = svg.metrics.label_size(&lines);
        let size = (width + 12.0, height + 4.0);
        let own = LabelRoutes {
            own: route,
            all: if svg.metrics.orthogonal_edges {
                routes
            } else {
                &[]
            },
        };
        let anchor = aligned
            .get(index)
            .copied()
            .flatten()
            .filter(|&anchor| anchor_free(anchor, size, own, &taken, obstacles))
            .unwrap_or_else(|| {
                free_anchor(
                    &routes[route],
                    own,
                    size,
                    &taken,
                    obstacles,
                    svg.metrics.orthogonal_edges,
                    budget,
                )
            });
        taken.push(label_box(anchor, size));
        draw_edge_label(svg, anchor.0, anchor.1, &lines, (width, height));
    }
    budget.check()
}

fn label_box(anchor: Point, size: Point) -> Rect {
    (
        anchor.0 - size.0 / 2.0,
        anchor.1 - size.1 / 2.0,
        anchor.0 + size.0 / 2.0,
        anchor.1 + size.1 / 2.0,
    )
}

fn anchor_free(
    anchor: Point,
    size: Point,
    routes: LabelRoutes<'_>,
    taken: &[Rect],
    obstacles: &[Rect],
) -> bool {
    let candidate = label_box(anchor, size);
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
}

#[derive(Clone, Copy)]
struct LabelAreas<'a> {
    obstacles: &'a [Rect],
    group_boxes: &'a [Option<Rect>],
    routes: &'a [Vec<Point>],
}

/// A segment of an edge along the rank direction where a label can sit.
struct LabelSlot {
    across: f64,
    intervals: Vec<(f64, f64)>,
    inside_group: bool,
}

fn subtract_interval(intervals: &mut Vec<(f64, f64)>, (low, high): (f64, f64)) {
    if high <= low {
        return;
    }
    let mut split = None;
    intervals.retain_mut(|(from, to)| {
        if high <= *from || low >= *to {
            return true;
        }
        if low > *from {
            if high < *to {
                split = Some((high, *to));
            }
            *to = low;
            true
        } else {
            *from = high;
            high < *to
        }
    });
    if let Some(part) = split {
        intervals.push(part);
    }
}

/// The segments of each edge along the rank direction where its label fits.
fn label_slots(
    points: &[Point],
    size: Point,
    own: usize,
    horizontal: bool,
    areas: LabelAreas<'_>,
    budget: &Budget,
) -> crate::StrResult<Vec<LabelSlot>> {
    let (flow_size, across_size) = if horizontal {
        (size.0, size.1)
    } else {
        (size.1, size.0)
    };
    let along = |point: Point| {
        if horizontal {
            (point.0, point.1)
        } else {
            (point.1, point.0)
        }
    };
    let rect_bounds = |rect: &Rect| {
        if horizontal {
            (rect.0, rect.1, rect.2, rect.3)
        } else {
            (rect.1, rect.0, rect.3, rect.2)
        }
    };
    let mut slots = Vec::new();
    for pair in points.windows(2) {
        budget.step()?;
        let (start, end) = (along(pair[0]), along(pair[1]));
        if (end.1 - start.1).abs() > 0.1 {
            continue;
        }
        let across = start.1;
        let low = start.0.min(end.0) + flow_size / 2.0;
        let high = start.0.max(end.0) - flow_size / 2.0;
        if high - low <= 0.5 {
            continue;
        }
        let middle = f64::midpoint(start.0, end.0);
        let (x, y) = if horizontal {
            (middle, across)
        } else {
            (across, middle)
        };
        let inside_group = areas
            .group_boxes
            .iter()
            .flatten()
            .any(|group| group.0 < x && x < group.2 && group.1 < y && y < group.3);
        let across_low = across - across_size / 2.0;
        let across_high = across + across_size / 2.0;
        let mut intervals = vec![(low, high)];
        for rect in areas.obstacles {
            let (flow0, across0, flow1, across1) = rect_bounds(rect);
            if across_high > across0 && across_low < across1 {
                subtract_interval(
                    &mut intervals,
                    (flow0 - flow_size / 2.0, flow1 + flow_size / 2.0),
                );
            }
        }
        for (index, route) in areas.routes.iter().enumerate() {
            if intervals.is_empty() {
                break;
            }
            budget.step()?;
            if index == own {
                continue;
            }
            for segment in route.windows(2) {
                let (a, b) = (along(segment[0]), along(segment[1]));
                let (flow_low, flow_high) = (a.0.min(b.0), a.0.max(b.0));
                let (segment_low, segment_high) = (a.1.min(b.1), a.1.max(b.1));
                if (b.1 - a.1).abs() < 0.1 {
                    if a.1 > across_low && a.1 < across_high {
                        subtract_interval(
                            &mut intervals,
                            (flow_low - flow_size / 2.0, flow_high + flow_size / 2.0),
                        );
                    }
                } else if (b.0 - a.0).abs() < 0.1
                    && (segment_high > across_low && segment_low < across_high)
                {
                    subtract_interval(
                        &mut intervals,
                        (a.0 - flow_size / 2.0, a.0 + flow_size / 2.0),
                    );
                }
            }
        }
        intervals.retain(|&(from, to)| to - from > 1e-6);
        if !intervals.is_empty() {
            slots.push(LabelSlot {
                across,
                intervals,
                inside_group,
            });
        }
    }
    if slots.iter().any(|slot| slot.inside_group) {
        slots.retain(|slot| slot.inside_group);
    }
    Ok(slots)
}

/// The labels that can share `row` without their boxes overlapping.
fn select_on_row(
    row: f64,
    horizontal: bool,
    remaining: &[usize],
    slots: &[Vec<LabelSlot>],
    sizes: &[Point],
    middles: &[Point],
) -> Vec<(usize, Point)> {
    const LABEL_GAP: f64 = 4.0;
    let mut candidates: Vec<(usize, Point, f64, f64)> = Vec::new();
    for &index in remaining {
        let half = if horizontal {
            sizes[index].1 / 2.0
        } else {
            sizes[index].0 / 2.0
        };
        let mut chosen: Option<(f64, Point, f64, f64)> = None;
        for slot in &slots[index] {
            if !slot
                .intervals
                .iter()
                .any(|&(from, to)| row >= from && row <= to)
            {
                continue;
            }
            let anchor = if horizontal {
                (row, slot.across)
            } else {
                (slot.across, row)
            };
            let dx = anchor.0 - middles[index].0;
            let dy = anchor.1 - middles[index].1;
            let distance = dx * dx + dy * dy;
            let low = slot.across - half;
            let high = slot.across + half;
            if chosen.is_none_or(|(best, _, _, _)| distance < best) {
                chosen = Some((distance, anchor, low, high));
            }
        }
        if let Some((_, anchor, low, high)) = chosen {
            candidates.push((index, anchor, low, high));
        }
    }
    candidates.sort_cold_by(|a, b| {
        a.3.total_cmp(&b.3)
            .then(a.2.total_cmp(&b.2))
            .then(a.0.cmp(&b.0))
    });
    let mut selected = Vec::new();
    let mut last_high = f64::NEG_INFINITY;
    for (index, anchor, low, high) in candidates {
        if low >= last_high + LABEL_GAP {
            selected.push((index, anchor));
            last_high = high;
        }
    }
    selected
}

/// The places where several labels share a row (`TB`, `BT`) or a column
/// (`LR`, `RL`) on their edges.
fn aligned_anchors(
    labels: &[EdgeLabel],
    svg: &Svg,
    direction: Direction,
    areas: LabelAreas<'_>,
    budget: &Budget,
) -> crate::StrResult<Vec<Option<Point>>> {
    let mut aligned = vec![None; labels.len()];
    if labels.len() < 2 {
        return Ok(aligned);
    }
    let horizontal = direction.horizontal();
    let mut sizes = Vec::with_capacity(labels.len());
    let mut middles = Vec::with_capacity(labels.len());
    let mut slots = Vec::with_capacity(labels.len());
    for edge in labels {
        let lines = edge_label_lines(edge.label, true);
        let (width, height) = svg.metrics.label_size(&lines);
        let size = (width + 12.0, height + 4.0);
        sizes.push(size);
        middles.push(EdgePath::new(&areas.routes[edge.route]).at(0.5).0);
        slots.push(label_slots(
            &areas.routes[edge.route],
            size,
            edge.route,
            horizontal,
            areas,
            budget,
        )?);
    }
    let mut remaining: Vec<usize> = (0..labels.len())
        .filter(|&index| !slots[index].is_empty())
        .collect();
    while remaining.len() >= 2 && !budget.spent() {
        let mut events: Vec<(f64, i32, usize)> = Vec::new();
        for &index in &remaining {
            budget.step()?;
            for slot in &slots[index] {
                for &(from, to) in &slot.intervals {
                    events.push((from, 1, index));
                    events.push((to, -1, index));
                }
            }
        }
        events.sort_cold_by(|a, b| a.0.total_cmp(&b.0));
        let mut counts = vec![0_u32; labels.len()];
        let mut active = 0_usize;
        let mut best = Vec::new();
        let mut position = 0;
        while position < events.len() {
            let coordinate = events[position].0;
            while position < events.len() && events[position].0 == coordinate {
                let (_, change, index) = events[position];
                let before = counts[index];
                if change > 0 {
                    counts[index] += 1;
                } else {
                    counts[index] = counts[index].saturating_sub(1);
                }
                if before == 0 && counts[index] > 0 {
                    active += 1;
                } else if before > 0 && counts[index] == 0 {
                    active -= 1;
                }
                position += 1;
            }
            if position >= events.len() {
                break;
            }
            let next = events[position].0;
            if next - coordinate <= 1e-6 || active < 2 || active <= best.len() {
                continue;
            }
            if budget.spent() {
                break;
            }
            budget.step()?;
            let row = f64::midpoint(coordinate, next);
            let selected = select_on_row(row, horizontal, &remaining, &slots, &sizes, &middles);
            if selected.len() < 2 {
                continue;
            }
            if selected.len() > best.len() {
                best = selected;
            }
        }
        if best.is_empty() {
            break;
        }
        for (index, anchor) in best {
            aligned[index] = Some(anchor);
        }
        remaining.retain(|&index| aligned[index].is_none());
    }
    Ok(aligned)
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

#[derive(Clone, Copy)]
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
    let free = |anchor: (f64, f64)| anchor_free(anchor, size, routes, taken, obstacles);
    let margin = ((size.1 + 8.0) / path.total).min(if orthogonal { 0.12 } else { 0.25 });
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
        .chain(routes.all.iter().flatten().map(|p| p.1))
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
