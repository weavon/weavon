//! The layered layout engine that places the nodes, edges and groups of a diagram.

use weavon_ast::SortCold as _;

use crate::diagrams::svg::{LINE_HEIGHT, label_lines, label_size};

use super::{Direction, Group, Limits, Node, Shape, VIRTUAL_POINTS_PER_EDGE, one_line};

/// The space between two ranks.
const RANK_GAP: f64 = 60.0;
/// The space between two nodes in one rank.
const NODE_GAP: f64 = 36.0;
/// The width of a virtual point.
const VIRTUAL_WIDTH: f64 = 12.0;
/// The space between a group border and its members.
const GROUP_PAD: f64 = 14.0;
/// The space between two sibling group borders.
const GROUP_GAP: f64 = 12.0;
/// The number of down and up sweeps of the ordering.
const SWEEPS: usize = 4;

/// One item of a rank: a node or a virtual point of an edge.
#[derive(Debug, Clone, Copy)]
struct Item {
    /// The node, or `None` for a virtual point.
    node: Option<usize>,
    /// The size along the rank and across the rank.
    along: f64,
    across: f64,
    /// The group key that keeps group members together.
    group: Option<usize>,
}

/// A size of a node: width and height.
pub(super) fn node_size(node: &Node) -> (f64, f64) {
    let lines = label_lines(&node.label);
    let (width, height) = label_size(&lines);
    let (width, height) = (width.max(24.0), height.max(LINE_HEIGHT));
    match node.shape {
        Shape::Box | Shape::Rounded | Shape::Plain => (width + 28.0, height + 18.0),
        Shape::Stadium => (width + 40.0, height + 18.0),
        Shape::Database => (width + 28.0, height + 30.0),
        Shape::Diamond => (width * 1.5 + 30.0, height * 1.5 + 28.0),
        Shape::Ellipse => (width * 1.3 + 24.0, height + 24.0),
        Shape::Circle => {
            let side = (width.max(height) + 24.0).max(48.0);
            (side, side)
        }
    }
}

/// Output of the shared Sugiyama layered layout engine.
pub(crate) struct BoxLayout {
    /// Center `(x, y)` of each node.
    pub(crate) node_center: Vec<(f64, f64)>,
    /// Intermediate bend points for each edge (in edge direction from -> to).
    pub(crate) edge_middle: Vec<Vec<(f64, f64)>>,
    /// Bounding box `(x0, y0, x1, y1)` of each group, if non-empty.
    pub(crate) group_boxes: Vec<Option<(f64, f64, f64, f64)>>,
    /// Group indices sorted from outer (depth 0) to inner.
    pub(crate) group_order: Vec<usize>,
    /// Overall bounding box `(min_x, min_y, max_x, max_y)` of nodes and groups.
    pub(crate) bounds: (f64, f64, f64, f64),
}

