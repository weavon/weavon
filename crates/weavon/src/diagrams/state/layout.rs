//! Layout and SVG drawing of state diagrams.

use super::{NodeKind, NoteSide, StateDiagram, StateScope};
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::{
    BoxLayout, Connections, Direction, EdgeLabel, End, Endpoint, Layout, Shape, compute_layout,
    label_room, node_boxes as place_boxes, route,
};
use crate::diagrams::metrics::MERMAID_LINE_HEIGHT as LINE_HEIGHT;
use crate::diagrams::metrics::Metrics;
use crate::diagrams::svg::{
    Anchor, FONT_SIZE, Marker, Paint, Stroke, Svg, label_lines, text_width,
};

const COMP_HEADER_H: f64 = 28.0;
const COMP_PAD: f64 = 18.0;
const DESC_FONT: f64 = 12.0;
const DESC_ROW_H: f64 = 18.0;
const START_R: f64 = 8.0;
const END_OUTER_R: f64 = 10.0;
const END_INNER_R: f64 = 6.0;
const REGION_GAP: f64 = COMP_PAD * 2.0;

pub(super) struct ScopeLayout {
    sizes: Vec<(f64, f64)>,
    layout: BoxLayout,
    width: f64,
    height: f64,
    dividers: Vec<Divider>,
}

