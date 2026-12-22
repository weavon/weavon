//! Group boxes in the layered layout.
//!
//! A group box reaches over each rank from its first member to its last
//! member. [`fill_spans`] gives the group an empty item in each of these
//! ranks that has no member, so the order of a rank also says on which side
//! of the box each other item is. [`Bounds`] then keeps the items and the
//! boxes apart while the coordinates change.

use super::coordinate::{Grid, isotonic, separation};
use super::{GROUP_GAP, GROUP_PAD, Group, Item, RANK_GAP, Rect, group_title_extent};
use crate::diagrams::budget::Budget;
use crate::diagrams::graph::Direction;
use crate::diagrams::svg::LINE_HEIGHT;

/// How the groups nest.
pub(super) struct Tree {
    /// The groups around each group, the outermost first and the group
    /// itself last.
    pub(super) paths: Vec<Vec<usize>>,
    /// The innermost group of each node.
    pub(super) node_group: Vec<Option<usize>>,
}

impl Tree {
    pub(super) fn new(groups: &[Group], count: usize, budget: &Budget) -> crate::StrResult<Tree> {
        let mut parent: Vec<Option<usize>> = vec![None; groups.len()];
        let mut node_group: Vec<Option<usize>> = vec![None; count];
        for (index, group) in groups.iter().enumerate() {
            let record = |slot: &mut Option<usize>| {
                if slot.is_none_or(|old| groups[old].depth <= group.depth) {
                    *slot = Some(index);
                }
            };
            let mut has = vec![false; count];
            for &member in &group.members {
                budget.step()?;
                has[member] = true;
                record(&mut node_group[member]);
            }
            for (child, other) in groups.iter().enumerate() {
                budget.step()?;
                if other.depth > group.depth && other.members.iter().all(|&member| has[member]) {
                    record(&mut parent[child]);
                }
            }
        }
        // The depth falls with each step to a parent, so each walk ends.
        let paths = (0..groups.len())
            .map(|group| {
                let mut path: Vec<usize> =
                    std::iter::successors(Some(group), |&at| parent[at]).collect();
                path.reverse();
                path
            })
            .collect();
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

/// The places of the group boxes, and the limits that they give the items.
pub(super) struct Bounds<'a> {
    layers: &'a [Vec<Item>],
    paths: &'a [Vec<usize>],
    orders: Vec<Vec<usize>>,
    /// The first and the last place of each group in each layer.
    runs: Vec<Vec<Option<(usize, usize)>>>,
    spans: Vec<Option<(usize, usize)>>,
    /// The space from the border of a group to its content.
    along_pad: [f64; 2],
    across_pad: [f64; 2],
    /// The width of each title, where the titles go along the ranks.
    title: Vec<f64>,
    title_at: Vec<f64>,
    /// The width of each title, where the titles go across the ranks.
    across_title: Vec<f64>,
    direction: Direction,
    /// For each layer and one more entry for the titles: how far each group
    /// reaches to its end and, with the opposite sign, to its start.
    reach: Vec<Vec<[f64; 2]>>,
}

const NOWHERE: [f64; 2] = [f64::NEG_INFINITY; 2];

impl<'a> Bounds<'a> {
    pub(super) fn new(
        direction: Direction,
        layers: &'a [Vec<Item>],
        groups: &[Group],
        paths: &'a [Vec<usize>],
    ) -> Bounds<'a> {
        let extents: Vec<f64> = groups
            .iter()
            .map(|group| group_title_extent(&group.title))
            .collect();
        let band = if extents.iter().any(|&extent| extent > 0.0) {
            LINE_HEIGHT + 6.0
        } else {
            0.0
        };
        let plain = [GROUP_PAD; 2];
        let none = vec![0.0; groups.len()];
        let (along_pad, across_pad) = match direction {
            Direction::TopBottom => (plain, [GROUP_PAD + band, GROUP_PAD]),
            Direction::BottomTop => (plain, [GROUP_PAD, GROUP_PAD + band]),
            _ => ([GROUP_PAD + band, GROUP_PAD], plain),
        };
        let (title, across_title) = if direction.horizontal() {
            (none, extents)
        } else {
            (extents, none)
        };
        Bounds {
            layers,
            paths,
            orders: Vec::new(),
            runs: Vec::new(),
            spans: spans(layers, paths),
            along_pad,
            across_pad,
            title_at: vec![0.0; title.len()],
            title,
            across_title,
            direction,
            reach: vec![vec![NOWHERE; groups.len()]; layers.len() + 1],
        }
    }