/// Runs the 5-step layered layout over pre-measured node boxes, edges, and
/// groups. Shared by flowcharts, DOT, D2, ER, Class, and State diagrams.
pub(crate) fn compute_layout(
    direction: Direction,
    sizes: &[(f64, f64)],
    edges: &[(usize, usize)],
    groups: &[Group],
    has_labels: bool,
    limits: Limits,
) -> crate::StrResult<BoxLayout> {
    let count = sizes.len();
    if count == 0 {
        return Ok(BoxLayout {
            node_center: Vec::new(),
            edge_middle: Vec::new(),
            group_boxes: Vec::new(),
            group_order: Vec::new(),
            bounds: (0.0, 0.0, 0.0, 0.0),
        });
    }
    let reversed = mark_back_edges(count, edges);
    let oriented: Vec<(usize, usize)> = edges
        .iter()
        .zip(&reversed)
        .map(|(&(from, to), &backward)| if backward { (to, from) } else { (from, to) })
        .collect();
    let rank = rank_nodes(count, &oriented);
    let ranks = insert_virtual_points(direction, sizes, &oriented, groups, &rank, limits)?;
    let place = order_layers(&ranks.layers, &ranks.chains);
    let mut grid = assign_coordinates(direction, has_labels, &ranks.layers, &place);
    separate_groups(&ranks.layers, &ranks.position, groups, &mut grid);
    let node_center: Vec<(f64, f64)> = ranks
        .position
        .iter()
        .map(|&(layer_index, slot)| {
            grid.to_xy(
                grid.centers
                    .get(layer_index)
                    .and_then(|l| l.get(slot))
                    .copied()
                    .unwrap_or((0.0, 0.0)),
            )
        })
        .collect();
    let mut group_order: Vec<usize> = (0..groups.len()).collect();
    group_order.sort_cold_by_key(|&index| groups.get(index).map_or(0, |g| g.depth));
    let group_boxes = group_boxes(groups, &group_order, &node_center, sizes);

    let edge_middle: Vec<Vec<(f64, f64)>> = ranks
        .chains
        .iter()
        .zip(&reversed)
        .map(|(chain, &backward)| {
            let mut middle: Vec<(f64, f64)> = chain
                .iter()
                .skip(1)
                .take(chain.len().saturating_sub(2))
                .filter_map(|&(layer, slot)| grid.centers.get(layer)?.get(slot).copied())
                .map(|point| grid.to_xy(point))
                .collect();
            if backward {
                middle.reverse();
            }
            middle
        })
        .collect();

    let mut overall: Option<(f64, f64, f64, f64)> = None;
    for (&(x, y), &(w, h)) in node_center.iter().zip(sizes) {
        overall = Some(merge(
            overall,
            (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0),
        ));
    }
    for gb in group_boxes.iter().flatten() {
        overall = Some(merge(overall, *gb));
    }

    Ok(BoxLayout {
        node_center,
        edge_middle,
        group_boxes,
        group_order,
        bounds: overall.unwrap_or((0.0, 0.0, 0.0, 0.0)),
    })
}

fn mark_back_edges(count: usize, edges: &[(usize, usize)]) -> Vec<bool> {
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, &(from, to)) in edges.iter().enumerate() {
        if from != to
            && let Some(list) = outgoing.get_mut(from)
        {
            list.push(index);
        }
    }
    let mut reversed = vec![false; edges.len()];
    let mut state = vec![0u8; count]; // 0 new, 1 on the stack, 2 done
    for start in 0..count {
        if state.get(start).copied().unwrap_or(2) != 0 {
            continue;
        }
        let mut stack = vec![(start, 0usize)];
        if let Some(slot) = state.get_mut(start) {
            *slot = 1;
        }
        while let Some(&mut (node, ref mut next)) = stack.last_mut() {
            if let Some(&edge) = outgoing.get(node).and_then(|v| v.get(*next)) {
                *next += 1;
                let target = edges.get(edge).map_or(0, |&(_, t)| t);
                match state.get_mut(target) {
                    Some(slot @ 0) => {
                        *slot = 1;
                        stack.push((target, 0));
                    }
                    Some(1) => {
                        if let Some(slot) = reversed.get_mut(edge) {
                            *slot = true;
                        }
                    }
                    _ => {}
                }
            } else {
                if let Some(slot) = state.get_mut(node) {
                    *slot = 2;
                }
                stack.pop();
            }
        }
    }
    reversed
}

fn rank_nodes(count: usize, oriented: &[(usize, usize)]) -> Vec<usize> {
    let mut indegree = vec![0usize; count];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(from, to) in oriented {
        if from != to {
            if let Some(list) = forward.get_mut(from) {
                list.push(to);
            }
            if let Some(deg) = indegree.get_mut(to) {
                *deg += 1;
            }
        }
    }
    let mut rank = vec![0usize; count];
    let mut ready = Vec::new();
    for (node, &degree) in indegree.iter().enumerate() {
        if degree == 0 {
            ready.push(node);
        }
    }
    while let Some(node) = ready.pop() {
        let next_rank = rank.get(node).copied().unwrap_or(0) + 1;
        for &next in forward.get(node).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(r) = rank.get_mut(next) {
                *r = (*r).max(next_rank);
            }
            if let Some(deg) = indegree.get_mut(next) {
                *deg -= 1;
                if *deg == 0 {
                    ready.push(next);
                }
            }
        }
    }
    rank
}

