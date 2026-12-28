//! Group boxes in the layered layout.
//!
//! A group box reaches over each rank from its first member to its last
//! member. [`fill_spans`] gives the group an empty item in each of these
//! ranks that has no member, so the order of a rank also says on which side
//! of the box each other item is. [`Bounds`] then keeps the items and the
//! boxes apart while the coordinates change.

use super::coordinate::{Grid, isotonic, separation};
use super::{Group, Item, Layout, Rect, group_title_extent};
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::Direction;

/// How the groups nest.
pub(super) struct Tree {
    /// The groups around each group, the outermost first and the group
    /// itself last.
    pub(super) paths: Vec<Vec<usize>>,
    /// The innermost group of each node.
    pub(super) node_group: Vec<Option<usize>>,
}

impl Tree {
    pub(super) fn new(
        groups: &[Group],
        members: &[Vec<usize>],
        count: usize,
        budget: &Budget,
    ) -> crate::StrResult<Tree> {
        let mut parent: Vec<Option<usize>> = vec![None; groups.len()];
        let mut node_group: Vec<Option<usize>> = vec![None; count];
        let mut has = vec![false; count];
        for (index, group) in groups.iter().enumerate() {
            let record = |slot: &mut Option<usize>| {
                if slot.is_none_or(|old| groups[old].depth <= group.depth) {
                    *slot = Some(index);
                }
            };
            has.fill(false);
            for &member in &members[index] {
                budget.step()?;
                has[member] = true;
                record(&mut node_group[member]);
            }
            for (child, other) in groups.iter().enumerate() {
                budget.step()?;
                if other.depth > group.depth && members[child].iter().all(|&member| has[member]) {
                    record(&mut parent[child]);
                }
            }
        }
        // The depth falls with each step to a parent, so each walk ends.
        let mut paths = Vec::with_capacity(groups.len());
        for group in 0..groups.len() {
            let mut path = vec![group];
            let mut at = group;
            while let Some(next) = parent[at] {
                path.push(next);
                at = next;
            }
            path.reverse();
            paths.push(path);
        }
        Ok(Tree { paths, node_group })
    }

    /// The innermost group that has both groups.
    pub(super) fn shared(&self, a: Option<usize>, b: Option<usize>) -> Option<usize> {
        let (a, b) = (path_of(&self.paths, a), path_of(&self.paths, b));
        common(a, b).checked_sub(1).map(|last| a[last])
    }
}

fn path_of(paths: &[Vec<usize>], group: Option<usize>) -> &[usize] {
    group.map_or(&[], |group| &paths[group])
}