    /// Packs the items at the start of their ranks. Each limit only moves
    /// an item toward the end, so the loop reaches a place for each item.
    pub(super) fn start(&mut self, orders: &[Vec<usize>], along: &mut [Vec<f64>], budget: &Budget) {
        self.orders = orders.to_vec();
        self.runs = orders
            .iter()
            .zip(self.layers)
            .map(|(order, layer)| {
                let mut runs: Vec<Option<(usize, usize)>> = vec![None; self.paths.len()];
                for (at, &slot) in order.iter().enumerate() {
                    for &group in path_of(self.paths, layer[slot].group) {
                        runs[group] = Some((runs[group].map_or(at, |(first, _)| first), at));
                    }
                }
                runs
            })
            .collect();
        for _ in 0..self.paths.len() * 2 + 2 {
            let mut moved = false;
            for layer in 0..self.layers.len() {
                if budget.spent() {
                    return;
                }
                let gaps = self.gaps(layer);
                let mut cursor = 0.0_f64;
                for (at, &slot) in orders[layer].iter().enumerate() {
                    cursor = (cursor + gaps[at]).max(along[layer][slot]).max(self.limit(
                        layer,
                        at,
                        Side::Start,
                        along,
                    ));
                    moved |= cursor > along[layer][slot] + 1e-6;
                    along[layer][slot] = cursor;
                }
                self.measure(layer, along);
            }
            for group in 0..self.title.len() {
                let limit = self.border(group, Side::Start, usize::MAX, along);
                let at = self.title_at[group].max(limit + self.title[group] / 2.0);
                moved |= at > self.title_at[group] + 1e-6;
                self.title_at[group] = at;
            }
            self.measure_titles();
            if !moved {
                break;
            }
        }
    }

    /// Moves the items of a layer as near to their wishes as the gaps and
    /// the other layers permit.
    pub(super) fn settle(
        &mut self,
        layer: usize,
        order: &[usize],
        wishes: &[(f64, f64)],
        along: &mut [Vec<f64>],
    ) {
        let mut offset = 0.0;
        let offsets: Vec<f64> = self
            .gaps(layer)
            .into_iter()
            .map(|gap| {
                offset += gap;
                offset
            })
            .collect();
        let shifted: Vec<(f64, f64)> = order
            .iter()
            .zip(&offsets)
            .map(|(&slot, offset)| (wishes[slot].0 - offset, wishes[slot].1))
            .collect();
        let mut values = isotonic(&shifted);
        if !self.paths.is_empty() {
            let mut low = f64::NEG_INFINITY;
            for (at, value) in values.iter_mut().enumerate() {
                low = low.max(self.limit(layer, at, Side::Start, along) - offsets[at]);
                *value = value.max(low);
            }
            let mut high = f64::INFINITY;
            for (at, value) in values.iter_mut().enumerate().rev() {
                high = high.min(-self.limit(layer, at, Side::End, along) - offsets[at]);
                *value = value.min(high);
            }
        }
        for ((&slot, value), offset) in order.iter().zip(values).zip(&offsets) {
            along[layer][slot] = value + offset;
        }
        if self.paths.is_empty() {
            return;
        }
        self.measure(layer, along);
        for group in 0..self.title.len() {
            if self.runs[layer][group].is_none() || self.title[group] == 0.0 {
                continue;
            }
            let half = self.title[group] / 2.0;
            let start = -self.reach[..self.layers.len()]
                .iter()
                .map(|reach| reach[group][1])
                .fold(f64::NEG_INFINITY, f64::max);
            let low = self.border(group, Side::Start, usize::MAX, along) + half;
            let high = -self.border(group, Side::End, usize::MAX, along) - half;
            self.title_at[group] = (start + half).max(low).min(high);
        }
        self.measure_titles();
    }

    /// The middle of a group box along the ranks.
    pub(super) fn middle(&self, group: usize) -> f64 {
        let far = |side| self.far(group, side, usize::MAX);
        (far(Side::Start) - far(Side::End)) / 2.0
    }