struct Ranks {
    layers: Vec<Vec<Item>>,
    position: Vec<(usize, usize)>,
    chains: Vec<Vec<(usize, usize)>>,
}

fn insert_virtual_points(
    direction: Direction,
    sizes: &[(f64, f64)],
    oriented: &[(usize, usize)],
    groups: &[Group],
    rank: &[usize],
    limits: Limits,
) -> crate::StrResult<Ranks> {
    let count = sizes.len();
    let rank_of = |node: usize| rank.get(node).copied().unwrap_or(0);
    let virtual_points: usize = oriented
        .iter()
        .map(|&(from, to)| rank_of(to).saturating_sub(rank_of(from) + 1))
        .sum();
    let max_virtual = limits.max_edges.saturating_mul(VIRTUAL_POINTS_PER_EDGE);
    if virtual_points > max_virtual {
        return Err(format!(
            "the long edges need more than {max_virtual} bend points (the edge limit)"
        )
        .into());
    }
    let group_of: Vec<Option<usize>> = (0..count)
        .map(|node| {
            groups
                .iter()
                .enumerate()
                .filter(|(_, group)| group.members.contains(&node))
                .max_by_key(|(_, group)| group.depth)
                .map(|(index, _)| index)
        })
        .collect();
    let horizontal = direction.horizontal();
    let rank_count = rank.iter().copied().max().map_or(0, |max| max + 1);
    let mut layers: Vec<Vec<Item>> = vec![Vec::new(); rank_count];
    for (node, ((&(width, height), &rank), &group)) in
        sizes.iter().zip(rank).zip(&group_of).enumerate()
    {
        let (along, across) = if horizontal {
            (height, width)
        } else {
            (width, height)
        };
        if let Some(layer) = layers.get_mut(rank) {
            layer.push(Item {
                node: Some(node),
                along,
                across,
                group,
            });
        }
    }
    let mut chains: Vec<Vec<(usize, usize)>> = Vec::with_capacity(oriented.len());
    let mut position: Vec<(usize, usize)> = vec![(0, 0); count];
    for (layer_index, layer) in layers.iter().enumerate() {
        for (slot, item) in layer.iter().enumerate() {
            if let Some(node) = item.node
                && let Some(pos) = position.get_mut(node)
            {
                *pos = (layer_index, slot);
            }
        }
    }
    for &(from, to) in oriented {
        let mut chain = vec![position.get(from).copied().unwrap_or((0, 0))];
        let shared = match (
            group_of.get(from).copied().flatten(),
            group_of.get(to).copied().flatten(),
        ) {
            (Some(a), Some(b)) if a == b => Some(a),
            _ => None,
        };
        for (layer_index, layer) in layers
            .iter_mut()
            .enumerate()
            .take(rank_of(to))
            .skip(rank_of(from) + 1)
        {
            layer.push(Item {
                node: None,
                along: VIRTUAL_WIDTH,
                across: 0.0,
                group: shared,
            });
            chain.push((layer_index, layer.len() - 1));
        }
        chain.push(position.get(to).copied().unwrap_or((0, 0)));
        chains.push(chain);
    }
    Ok(Ranks {
        layers,
        position,
        chains,
    })
}