/// The number of groups that two paths share.
fn common(a: &[usize], b: &[usize]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// Gives each group an empty item in each rank of its span with no member.
pub(super) fn fill_spans(layers: &mut [Vec<Item>], paths: &[Vec<usize>]) {
    let spans = spans(layers, paths);
    // The deepest groups come first: their items also fill the outer groups.
    let deepest = paths.iter().map(Vec::len).max().unwrap_or(0);
    for depth in (1..=deepest).rev() {
        for (group, path) in paths.iter().enumerate() {
            let Some((first, last)) = spans[group].filter(|_| path.len() == depth) else {
                continue;
            };
            for layer in &mut layers[first..=last] {
                if !layer
                    .iter()
                    .any(|item| path_of(paths, item.group).contains(&group))
                {
                    layer.push(Item {
                        node: None,
                        along: 0.0,
                        across: 0.0,
                        group: Some(group),
                        order: layer.len(),
                    });
                }
            }
        }
    }
}

/// The first and the last layer of each group.
fn spans(layers: &[Vec<Item>], paths: &[Vec<usize>]) -> Vec<Option<(usize, usize)>> {
    let mut spans: Vec<Option<(usize, usize)>> = vec![None; paths.len()];
    for (index, layer) in layers.iter().enumerate() {
        for item in layer {
            for &group in path_of(paths, item.group) {
                let first = spans[group].map_or(index, |(first, _)| first);
                spans[group] = Some((first, index));
            }
        }
    }
    spans
}

/// A side of a group box along the ranks. A coordinate on the `End` side
/// counts with the opposite sign, so one rule serves both sides.
#[derive(Clone, Copy)]
enum Side {
    Start,
    End,
}

impl Side {
    fn sign(self) -> f64 {
        match self {
            Side::Start => 1.0,
            Side::End => -1.0,
        }
    }
}

const NOWHERE: [f64; 2] = [f64::NEG_INFINITY; 2];

/// Two values of each group in each layer, with the largest of all layers.
struct Peaks {
    groups: usize,
    max_tree: Vec<[f64; 2]>,
}

impl Peaks {
    const ROOT: usize = 1;

    fn new(groups: usize, layers: usize) -> Peaks {
        Peaks {
            groups,
            max_tree: vec![NOWHERE; 2 * layers * groups],
        }
    }

    fn set(&mut self, layer: usize, values: &[[f64; 2]]) {
        for (group, &value) in values.iter().enumerate() {
            let mut value = value;
            let first_leaf = self.max_tree.len() / self.groups / 2;
            let mut node = first_leaf + layer;
            while self.max_tree[node * self.groups + group] != value {
                self.max_tree[node * self.groups + group] = value;
                if node == Self::ROOT {
                    break;
                }
                let sibling = self.max_tree[(node ^ 1) * self.groups + group];
                value = [value[0].max(sibling[0]), value[1].max(sibling[1])];
                node /= 2;
            }
        }
    }

    fn top(&self, group: usize, side: Side) -> f64 {
        self.max_tree[Self::ROOT * self.groups + group][side as usize]
    }
}

/// An item directly beside a group, in the same outer group.
#[derive(Clone, Copy)]
struct NeighbourItem {
    slot: usize,
    group: usize,
    side: Side,
}

struct Title {
    along: f64,
    across: f64,
    at: f64,
}

/// The places of the group boxes, and the limits that they give the items.
pub(super) struct Bounds<'a> {
    pub(super) metrics: &'a super::Metrics,
    layers: &'a [Vec<Item>],
    paths: &'a [Vec<usize>],
    orders: Vec<Vec<usize>>,
    gaps: Vec<Vec<f64>>,
    spans: Vec<Option<(usize, usize)>>,
    /// The space from the border of a group to its content.
    along_pad: [f64; 2],
    across_pad: [f64; 2],
    titles: Vec<Title>,
    direction: Direction,
    /// How far the items of each group reach to its end and, with the
    /// opposite sign, to its start.
    reach: Peaks,
    title_reach: Vec<[f64; 2]>,
    neighbour_groups: Vec<[Vec<usize>; 2]>,
    neighbour_items: Vec<Vec<NeighbourItem>>,
    neighbour_reach: Peaks,
}