    /// The distance of each item of a layer from the item before it.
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
                separation(a, b)
            } else {
                (a.along + b.along) / 2.0
                    + GROUP_GAP
                    + ends as f64 * self.along_pad[1]
                    + starts as f64 * self.along_pad[0]
            };
        }
        gaps
    }

    /// How far each group reaches in one layer.
    fn measure(&mut self, layer: usize, along: &[Vec<f64>]) {
        let mut reach = vec![NOWHERE; self.paths.len()];
        for (item, &at) in self.layers[layer].iter().zip(&along[layer]) {
            if !item.is_empty() {
                self.widen(&mut reach, item.group, at, item.along, 0);
            }
        }
        self.reach[layer] = reach;
    }

    fn measure_titles(&mut self) {
        let mut reach = vec![NOWHERE; self.paths.len()];
        for (group, &title) in self.title.iter().enumerate() {
            if title > 0.0 && self.spans[group].is_some() {
                // The title width includes the space at its own border.
                self.widen(&mut reach, Some(group), self.title_at[group], title, 1);
            }
        }
        if let Some(last) = self.reach.last_mut() {
            *last = reach;
        }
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

    /// How far a group reaches away from `side`, without the layer `skip`.
    fn far(&self, group: usize, side: Side, skip: usize) -> f64 {
        self.reach
            .iter()
            .enumerate()
            .filter(|&(layer, _)| layer != skip)
            .map(|(_, reach)| reach[group][side as usize])
            .fold(f64::NEG_INFINITY, f64::max)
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
    /// The items of the layer `skip` do not count.
    fn border(&self, group: usize, side: Side, skip: usize, along: &[Vec<f64>]) -> f64 {
        let level = self.paths[group].len() - 1;
        let mut limit = f64::NEG_INFINITY;
        for (layer, runs) in self.runs.iter().enumerate() {
            let Some((first, last)) = runs[group] else {
                continue;
            };
            let at = match side {
                Side::Start => first,
                Side::End => last,
            };
            let Some(other) = self.beside(layer, at, side) else {
                continue;
            };
            let item = &self.layers[layer][other];
            let path = path_of(self.paths, item.group);
            if common(path, &self.paths[group]) < level {
                continue;
            }
            if let Some(&sibling) = path.get(level) {
                limit = limit.max(self.far(sibling, side, skip) + GROUP_GAP);
            } else if layer != skip {
                limit = limit.max(along[layer][other] * side.sign() + item.along / 2.0 + GROUP_GAP);
            }
        }
        if let Some(parent) = level.checked_sub(1) {
            let parent = self.paths[group][parent];
            limit =
                limit.max(self.border(parent, side, skip, along) + self.along_pad[side as usize]);
        }
        limit
    }

    /// The smallest value that an item can have on `side`, from the group
    /// boxes that reach over its layer.
    fn limit(&self, layer: usize, at: usize, side: Side, along: &[Vec<f64>]) -> f64 {
        if self.paths.is_empty() {
            return f64::NEG_INFINITY;
        }
        let item = &self.layers[layer][self.orders[layer][at]];
        let path = path_of(self.paths, item.group);
        let before = self.beside(layer, at, side).map_or(&[][..], |slot| {
            path_of(self.paths, self.layers[layer][slot].group)
        });
        let shared = common(path, before);
        let limit = if shared < path.len() {
            self.border(path[path.len() - 1], side, layer, along) + self.along_pad[side as usize]
        } else if let Some(&sibling) = before.get(shared) {
            self.far(sibling, side, layer) + GROUP_GAP
        } else {
            return f64::NEG_INFINITY;
        };
        limit + item.along / 2.0
    }

    /// The start of the drawing along the ranks.
    pub(super) fn min_along(&self, along: &[Vec<f64>]) -> f64 {
        let items = self
            .layers
            .iter()
            .zip(along)
            .flat_map(|(layer, along)| layer.iter().zip(along))
            .map(|(item, at)| at - item.along / 2.0);
        let groups = self.reach.iter().flatten().map(|reach| -reach[1]);
        items.chain(groups).fold(f64::INFINITY, f64::min)
    }

    /// Moves each group box along the ranks.
    pub(super) fn shift(&mut self, by: f64) {
        for reach in self.reach.iter_mut().flatten() {
            reach[0] += by;
            reach[1] -= by;
        }
    }

    /// The space after a layer that the borders of the groups need.
    pub(super) fn rank_gap(&self, layer: usize) -> f64 {
        let borders = |layer: usize, side: usize| {
            self.paths
                .iter()
                .map(|path| {
                    let ending = path.iter().filter(|&&group| {
                        self.spans[group].is_some_and(|(first, last)| [first, last][side] == layer)
                    });
                    ending
                        .map(|&group| self.across_pad[side] + self.overflow(group, side))
                        .sum::<f64>()
                })
                .fold(0.0, f64::max)
        };
        let total = borders(layer, 1) + borders(layer + 1, 0);
        if total > 0.0 { total + 28.0 } else { 0.0 }
    }

    /// How much a title across the ranks is longer than its group.
    fn overflow(&self, group: usize, side: usize) -> f64 {
        let title_side = usize::from(self.direction == Direction::LeftRight);
        let Some((first, last)) = self.spans[group].filter(|_| side == title_side) else {
            return 0.0;
        };
        let size: f64 = self.layers[first..=last]
            .iter()
            .map(|layer| layer.iter().map(|item| item.across).fold(0.0, f64::max))
            .sum();
        let size = size + (last - first) as f64 * RANK_GAP + 2.0 * GROUP_PAD;
        (self.across_title[group] - size).max(0.0)
    }

    /// The box of each group with a member.
    pub(super) fn boxes(&self, grid: &Grid) -> Vec<Option<Rect>> {
        let mut across = vec![[f64::NEG_INFINITY; 2]; self.paths.len()];
        for (layer, centers) in self.layers.iter().zip(&grid.centers) {
            for (item, &(_, at)) in layer.iter().zip(centers) {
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
                let a = grid.to_xy((-self.far(group, Side::End, usize::MAX), -start));
                let b = grid.to_xy((self.far(group, Side::Start, usize::MAX), end));
                let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
                let x1 = x1.max(x0 + self.across_title[group]);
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