fn order_layers(layers: &[Vec<Item>], chains: &[Vec<(usize, usize)>]) -> Vec<Vec<f64>> {
    let mut neighbours_up: Vec<Vec<Vec<usize>>> = layers
        .iter()
        .map(|layer| vec![Vec::new(); layer.len()])
        .collect();
    let mut neighbours_down = neighbours_up.clone();
    for chain in chains {
        for pair in chain.windows(2) {
            let &[(upper_layer, upper), (lower_layer, lower)] = pair else {
                continue;
            };
            if upper_layer + 1 == lower_layer {
                if let Some(list) = neighbours_down
                    .get_mut(upper_layer)
                    .and_then(|l| l.get_mut(upper))
                {
                    list.push(lower);
                }
                if let Some(list) = neighbours_up
                    .get_mut(lower_layer)
                    .and_then(|l| l.get_mut(lower))
                {
                    list.push(upper);
                }
            }
        }
    }
    let mut place: Vec<Vec<f64>> = layers
        .iter()
        .map(|layer| (0..layer.len()).map(|slot| slot as f64).collect())
        .collect();
    for (layer, current) in layers.iter().zip(&mut place) {
        let order: Vec<usize> = (0..layer.len()).collect();
        for (new_place, slot) in group_together(order, layer).into_iter().enumerate() {
            if let Some(value) = current.get_mut(slot) {
                *value = new_place as f64;
            }
        }
    }
    for _ in 0..SWEEPS {
        for layer_index in 1..layers.len() {
            if let Some((left, right)) = place.split_at_mut_checked(layer_index)
                && let (Some(other), Some(current), Some(neigh)) = (
                    left.last(),
                    right.first_mut(),
                    neighbours_up.get(layer_index),
                )
            {
                reorder(layer_index, neigh, other, current, layers);
            }
        }
        for layer_index in (0..layers.len().saturating_sub(1)).rev() {
            if let Some((left, right)) = place.split_at_mut_checked(layer_index + 1)
                && let (Some(current), Some(other), Some(neigh)) = (
                    left.last_mut(),
                    right.first(),
                    neighbours_down.get(layer_index),
                )
            {
                reorder(layer_index, neigh, other, current, layers);
            }
        }
    }
    place
}

fn reorder(
    layer_index: usize,
    neighbours: &[Vec<usize>],
    adjacent: &[f64],
    place: &mut [f64],
    layers: &[Vec<Item>],
) {
    let Some(layer) = layers.get(layer_index) else {
        return;
    };
    let mut keys: Vec<(f64, usize)> = neighbours
        .iter()
        .zip(place.iter())
        .enumerate()
        .map(|(slot, (list, &current))| {
            let key = if list.is_empty() {
                current
            } else {
                list.iter().filter_map(|&n| adjacent.get(n)).sum::<f64>() / list.len() as f64
            };
            (key, slot)
        })
        .collect();
    let p_of = |i: usize| place.get(i).copied().unwrap_or(0.0);
    keys.sort_cold_by(|a, b| a.0.total_cmp(&b.0).then(p_of(a.1).total_cmp(&p_of(b.1))));
    let sorted = group_together(keys.iter().map(|&(_, slot)| slot).collect(), layer);
    for (new_place, slot) in sorted.into_iter().enumerate() {
        if let Some(slot_val) = place.get_mut(slot) {
            *slot_val = new_place as f64;
        }
    }
}

struct Grid {
    direction: Direction,
    centers: Vec<Vec<(f64, f64)>>,
    total_across: f64,
}

impl Grid {
    fn to_xy(&self, (along, across): (f64, f64)) -> (f64, f64) {
        let total_across = self.total_across;
        match self.direction {
            Direction::TopBottom => (along, across),
            Direction::BottomTop => (along, total_across - across),
            Direction::LeftRight => (across, along),
            Direction::RightLeft => (total_across - across, along),
        }
    }
}