pub(super) fn compute_scope_layout(
    diagram: &StateDiagram,
    scope_idx: usize,
    children: &[Option<ScopeLayout>],
    budget: &Budget,
) -> crate::StrResult<ScopeLayout> {
    let Some(scope) = diagram.scopes.get(scope_idx) else {
        return Err(cold!("missing state scope").into());
    };
    let sizes: Vec<(f64, f64)> = scope
        .nodes
        .iter()
        .map(|node| measure_node(node, children))
        .collect();
    let options = Layout {
        direction: scope.direction,
        metrics: &Metrics::MERMAID,
    };
    let label_room = label_room(
        &scope
            .edges
            .iter()
            .map(|edge| edge.label.as_deref())
            .collect::<Vec<_>>(),
        options,
    );
    let mut layout = BoxLayout {
        node_center: vec![(0.0, 0.0); sizes.len()],
        edge_middle: vec![Vec::new(); scope.edges.len()],
        group_boxes: Vec::new(),
        group_order: Vec::new(),
        bounds: (0.0, 0.0, 0.0, 0.0),
    };
    let mut placed: Option<Bounds> = None;
    let mut dividers = Vec::new();
    // Each region has a layout of its own. A transition between two regions
    // is a straight line.
    for region in scope.regions() {
        budget.step()?;
        let mut inside = Vec::new();
        let mut pairs = Vec::new();
        for (i, edge) in scope.edges.iter().enumerate() {
            if region.contains(&edge.from) && region.contains(&edge.to) {
                inside.push(i);
                pairs.push((
                    Endpoint::Node(edge.from - region.start),
                    Endpoint::Node(edge.to - region.start),
                ));
            }
        }
        let part = compute_layout(
            options,
            sizes.get(region.clone()).unwrap_or_default(),
            &pairs,
            &[],
            label_room,
            diagram.limits,
            budget,
        )?;
        let extent = part
            .edge_middle
            .iter()
            .flatten()
            .fold(part.bounds, |all, &(x, y)| union(all, (x, y, x, y)));
        let (dx, dy) = match placed {
            None => (0.0, 0.0),
            Some(placed) => {
                let (divider, shift) = next_region(scope.direction, placed, extent);
                dividers.push(divider);
                shift
            }
        };
        for (node, &(x, y)) in region.zip(&part.node_center) {
            if let Some(center) = layout.node_center.get_mut(node) {
                *center = (x + dx, y + dy);
            }
        }
        for (&edge, mut middle) in inside.iter().zip(part.edge_middle) {
            for (x, y) in &mut middle {
                *x += dx;
                *y += dy;
            }
            layout.edge_middle[edge] = middle;
        }
        let (x0, y0, x1, y1) = extent;
        let moved = (x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        placed = Some(placed.map_or(moved, |all| union(all, moved)));
    }
    layout.bounds = placed.unwrap_or_default();
    let (min_x, min_y, max_x, max_y) = layout.bounds;
    let width = (max_x - min_x).max(0.0);
    let height = (max_y - min_y).max(0.0);
    Ok(ScopeLayout {
        sizes,
        layout,
        width,
        height,
        dividers,
    })
}

type Bounds = (f64, f64, f64, f64);

#[derive(Debug, Clone, Copy)]
enum Divider {
    Vertical(f64),
    Horizontal(f64),
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

/// Places the next concurrent region after the placed regions, across the
/// flow, with its first rank in line with theirs.
fn next_region(direction: Direction, placed: Bounds, region: Bounds) -> (Divider, (f64, f64)) {
    let (px0, py0, px1, py1) = placed;
    let (x0, y0, x1, y1) = region;
    let after_x = px1 + REGION_GAP - x0;
    let after_y = py1 + REGION_GAP - y0;
    let between_x = px1 + REGION_GAP / 2.0;
    let between_y = py1 + REGION_GAP / 2.0;
    match direction {
        Direction::TopBottom => (Divider::Vertical(between_x), (after_x, py0 - y0)),
        Direction::BottomTop => (Divider::Vertical(between_x), (after_x, py1 - y1)),
        Direction::LeftRight => (Divider::Horizontal(between_y), (px0 - x0, after_y)),
        Direction::RightLeft => (Divider::Horizontal(between_y), (px1 - x1, after_y)),
    }
}

fn measure_node(node: &NodeKind, children: &[Option<ScopeLayout>]) -> (f64, f64) {
    match node {
        NodeKind::Start => (START_R * 2.0 + 4.0, START_R * 2.0 + 4.0),
        NodeKind::End => (END_OUTER_R * 2.0 + 4.0, END_OUTER_R * 2.0 + 4.0),
        NodeKind::Choice => (44.0, 44.0),
        NodeKind::ForkJoin => (64.0, 12.0),
        NodeKind::Simple {
            label,
            descriptions,
        } => {
            let desc_scale = DESC_FONT / FONT_SIZE;
            let mut w = text_width(label) + 28.0;
            for d in descriptions {
                w = w.max(text_width(d) * desc_scale + 24.0);
            }
            let width = w.max(84.0);
            let height = if descriptions.is_empty() {
                LINE_HEIGHT + 18.0
            } else {
                LINE_HEIGHT + 14.0 + descriptions.len() as f64 * DESC_ROW_H + 8.0
            };
            (width, height)
        }
        NodeKind::Composite { label, scope } => {
            let title_w = text_width(label) + 32.0;
            if let Some(child) = children.get(*scope).and_then(Option::as_ref)
                && child.width > 0.0
            {
                let width = (child.width + COMP_PAD * 2.0).max(title_w).max(140.0);
                let height = COMP_HEADER_H + child.height + COMP_PAD * 2.0;
                (width, height)
            } else {
                (title_w.max(120.0), COMP_HEADER_H + 40.0)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Transitions<'a> {
    pub(super) labels: Vec<EdgeLabel<'a>>,
    pub(super) routes: Vec<Vec<(f64, f64)>>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "the recursion passes one drawing state as separate parts"
)]
pub(super) fn draw_scope<'a>(
    diagram: &'a StateDiagram,
    scope_idx: usize,
    layouts: &[Option<ScopeLayout>],
    offset: (f64, f64),
    svg: &mut Svg,
    transitions: &mut Transitions<'a>,
    node_boxes: &mut Vec<(f64, f64, f64, f64)>,
    budget: &Budget,
) -> crate::StrResult<()> {
    let theme = svg.theme();
    let (Some(sl), Some(scope)) = (
        layouts.get(scope_idx).and_then(Option::as_ref),
        diagram.scopes.get(scope_idx),
    ) else {
        return Ok(());
    };
    let shift = |(x, y): (f64, f64)| (x + offset.0, y + offset.1);

    // Draw nodes (composite boxes drawn first, then their children inside).
    for ((node, &center), &(w, h)) in scope
        .nodes
        .iter()
        .zip(&sl.layout.node_center)
        .zip(&sl.sizes)
    {
        budget.step()?;
        let (cx, cy) = shift(center);
        let left = cx - w / 2.0;
        let top = cy - h / 2.0;
        // A composite is a container, so only its children are obstacles.
        if !matches!(node, NodeKind::Composite { .. }) {
            node_boxes.push((left, top, left + w, top + h));
        }
        match node {
            NodeKind::Start => {
                svg.circle(cx, cy, START_R, theme.ink, theme.ink);
            }
            NodeKind::End => {
                svg.circle(cx, cy, END_OUTER_R, theme.background, theme.ink);
                svg.circle(cx, cy, END_INNER_R, theme.ink, theme.ink);
            }
            NodeKind::Choice => {
                svg.polygon(
                    &[(cx, top), (left + w, cy), (cx, top + h), (left, cy)],
                    theme.node_fill,
                );
            }
            NodeKind::ForkJoin => {
                svg.rect(left, cy - 4.0, w, 8.0, 2.0, theme.ink, false);
            }
            NodeKind::Simple {
                label,
                descriptions,
            } => {
                svg.rect(left, top, w, h, 10.0, theme.node_fill, false);
                if descriptions.is_empty() {
                    svg.text(cx, cy, std::slice::from_ref(label), Anchor::Middle, true);
                } else {
                    let header_h = LINE_HEIGHT + 12.0;
                    svg.text(
                        cx,
                        top + header_h / 2.0,
                        std::slice::from_ref(label),
                        Anchor::Middle,
                        true,
                    );
                    svg.line((left, top + header_h), (left + w, top + header_h), false);
                    for (i, desc) in descriptions.iter().enumerate() {
                        let y = top + header_h + 4.0 + (i as f64 + 0.5) * DESC_ROW_H;
                        svg.text_styled(
                            left + 12.0,
                            y,
                            desc,
                            Anchor::Start,
                            DESC_FONT,
                            theme.ink,
                            false,
                            false,
                        );
                    }
                }
            }
            NodeKind::Composite {
                label,
                scope: child,
            } => {
                let palette_index = child.saturating_sub(1);
                let (outer_fill, header_fill, stroke) = match theme.neo_color(palette_index) {
                    Some((fill, stroke)) => (fill, fill, stroke),
                    None => (theme.surface_alt, theme.node_fill, theme.ink),
                };
                svg.rect_styled(left, top, w, h, 10.0, outer_fill, stroke, false);
                svg.rect_styled(
                    left,
                    top,
                    w,
                    COMP_HEADER_H,
                    10.0,
                    header_fill,
                    stroke,
                    false,
                );
                svg.line_styled(
                    (left, top + COMP_HEADER_H),
                    (left + w, top + COMP_HEADER_H),
                    stroke,
                    false,
                );
                svg.text(
                    cx,
                    top + COMP_HEADER_H / 2.0,
                    std::slice::from_ref(label),
                    Anchor::Middle,
                    true,
                );
                if let Some(child_sl) = layouts.get(*child).and_then(Option::as_ref) {
                    let (cmin_x, cmin_y, _, _) = child_sl.layout.bounds;
                    let inner_x = left + (w - child_sl.width) / 2.0 - cmin_x;
                    let inner_y = top + COMP_HEADER_H + COMP_PAD - cmin_y;
                    for &divider in &child_sl.dividers {
                        let (from, to) = match divider {
                            Divider::Vertical(x) => {
                                ((x + inner_x, top + COMP_HEADER_H), (x + inner_x, top + h))
                            }
                            Divider::Horizontal(y) => {
                                ((left, y + inner_y), (left + w, y + inner_y))
                            }
                        };
                        let divider_stroke = if theme.neo_color(palette_index).is_some() {
                            stroke
                        } else {
                            theme.grid_axis
                        };
                        svg.line_styled(from, to, divider_stroke, true);
                    }
                    draw_scope(
                        diagram,
                        *child,
                        layouts,
                        (inner_x, inner_y),
                        svg,
                        transitions,
                        node_boxes,
                        budget,
                    )?;
                }
            }
        }
    }

    // Draw transitions in this scope.
    let mut edges = Connections::new(scope.edges.len());
    for edge in &scope.edges {
        edges.push(
            Endpoint::Node(edge.from),
            Endpoint::Node(edge.to),
            edge.label.as_deref(),
        );
    }
    let boxes = place_boxes(&sl.layout.node_center, &sl.sizes);
    let routes = route(
        Layout {
            direction: scope.direction,
            metrics: &Metrics::MERMAID,
        },
        &edges.pairs,
        &sl.layout.edge_middle,
        &|end| state_end(scope, sl, end.node()?),
        &edges.labels,
        &boxes,
        budget,
    )?;
    for (edge, mut points) in scope.edges.iter().zip(routes) {
        budget.step()?;
        for point in &mut points {
            *point = shift(*point);
        }
        svg.polyline_rounded(
            &points,
            Paint::default(),
            Stroke::Solid,
            None,
            Some(Marker::Arrow),
        );
        if let Some(label) = &edge.label {
            transitions.labels.push(EdgeLabel {
                route: transitions.routes.len(),
                label: label.as_str(),
            });
        }
        transitions.routes.push(points);
    }

    draw_notes(scope, sl, offset, svg);
    Ok(())
}

fn draw_notes(scope: &StateScope, sl: &ScopeLayout, offset: (f64, f64), svg: &mut Svg) {
    let theme = svg.theme();
    for note in &scope.notes {
        let (Some(&center), Some(&(w, _))) = (
            sl.layout.node_center.get(note.target),
            sl.sizes.get(note.target),
        ) else {
            continue;
        };
        let (cx, cy) = (center.0 + offset.0, center.1 + offset.1);
        let lines = label_lines(&note.text);
        let (text_w, text_h) = Metrics::MERMAID.label_size(&lines);
        let note_w = text_w + 20.0;
        let note_h = text_h + 10.0;
        let left = match note.side {
            NoteSide::Right => cx + w / 2.0 + 12.0,
            NoteSide::Left => cx - w / 2.0 - 12.0 - note_w,
        };
        let top = cy - note_h / 2.0;
        svg.rect_styled(
            left,
            top,
            note_w,
            note_h,
            2.0,
            theme.note_fill,
            theme.note_stroke,
            false,
        );
        for (i, line) in lines.iter().enumerate() {
            svg.text_styled(
                left + 10.0,
                top + 5.0 + (i as f64 + 0.5) * LINE_HEIGHT,
                line,
                Anchor::Start,
                FONT_SIZE,
                theme.ink,
                false,
                false,
            );
        }
    }
}

/// The outline that a transition meets at a state.
fn state_end(scope: &StateScope, sl: &ScopeLayout, index: usize) -> Option<End> {
    let (shape, inset) = match scope.nodes.get(index)? {
        NodeKind::Start | NodeKind::End => (Shape::Circle, 2.0),
        NodeKind::Choice => (Shape::Diamond, 0.0),
        NodeKind::ForkJoin => (Shape::Box, 2.0),
        NodeKind::Simple { .. } | NodeKind::Composite { .. } => (Shape::Box, 0.0),
    };
    let mut end = sl.layout.node_end(index, &sl.sizes, shape)?;
    end.size = (end.size.0 - inset * 2.0, end.size.1 - inset * 2.0);
    Some(end)
}