impl<'a> Bounds<'a> {
    pub(super) fn new(
        layout: Layout<'a>,
        layers: &'a [Vec<Item>],
        groups: &[Group],
        paths: &'a [Vec<usize>],
    ) -> Bounds<'a> {
        let Layout { direction, metrics } = layout;
        let mut band = 0.0;
        let mut titles = Vec::with_capacity(groups.len());
        for group in groups {
            let width = group_title_extent(&group.title);
            if width > 0.0 {
                band = metrics.drawing.line_height + 6.0;
            }
            let (along, across) = if direction.horizontal() {
                (0.0, width)
            } else {
                (width, 0.0)
            };
            titles.push(Title {
                along,
                across,
                at: 0.0,
            });
        }
        let plain = [metrics.group_pad; 2];
        let (along_pad, across_pad) = match direction {
            Direction::TopBottom => (plain, [metrics.group_pad + band, metrics.group_pad]),
            Direction::BottomTop => (plain, [metrics.group_pad, metrics.group_pad + band]),
            _ => ([metrics.group_pad + band, metrics.group_pad], plain),
        };
        Bounds {
            metrics,
            layers,
            paths,
            orders: Vec::new(),
            gaps: Vec::new(),
            spans: spans(layers, paths),
            along_pad,
            across_pad,
            titles,
            direction,
            reach: Peaks::new(groups.len(), layers.len()),
            title_reach: vec![NOWHERE; groups.len()],
            neighbour_groups: Vec::new(),
            neighbour_items: Vec::new(),
            neighbour_reach: Peaks::new(groups.len(), layers.len()),
        }
    }

    /// Packs the items at the start of their ranks.
    pub(super) fn start(
        &mut self,
        orders: Vec<Vec<usize>>,
        along: &mut [Vec<f64>],
        budget: &Budget,
    ) {
        self.orders = orders;
        self.gaps = (0..self.layers.len())
            .map(|layer| self.gaps(layer))
            .collect();
        self.find_neighbours();
        for layer in 0..self.layers.len() {
            self.measure_neighbours(layer, along);
        }
        for _ in 0..self.paths.len() * 2 + 2 {
            let mut moved = false;
            for layer in 0..self.layers.len() {
                if budget.status().is_err() {
                    return;
                }
                self.lift(layer);
                let mut cursor = 0.0_f64;
                for (at, &slot) in self.orders[layer].iter().enumerate() {
                    cursor = (cursor + self.gaps[layer][at])
                        .max(along[layer][slot])
                        .max(self.limit(layer, at, Side::Start));
                    moved |= cursor > along[layer][slot] + 1e-6;
                    along[layer][slot] = cursor;
                }
                self.measure(layer, along);
            }
            for group in 0..self.titles.len() {
                let limit = self.border(group, Side::Start);
                let at = self.titles[group]
                    .at
                    .max(limit + self.titles[group].along / 2.0);
                moved |= at > self.titles[group].at + 1e-6;
                self.titles[group].at = at;
            }
            self.measure_titles();
            if !moved {
                break;
            }
        }
        for gaps in &mut self.gaps {
            let mut offset = 0.0;
            for gap in gaps {
                offset += *gap;
                *gap = offset;
            }
        }
    }

    pub(super) fn wishes(
        &self,
        layer: usize,
        wish: impl Fn(usize) -> (f64, f64),
    ) -> Vec<(f64, f64)> {
        self.orders[layer]
            .iter()
            .zip(&self.gaps[layer])
            .map(|(&slot, &offset)| {
                let (target, weight) = wish(slot);
                (target - offset, weight)
            })
            .collect()
    }

    fn find_neighbours(&mut self) {
        let mut groups = Vec::with_capacity(self.paths.len());
        groups.resize_with(self.paths.len(), || [Vec::new(), Vec::new()]);
        let mut items = vec![Vec::new(); self.layers.len()];
        let mut runs = vec![None; self.paths.len()];
        for (layer, order) in self.orders.iter().enumerate() {
            runs.fill(None);
            for (at, &slot) in order.iter().enumerate() {
                for &group in path_of(self.paths, self.layers[layer][slot].group) {
                    runs[group] = Some((runs[group].map_or(at, |(first, _)| first), at));
                }
            }
            for (group, run) in runs.iter().enumerate() {
                let Some((first, last)) = *run else {
                    continue;
                };
                for (side, at) in [(Side::Start, first), (Side::End, last)] {
                    let Some(slot) = self.beside(layer, at, side) else {
                        continue;
                    };
                    let path = path_of(self.paths, self.layers[layer][slot].group);
                    let level = self.paths[group].len() - 1;
                    if common(path, &self.paths[group]) < level {
                        continue;
                    }
                    if let Some(&neighbour) = path.get(level) {
                        let known: &mut Vec<usize> = &mut groups[group][side as usize];
                        if !known.contains(&neighbour) {
                            known.push(neighbour);
                        }
                    } else {
                        items[layer].push(NeighbourItem { slot, group, side });
                    }
                }
            }
        }
        self.neighbour_groups = groups;
        self.neighbour_items = items;
    }

    /// Moves the items of a layer as near to their wishes as the gaps and
    /// the other layers permit.
    pub(super) fn settle(&mut self, layer: usize, wishes: &[(f64, f64)], along: &mut [Vec<f64>]) {
        if !self.paths.is_empty() {
            self.lift(layer);
        }
        let offsets = &self.gaps[layer];
        let mut values = isotonic(wishes);
        if !self.paths.is_empty() {
            let mut low = f64::NEG_INFINITY;
            for (at, value) in values.iter_mut().enumerate() {
                low = low.max(self.limit(layer, at, Side::Start) - offsets[at]);
                *value = value.max(low);
            }
            let mut high = f64::INFINITY;
            for (at, value) in values.iter_mut().enumerate().rev() {
                high = high.min(-self.limit(layer, at, Side::End) - offsets[at]);
                *value = value.min(high);
            }
        }
        for ((&slot, value), offset) in self.orders[layer].iter().zip(values).zip(offsets) {
            along[layer][slot] = value + offset;
        }
        if self.paths.is_empty() {
            return;
        }
        self.measure(layer, along);
        for group in 0..self.titles.len() {
            if self.titles[group].along == 0.0
                || !self.spans[group].is_some_and(|(first, last)| (first..=last).contains(&layer))
            {
                continue;
            }
            let half = self.titles[group].along / 2.0;
            let start = -self.reach.top(group, Side::End);
            let low = self.border(group, Side::Start) + half;
            let high = -self.border(group, Side::End) - half;
            self.titles[group].at = (start + half).max(low).min(high);
        }
        self.measure_titles();
    }

    /// The middle of a group box along the ranks.
    pub(super) fn middle(&self, group: usize) -> f64 {
        (self.far(group, Side::Start) - self.far(group, Side::End)) / 2.0
    }

    fn gaps(&self, layer: usize) -> Vec<f64> {
        let items = &self.layers[layer];
        let order = &self.orders[layer];
        let mut gaps = vec![0.0; order.len()];
        for (at, pair) in order.windows(2).enumerate() {
            let (a, b) = (&items[pair[0]], &items[pair[1]]);
            let (path_a, path_b) = (path_of(self.paths, a.group), path_of(self.paths, b.group));
            let shared = common(path_a, path_b);
            let (ends, starts) = (path_a.len() - shared, path_b.len() - shared);
            gaps[at + 1] = if ends + starts == 0 {
                separation(a, b, self.metrics.node_gap)
            } else {
                (a.along + b.along) / 2.0
                    + self.metrics.group_gap
                    + ends as f64 * self.along_pad[1]
                    + starts as f64 * self.along_pad[0]
            };
        }
        gaps
    }

    /// Removes the items of a layer from all limits until the next
    /// [`Bounds::measure`] of the layer.
    fn lift(&mut self, layer: usize) {
        let nowhere = vec![NOWHERE; self.paths.len()];
        self.reach.set(layer, &nowhere);
        self.neighbour_reach.set(layer, &nowhere);
    }

    fn measure(&mut self, layer: usize, along: &[Vec<f64>]) {
        let mut reach = vec![NOWHERE; self.paths.len()];
        for (item, &at) in self.layers[layer].iter().zip(&along[layer]) {
            if !item.is_empty() {
                self.widen(&mut reach, item.group, at, item.along, 0);
            }
        }
        self.reach.set(layer, &reach);
        self.measure_neighbours(layer, along);
    }

    fn measure_neighbours(&mut self, layer: usize, along: &[Vec<f64>]) {
        let mut reach = vec![NOWHERE; self.paths.len()];
        for &NeighbourItem { slot, group, side } in &self.neighbour_items[layer] {
            reach[group][side as usize] =
                along[layer][slot] * side.sign() + self.layers[layer][slot].along / 2.0;
        }
        self.neighbour_reach.set(layer, &reach);
    }

    fn measure_titles(&mut self) {
        let mut reach = vec![NOWHERE; self.paths.len()];
        for (group, title) in self.titles.iter().enumerate() {
            if title.along > 0.0 && self.spans[group].is_some() {
                // The title width includes the space at its own border.
                self.widen(&mut reach, Some(group), title.at, title.along, 1);
            }
        }
        self.title_reach = reach;
    }

    /// Adds a content of `size` at `at` to each group around it. The `free`
    /// innermost groups need no space around the content.
    fn widen(&self, reach: &mut [[f64; 2]], group: Option<usize>, at: f64, size: f64, free: usize) {
        for (levels, &group) in path_of(self.paths, group).iter().rev().enumerate() {
            let levels = (levels + 1).saturating_sub(free) as f64;
            let [end, start] = &mut reach[group];
            *end = end.max(at + size / 2.0 + levels * self.along_pad[1]);
            *start = start.max(size / 2.0 - at + levels * self.along_pad[0]);
        }
    }

    /// How far a group reaches away from `side`.
    fn far(&self, group: usize, side: Side) -> f64 {
        self.reach
            .top(group, side)
            .max(self.title_reach[group][side as usize])
    }

    /// The item before (`Start`) or after (`End`) a place of a layer.
    fn beside(&self, layer: usize, at: usize, side: Side) -> Option<usize> {
        let at = match side {
            Side::Start => at.checked_sub(1)?,
            Side::End => at + 1,
        };
        self.orders[layer].get(at).copied()
    }

    /// The smallest value that the border of a group can have on `side`.
    fn border(&self, group: usize, side: Side) -> f64 {
        let mut limit = f64::NEG_INFINITY;
        for &group in &self.paths[group] {
            let beside = self.neighbour_groups[group][side as usize]
                .iter()
                .map(|&neighbour| self.far(neighbour, side))
                .fold(self.neighbour_reach.top(group, side), f64::max);
            limit = (limit + self.along_pad[side as usize]).max(beside + self.metrics.group_gap);
        }
        limit
    }

    /// The smallest value that an item can have on `side`, from the group
    /// boxes that reach over its layer.
    fn limit(&self, layer: usize, at: usize, side: Side) -> f64 {
        let items = &self.layers[layer];
        let item = &items[self.orders[layer][at]];
        let beside = self
            .beside(layer, at, side)
            .and_then(|slot| items[slot].group);
        if item.group == beside {
            return f64::NEG_INFINITY;
        }
        let path = path_of(self.paths, item.group);
        let beside = path_of(self.paths, beside);
        let shared = common(path, beside);
        let limit = if shared < path.len() {
            self.border(path[path.len() - 1], side) + self.along_pad[side as usize]
        } else if let Some(&sibling) = beside.get(shared) {
            self.far(sibling, side) + self.metrics.group_gap
        } else {
            return f64::NEG_INFINITY;
        };
        limit + item.along / 2.0
    }

    /// The start of the drawing along the ranks.
    pub(super) fn min_along(&self, along: &[Vec<f64>]) -> f64 {
        let mut min = f64::INFINITY;
        let centers = self.metrics.drawing.orthogonal_edges
            && self
                .layers
                .iter()
                .flatten()
                .all(|item| item.group.is_none());
        for (layer, coords) in self.layers.iter().zip(along) {
            for (item, &at) in layer.iter().zip(coords) {
                min = min.min(if centers { at } else { at - item.along / 2.0 });
            }
        }
        if !centers {
            for group in 0..self.paths.len() {
                min = min.min(-self.far(group, Side::End));
            }
        }
        min
    }

    pub(super) fn shift(&mut self, by: f64) {
        for reach in self.reach.max_tree.iter_mut().chain(&mut self.title_reach) {
            reach[0] += by;
            reach[1] -= by;
        }
    }

    /// The space after a layer that the borders of the groups need.
    pub(super) fn rank_gap(&self, layer: usize, label_room: f64) -> f64 {
        let borders = |layer: usize, side: usize| {
            let mut widest = 0.0_f64;
            for path in self.paths {
                let mut width = 0.0;
                for &group in path {
                    if let Some((first, last)) = self.spans[group]
                        && [first, last][side] == layer
                    {
                        width += self.across_pad[side] + self.overflow(group, side);
                    }
                }
                widest = widest.max(width);
            }
            widest
        };
        let total = borders(layer, 1) + borders(layer + 1, 0);
        if total > 0.0 {
            total + label_room.max(28.0)
        } else {
            0.0
        }
    }

    /// How much a title across the ranks is longer than its group.
    fn overflow(&self, group: usize, side: usize) -> f64 {
        let title_side = usize::from(self.direction == Direction::LeftRight);
        let Some((first, last)) = self.spans[group].filter(|_| side == title_side) else {
            return 0.0;
        };
        let size: f64 = self.layers[first..=last]
            .iter()
            .map(|layer| super::coordinate::thickness(layer))
            .sum();
        let size =
            size + (last - first) as f64 * self.metrics.rank_gap + 2.0 * self.metrics.group_pad;
        (self.titles[group].across - size).max(0.0)
    }

    /// The box of each group with a member.
    pub(super) fn boxes(&self, grid: &Grid) -> Vec<Option<Rect>> {
        let mut across = vec![[f64::NEG_INFINITY; 2]; self.paths.len()];
        for (layer, band) in self.layers.iter().zip(&grid.bands) {
            let at = band.center;
            for item in layer {
                if item.node.is_none() {
                    continue;
                }
                let path = path_of(self.paths, item.group);
                for (levels, &group) in path.iter().rev().enumerate() {
                    let levels = levels as f64 + 1.0;
                    let [end, start] = &mut across[group];
                    *end = end.max(at + item.across / 2.0 + levels * self.across_pad[1]);
                    *start = start.max(item.across / 2.0 - at + levels * self.across_pad[0]);
                }
            }
        }
        (0..self.paths.len())
            .map(|group| {
                let [end, start] = across[group];
                if !end.is_finite() {
                    return None;
                }
                let a = grid.to_xy((-self.far(group, Side::End), -start));
                let b = grid.to_xy((self.far(group, Side::Start), end));
                let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
                let x1 = x1.max(x0 + self.titles[group].across);
                Some((x0, a.1.min(b.1), x1, a.1.max(b.1)))
            })
            .collect()
    }
}

pub(super) fn merge(bounds: Option<Rect>, other: Rect) -> Rect {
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