fn assign_coordinates(
    direction: Direction,
    has_labels: bool,
    layers: &[Vec<Item>],
    place: &[Vec<f64>],
) -> Grid {
    let rank_gap = if has_labels {
        RANK_GAP + 24.0
    } else {
        RANK_GAP
    };
    let mut across_start = Vec::with_capacity(layers.len());
    let mut thickness = Vec::with_capacity(layers.len());
    let mut cursor = 0.0;
    for layer in layers {
        let size = layer.iter().map(|item| item.across).fold(0.0, f64::max);
        across_start.push(cursor);
        thickness.push(size);
        cursor += size + rank_gap;
    }
    let mut centers: Vec<Vec<(f64, f64)>> = Vec::with_capacity(layers.len());
    let mut extents = Vec::with_capacity(layers.len());
    for (((layer, layer_place), &start), &thick) in
        layers.iter().zip(place).zip(&across_start).zip(&thickness)
    {
        let mut slots: Vec<usize> = (0..layer.len()).collect();
        let p_of = |i: usize| layer_place.get(i).copied().unwrap_or(0.0);
        slots.sort_cold_by(|a, b| p_of(*a).total_cmp(&p_of(*b)));
        let mut along = vec![0.0; layer.len()];
        let mut cursor = 0.0;
        let mut previous_group: Option<Option<usize>> = None;
        for slot in slots {
            let Some(&item) = layer.get(slot) else {
                continue;
            };
            if let Some(previous) = previous_group {
                cursor += NODE_GAP;
                if previous != item.group {
                    cursor += GROUP_PAD * 2.0;
                }
            }
            if let Some(val) = along.get_mut(slot) {
                *val = cursor + item.along / 2.0;
            }
            cursor += item.along;
            previous_group = Some(item.group);
        }
        extents.push(cursor);
        let middle = start + thick / 2.0;
        centers.push(along.into_iter().map(|a| (a, middle)).collect());
    }
    let widest = extents.iter().copied().fold(0.0, f64::max);
    for (layer, &extent) in centers.iter_mut().zip(&extents) {
        let shift = (widest - extent) / 2.0;
        for point in layer.iter_mut() {
            point.0 += shift;
        }
    }
    Grid {
        direction,
        centers,
        total_across: cursor - rank_gap,
    }
}

/// Moves sibling groups apart along the rank axis until their borders no
/// longer overlap. Members of one group span several ranks, and a wide member
/// in one rank can otherwise cover the group next to it in another rank.
fn separate_groups(
    layers: &[Vec<Item>],
    position: &[(usize, usize)],
    groups: &[Group],
    grid: &mut Grid,
) {
    if groups.is_empty() {
        return;
    }
    let mut spans: Vec<Option<(f64, f64)>> = vec![None; groups.len()];
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(groups[index].depth));
    for &index in &order {
        let Some(group) = groups.get(index) else {
            continue;
        };
        let mut span: Option<(f64, f64)> = None;
        for &member in &group.members {
            let Some(&(layer, slot)) = position.get(member) else {
                continue;
            };
            let Some(item) = layers.get(layer).and_then(|items| items.get(slot)) else {
                continue;
            };
            let Some(point) = grid.centers.get(layer).and_then(|items| items.get(slot)) else {
                continue;
            };
            let half = item.along / 2.0;
            span = Some(merge_span(span, (point.0 - half, point.0 + half)));
        }
        for (other_index, other) in groups.iter().enumerate() {
            if other.depth > group.depth
                && other
                    .members
                    .iter()
                    .all(|member| group.members.contains(member))
                && let Some(child) = spans.get(other_index).copied().flatten()
            {
                span = Some(merge_span(span, child));
            }
        }
        if let Some((start, end)) = span {
            spans[index] = Some((start - GROUP_PAD, end + GROUP_PAD));
        }
    }

    let mut top: Vec<usize> = (0..groups.len())
        .filter(|&index| groups.get(index).is_some_and(|group| group.depth == 0))
        .collect();
    top.sort_by(|&a, &b| {
        spans[a]
            .map(|span| span.0)
            .unwrap_or(0.0)
            .total_cmp(&spans[b].map(|span| span.0).unwrap_or(0.0))
    });
    let mut cursor = f64::NEG_INFINITY;
    for index in top {
        let Some((start, end)) = spans[index] else {
            continue;
        };
        let delta = if start < cursor { cursor - start } else { 0.0 };
        if delta > 0.0 {
            let mut moved: Vec<usize> = vec![index];
            for (other_index, other) in groups.iter().enumerate() {
                if other.depth > groups[index].depth
                    && other
                        .members
                        .iter()
                        .all(|member| groups[index].members.contains(member))
                {
                    moved.push(other_index);
                }
            }
            for (layer_index, layer) in layers.iter().enumerate() {
                for (slot, item) in layer.iter().enumerate() {
                    let belongs = item.group.is_some_and(|group| moved.contains(&group))
                        || item
                            .node
                            .is_some_and(|node| groups[index].members.contains(&node));
                    if belongs
                        && let Some(point) = grid
                            .centers
                            .get_mut(layer_index)
                            .and_then(|items| items.get_mut(slot))
                    {
                        point.0 += delta;
                    }
                }
            }
            spans[index] = Some((start + delta, end + delta));
        }
        if let Some((_, end)) = spans[index] {
            cursor = end + GROUP_GAP;
        }
    }
}

fn merge_span(span: Option<(f64, f64)>, other: (f64, f64)) -> (f64, f64) {
    match span {
        None => other,
        Some(span) => (span.0.min(other.0), span.1.max(other.1)),
    }
}

fn group_boxes(
    groups: &[Group],
    group_order: &[usize],
    node_center: &[(f64, f64)],
    sizes: &[(f64, f64)],
) -> Vec<Option<(f64, f64, f64, f64)>> {
    let mut group_boxes: Vec<Option<(f64, f64, f64, f64)>> = vec![None; groups.len()];
    for &index in group_order.iter().rev() {
        let Some(group) = groups.get(index) else {
            continue;
        };
        let mut bounds: Option<(f64, f64, f64, f64)> = None;
        for &member in &group.members {
            let (x, y) = node_center.get(member).copied().unwrap_or((0.0, 0.0));
            let (width, height) = sizes.get(member).copied().unwrap_or((0.0, 0.0));
            bounds = Some(merge(
                bounds,
                (
                    x - width / 2.0,
                    y - height / 2.0,
                    x + width / 2.0,
                    y + height / 2.0,
                ),
            ));
        }
        for (other, &child_opt) in groups.iter().zip(&group_boxes) {
            if other.depth > group.depth
                && other.members.iter().all(|m| group.members.contains(m))
                && let Some(child_box) = child_opt
            {
                bounds = Some(merge(bounds, child_box));
            }
        }
        if let Some(slot) = group_boxes.get_mut(index) {
            *slot = bounds.map(|(x0, y0, x1, y1)| {
                let title_band = if one_line(&group.title).is_empty() {
                    0.0
                } else {
                    LINE_HEIGHT + 6.0
                };
                (
                    x0 - GROUP_PAD,
                    y0 - GROUP_PAD - title_band,
                    x1 + GROUP_PAD,
                    y1 + GROUP_PAD,
                )
            });
        }
    }
    group_boxes
}
fn merge(
    bounds: Option<(f64, f64, f64, f64)>,
    other: (f64, f64, f64, f64),
) -> (f64, f64, f64, f64) {
    match bounds {
        None => other,
        Some(b) => (
            b.0.min(other.0),
            b.1.min(other.1),
            b.2.max(other.2),
            b.3.max(other.3),
        ),
    }
}

/// Orders the slots so that the members of one group are next to each
/// other, at the place of the first member.
fn group_together(order: Vec<usize>, layer: &[Item]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(order.len());
    let mut done = vec![false; layer.len()];
    for (position, &slot) in order.iter().enumerate() {
        let Some(flag) = done.get_mut(slot) else {
            continue;
        };
        if *flag {
            continue;
        }
        *flag = true;
        out.push(slot);
        if let Some(group) = layer.get(slot).and_then(|item| item.group) {
            for &other in order.iter().skip(position + 1) {
                if let Some(other_flag) = done.get_mut(other)
                    && !*other_flag
                    && layer.get(other).and_then(|item| item.group) == Some(group)
                {
                    *other_flag = true;
                    out.push(other);
                }
            }
        }
    }
    out
}
