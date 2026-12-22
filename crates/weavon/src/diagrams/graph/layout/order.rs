//! Layer ordering for the layered layout.

use super::Item;
use crate::diagrams::budget::Budget;
use weavon_ast::SortCold as _;

/// The neighbour slots of each slot, for each layer.
type Neighbours = Vec<Vec<Vec<usize>>>;
/// The place of each slot in its layer.
type Places = Vec<Vec<f64>>;

/// How many down and up sweeps one start gets.
const SWEEPS: usize = 6;
/// How many orders the search starts from.
const STARTS: u64 = 12;
/// The largest number of items for which the search uses each start.
const MANY_ITEMS: usize = 1500;
/// How many passes the adjacent swap does after each sweep.
const TRANSPOSE_PASSES: usize = 4;

/// Orders each layer so that few edges cross. `paths` gives the groups
/// around each group, the outermost first and the group itself last. The
/// members of a group stay together, and two groups have the same order in
/// each layer.
pub(super) fn order_layers(
    layers: &[Vec<Item>],
    chains: &[Vec<(usize, usize)>],
    paths: &[Vec<usize>],
    budget: &Budget,
) -> Places {
    let borders = borders(layers, paths);
    let search = Search {
        layers,
        parts: layers
            .iter()
            .map(|layer| parts(layer, paths, (0..layer.len()).collect(), 0))
            .collect(),
        links: neighbours(layers, chains.iter().chain(&borders)),
        paths,
        budget,
    };
    let natural: Places = layers
        .iter()
        .map(|layer| (0..layer.len()).map(|slot| slot as f64).collect())
        .collect();
    let natural = search.arranged(&natural, None);
    let (mut best, mut fewest) = search.improve(natural, None);
    let items: usize = layers.iter().map(Vec::len).sum();
    let starts = if items > MANY_ITEMS { 2 } else { STARTS };
    for seed in 1..starts {
        if fewest == 0 || budget.spent() {
            break;
        }
        let start = search.arranged(&search.depth_first(seed - 1), None);
        let (other, crossings) = search.improve(start, None);
        if crossings < fewest && !budget.spent() {
            (best, fewest) = (other, crossings);
        }
    }
    if paths.is_empty() {
        return best;
    }
    let rank = search.group_rank(&best);
    let start = search.arranged(&best, Some(&rank));
    search.improve(start, Some(&rank)).0
}

/// Links the items of each group across its ranks where one of the two items
/// is empty, so an edge that changes its side of the group counts as a
/// crossing.
fn borders(layers: &[Vec<Item>], paths: &[Vec<usize>]) -> Vec<Vec<(usize, usize)>> {
    let mut links = Vec::new();
    for group in 0..paths.len() {
        let first = |layer: &Vec<Item>| {
            layer
                .iter()
                .position(|item| item.group.is_some_and(|own| paths[own].contains(&group)))
        };
        for (index, pair) in layers.windows(2).enumerate() {
            if let (Some(a), Some(b)) = (first(&pair[0]), first(&pair[1]))
                && (pair[0][a].is_empty() || pair[1][b].is_empty())
            {
                links.push(vec![(index, a), (index + 1, b)]);
            }
        }
    }
    links
}

/// A part of a layer that stays together: one item, or all items of a group.
enum Part {
    Item(usize),
    Group {
        group: usize,
        slots: Vec<usize>,
        parts: Vec<Part>,
    },
}

/// The parts of `slots`, which share their `level` outermost groups.
fn parts(layer: &[Item], paths: &[Vec<usize>], slots: Vec<usize>, level: usize) -> Vec<Part> {
    let mut found: Vec<Part> = Vec::new();
    for slot in slots {
        let outer = layer[slot]
            .group
            .and_then(|group| paths[group].get(level).copied());
        let Some(outer) = outer else {
            found.push(Part::Item(slot));
            continue;
        };
        let known = found.iter_mut().find_map(|part| match part {
            Part::Group { group, slots, .. } if *group == outer => Some(slots),
            _ => None,
        });
        match known {
            Some(slots) => slots.push(slot),
            None => found.push(Part::Group {
                group: outer,
                slots: vec![slot],
                parts: Vec::new(),
            }),
        }
    }
    for part in &mut found {
        if let Part::Group {
            slots,
            parts: inner,
            ..
        } = part
        {
            *inner = parts(layer, paths, slots.clone(), level + 1);
        }
    }
    found
}

/// Puts the slots of `parts` in the order of their keys into `out`. With a
/// `rank`, the groups among the parts have the order of the rank.
fn arrange_parts(parts: &[Part], keys: &[f64], rank: Option<&[f64]>, out: &mut Vec<usize>) {
    let mut order: Vec<(f64, &Part)> = parts
        .iter()
        .map(|part| {
            let key = match part {
                Part::Item(slot) => keys[*slot],
                Part::Group { slots, .. } => {
                    slots.iter().map(|&slot| keys[slot]).sum::<f64>() / slots.len() as f64
                }
            };
            (key, part)
        })
        .collect();
    let by_key = |a: &(f64, &Part), b: &(f64, &Part)| a.0.total_cmp(&b.0);
    if !order.is_sorted_by(|a, b| by_key(a, b).is_le()) {
        order.sort_cold_by(by_key);
    }
    if let Some(rank) = rank {
        let (at, mut groups): (Vec<usize>, Vec<(f64, &Part)>) = order
            .iter()
            .enumerate()
            .filter_map(|(at, &(_, part))| match part {
                Part::Group { group, .. } => Some((at, (rank[*group], part))),
                Part::Item(_) => None,
            })
            .unzip();
        groups.sort_cold_by(by_key);
        for (at, group) in at.into_iter().zip(groups) {
            order[at] = group;
        }
    }
    for (_, part) in order {
        match part {
            Part::Item(slot) => out.push(*slot),
            Part::Group { slots, .. } if slots.len() == 1 => out.extend(slots),
            Part::Group { parts, .. } => arrange_parts(parts, keys, rank, out),
        }
    }
}

struct Search<'a> {
    layers: &'a [Vec<Item>],
    /// The parts of each layer.
    parts: Vec<Vec<Part>>,
    /// The neighbours in the layer above, and in the layer below.
    links: (Neighbours, Neighbours),
    paths: &'a [Vec<usize>],
    budget: &'a Budget,
}

impl Search<'_> {
    /// Sweeps from `start` and returns the best order with its crossings.
    fn improve(&self, start: Places, rank: Option<&[f64]>) -> (Places, usize) {
        let mut fewest = crossings(&start, &self.links.1, self.budget);
        let mut best = start.clone();
        let mut place = start;
        let count = self.layers.len();
        for sweep in 0..SWEEPS * 2 {
            if fewest == 0 || self.budget.spent() {
                break;
            }
            let down = sweep % 2 == 0;
            for step in 1..count {
                if self.budget.spent() {
                    return (best, fewest);
                }
                let (layer, other, links) = if down {
                    (step, step - 1, &self.links.0)
                } else {
                    (count - 1 - step, count - step, &self.links.1)
                };
                let keys = wanted(&links[layer], &place[other], &place[layer], sweep % 4 > 1);
                place[layer] = self.arrange(layer, &keys, rank);
            }
            for pass in 0..TRANSPOSE_PASSES {
                if self.budget.spent()
                    || !transpose_pass(
                        self.layers,
                        &self.links.0,
                        &self.links.1,
                        &mut place,
                        pass % 2 == 1,
                        self.budget,
                    )
                {
                    break;
                }
            }
            let count = crossings(&place, &self.links.1, self.budget);
            if count < fewest && !self.budget.spent() {
                fewest = count;
                best.clone_from(&place);
            }
        }
        (best, fewest)
    }

    /// The places of a layer when its items go in the order of `keys` and
    /// each group stays together.
    fn arrange(&self, layer: usize, keys: &[f64], rank: Option<&[f64]>) -> Vec<f64> {
        let mut order = Vec::with_capacity(keys.len());
        arrange_parts(&self.parts[layer], keys, rank, &mut order);
        let mut place = vec![0.0; keys.len()];
        for (at, slot) in order.into_iter().enumerate() {
            place[slot] = at as f64;
        }
        place
    }

    fn arranged(&self, place: &Places, rank: Option<&[f64]>) -> Places {
        place
            .iter()
            .enumerate()
            .map(|(layer, keys)| self.arrange(layer, keys, rank))
            .collect()
    }

    /// The mean place of each group, from 0 at the start to 1 at the end.
    fn group_rank(&self, place: &Places) -> Vec<f64> {
        let mut sums = vec![(0.0, 0.0); self.paths.len()];
        for (layer, place) in self.layers.iter().zip(place) {
            for (item, at) in layer.iter().zip(place) {
                for &group in item.group.map_or(&[][..], |group| &self.paths[group]) {
                    sums[group].0 += (at + 0.5) / layer.len() as f64;
                    sums[group].1 += 1.0;
                }
            }
        }
        sums.iter()
            .enumerate()
            // The index keeps the ranks of two groups apart.
            .map(|(index, (sum, count))| sum / f64::max(*count, 1.0) + index as f64 * 1e-9)
            .collect()
    }

    /// The order in which a depth-first search meets the items. Each `seed`
    /// but 0 mixes the order of the roots and of the neighbours.
    fn depth_first(&self, seed: u64) -> Places {
        let mixed = |layer: usize, mut slots: Vec<usize>| {
            if seed > 0 {
                slots
                    .sort_cold_by_key(|&slot| mix(seed << 48 | (layer as u64) << 24 | slot as u64));
            }
            slots
        };
        let mut place: Places = self
            .layers
            .iter()
            .map(|layer| vec![f64::NAN; layer.len()])
            .collect();
        let mut next = vec![0.0; self.layers.len()];
        for start in 0..self.layers.len() {
            for slot in mixed(start, (0..self.layers[start].len()).collect()) {
                let mut stack = vec![(start, slot)];
                while let Some((layer, slot)) = stack.pop() {
                    if !place[layer][slot].is_nan() {
                        continue;
                    }
                    place[layer][slot] = next[layer];
                    next[layer] += 1.0;
                    let below = mixed(layer + 1, self.links.1[layer][slot].clone());
                    stack.extend(below.iter().rev().map(|&slot| (layer + 1, slot)));
                }
            }
        }
        place
    }
}

/// Mixes the bits of a number, so the order of two results tells nothing
/// about the order of the numbers (the finalizer of SplitMix64).
fn mix(value: u64) -> u64 {
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// The place that each slot wants: the mean or the median place of its
/// neighbours, or its own place when it has none.
fn wanted(links: &[Vec<usize>], adjacent: &[f64], own: &[f64], median: bool) -> Vec<f64> {
    let mut at: Vec<f64> = Vec::new();
    links
        .iter()
        .zip(own)
        .map(|(list, &own)| {
            at.clear();
            at.extend(list.iter().map(|&slot| adjacent[slot]));
            if at.is_empty() {
                return own;
            }
            // The mean of two places is also their median.
            if median && at.len() > 2 {
                at.sort_cold_by(f64::total_cmp);
                (at[(at.len() - 1) / 2] + at[at.len() / 2]) / 2.0
            } else {
                at.iter().sum::<f64>() / at.len() as f64
            }
        })
        .collect()
}

/// The neighbours of each slot in the layer above and below.
fn neighbours<'a>(
    layers: &[Vec<Item>],
    chains: impl IntoIterator<Item = &'a Vec<(usize, usize)>>,
) -> (Neighbours, Neighbours) {
    let mut up: Neighbours = layers
        .iter()
        .map(|layer| vec![Vec::new(); layer.len()])
        .collect();
    let mut down = up.clone();
    for chain in chains {
        for pair in chain.windows(2) {
            let &[(upper_layer, upper), (lower_layer, lower)] = pair else {
                continue;
            };
            if upper_layer + 1 != lower_layer {
                continue;
            }
            if let Some(list) = down
                .get_mut(upper_layer)
                .and_then(|layer| layer.get_mut(upper))
            {
                list.push(lower);
            }
            if let Some(list) = up
                .get_mut(lower_layer)
                .and_then(|layer| layer.get_mut(lower))
            {
                list.push(upper);
            }
        }
    }
    (up, down)
}

/// Swaps adjacent slots while the swap removes crossings. `reverse` visits
/// the layers from the bottom up. Returns whether anything changed.
fn transpose_pass(
    layers: &[Vec<Item>],
    up: &Neighbours,
    down: &Neighbours,
    place: &mut [Vec<f64>],
    reverse: bool,
    budget: &Budget,
) -> bool {
    let mut improved = false;
    for index in 0..layers.len() {
        let layer_index = if reverse {
            layers.len() - 1 - index
        } else {
            index
        };
        if budget.spent() {
            break;
        }
        let Some(layer) = layers.get(layer_index) else {
            continue;
        };
        let Some((above, rest)) = place.split_at_mut_checked(layer_index) else {
            continue;
        };
        let Some((layer_place, below)) = rest.split_first_mut() else {
            continue;
        };
        let sides = [
            (up.get(layer_index), above.last()),
            (down.get(layer_index), below.first()),
        ];
        let mut order = slots_by_place(layer_place);
        let mut index = 0;
        while let (Some(&a), Some(&b)) = (order.get(index), order.get(index + 1)) {
            if budget.spent() {
                break;
            }
            let same_group =
                layer.get(a).map(|item| item.group) == layer.get(b).map(|item| item.group);
            if !same_group {
                index += 1;
                continue;
            }
            let mut before = 0;
            let mut after = 0;
            for (neighbours, adjacent) in sides {
                let (Some(neighbours), Some(adjacent)) = (neighbours, adjacent) else {
                    continue;
                };
                let first = neighbours.get(a).map_or(&[][..], Vec::as_slice);
                let second = neighbours.get(b).map_or(&[][..], Vec::as_slice);
                before += inversions(first, second, adjacent, budget);
                after += inversions(second, first, adjacent, budget);
            }
            if after < before {
                layer_place.swap(a, b);
                order.swap(index, index + 1);
                improved = true;
                index = index.saturating_sub(1);
            } else {
                index += 1;
            }
        }
    }
    improved
}

/// The slots of a layer in the order of their places. The places are the
/// numbers from 0, each one time.
fn slots_by_place(place: &[f64]) -> Vec<usize> {
    let mut order = vec![0; place.len()];
    for (slot, &at) in place.iter().enumerate() {
        order[at as usize] = slot;
    }
    order
}

/// The crossings of an order. `down` gives the neighbours below each slot.
fn crossings(place: &[Vec<f64>], down: &Neighbours, budget: &Budget) -> usize {
    let mut total = 0;
    for (index, lists) in down.iter().enumerate() {
        let (Some(upper), Some(lower)) = (place.get(index), place.get(index + 1)) else {
            continue;
        };
        // A Fenwick tree counts the edges from the earlier slots that end at
        // or before a place.
        let mut tree = vec![0usize; lower.len() + 1];
        let mut seen = 0;
        for slot in slots_by_place(upper) {
            for &child in &lists[slot] {
                if budget.spent() {
                    return total;
                }
                let mut before = 0;
                let mut at = lower[child] as usize + 1;
                while at > 0 {
                    before += tree[at];
                    at &= at - 1;
                }
                total += seen - before;
            }
            for &child in &lists[slot] {
                let mut at = lower[child] as usize + 1;
                while at < tree.len() {
                    tree[at] += 1;
                    at += at & at.wrapping_neg();
                }
            }
            seen += lists[slot].len();
        }
    }
    total
}

/// The number of pairs where a neighbour `x` in `first` lies after a
/// neighbour `y` in `second`, by their places in the `adjacent` layer.
fn inversions(first: &[usize], second: &[usize], adjacent: &[f64], budget: &Budget) -> usize {
    let at = |slot: usize| adjacent.get(slot).copied().unwrap_or(0.0);
    let mut count = 0;
    for &x in first {
        for &y in second {
            if budget.spent() {
                return count;
            }
            count += usize::from(at(y).total_cmp(&at(x)).is_lt());
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagrams::budget::{CHECK_EVERY, ending_at, past};
    use crate::diagrams::graph::layout::Item;

    fn item(node: usize) -> Item {
        Item {
            node: Some(node),
            along: 10.0,
            across: 10.0,
            group: None,
        }
    }

    fn unbounded() -> Budget {
        Budget::none()
    }

    #[test]
    fn transpose_removes_a_crossing() {
        let layers = vec![vec![item(0), item(1)], vec![item(2), item(3)]];
        let chains = vec![vec![(0, 0), (1, 1)], vec![(0, 1), (1, 0)]];
        let (up, down) = neighbours(&layers, &chains);
        let mut place = vec![vec![0.0, 1.0], vec![0.0, 1.0]];
        let before = crossings(&place, &down, &unbounded());
        transpose_pass(&layers, &up, &down, &mut place, false, &unbounded());
        let after = crossings(&place, &down, &unbounded());
        assert_eq!(before, 1, "the test needs a crossing");
        assert_eq!(after, 0);
    }

    #[test]
    fn transpose_keeps_an_order_without_crossings() {
        let layers = vec![vec![item(0), item(1)], vec![item(2), item(3)]];
        let chains = vec![vec![(0, 0), (1, 1)], vec![(0, 1), (1, 0)]];
        let (up, down) = neighbours(&layers, &chains);
        let mut place = vec![vec![0.0, 1.0], vec![1.0, 0.0]];
        assert_eq!(
            crossings(&place, &down, &unbounded()),
            0,
            "the test needs no crossing"
        );
        transpose_pass(&layers, &up, &down, &mut place, false, &unbounded());
        assert_eq!(place, vec![vec![0.0, 1.0], vec![1.0, 0.0]]);
    }

    #[test]
    fn transpose_reads_the_places_of_the_adjacent_layer() {
        let mut layers = vec![vec![item(0), item(1)], vec![item(2), item(3)]];
        layers[0][0].group = Some(0);
        layers[0][1].group = Some(1);
        let chains = vec![vec![(0, 0), (1, 0)], vec![(0, 1), (1, 1)]];
        let (up, down) = neighbours(&layers, &chains);
        let mut place = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        assert_eq!(
            crossings(&place, &down, &unbounded()),
            1,
            "the test needs a crossing"
        );
        transpose_pass(&layers, &up, &down, &mut place, false, &unbounded());
        assert_eq!(place, vec![vec![1.0, 0.0], vec![1.0, 0.0]]);
        assert_eq!(crossings(&place, &down, &unbounded()), 0);
    }

    #[test]
    fn transpose_keeps_groups_apart() {
        let mut layers = vec![vec![item(0), item(1)], vec![item(2), item(3)]];
        layers[0][0].group = Some(0);
        layers[0][1].group = Some(1);
        layers[1][0].group = Some(0);
        layers[1][1].group = Some(1);
        let chains = vec![vec![(0, 0), (1, 1)], vec![(0, 1), (1, 0)]];
        let (up, down) = neighbours(&layers, &chains);
        let mut place = vec![vec![0.0, 1.0], vec![0.0, 1.0]];
        transpose_pass(&layers, &up, &down, &mut place, false, &unbounded());
        assert_eq!(place, vec![vec![0.0, 1.0], vec![0.0, 1.0]]);
        assert_eq!(crossings(&place, &down, &unbounded()), 1);
    }

    #[test]
    fn ordering_never_increases_crossings() {
        let layers = vec![
            vec![item(0), item(1)],
            vec![item(2), item(3)],
            vec![item(4), item(5)],
        ];
        let chains = vec![
            vec![(0, 0), (1, 0), (2, 0)],
            vec![(0, 1), (1, 1), (2, 1)],
            vec![(0, 0), (1, 1), (2, 0)],
            vec![(0, 1), (1, 0), (2, 1)],
        ];
        let (_, down) = neighbours(&layers, &chains);
        let initial: Vec<Vec<f64>> = layers
            .iter()
            .map(|layer| (0..layer.len()).map(|slot| slot as f64).collect())
            .collect();
        let before = crossings(&initial, &down, &unbounded());
        assert!(before > 0, "the test needs a crossing");
        let after = crossings(
            &order_layers(&layers, &chains, &[], &unbounded()),
            &down,
            &unbounded(),
        );
        assert!(after <= before, "{after} is more than {before}");
    }

    #[test]
    fn keeps_the_best_order_when_the_sweeps_oscillate() {
        let layers: Vec<Vec<Item>> = (0..3)
            .map(|layer| (0..3).map(|slot| item(layer * 3 + slot)).collect())
            .collect();
        let chains = vec![
            vec![(0, 0), (1, 1)],
            vec![(0, 0), (1, 2)],
            vec![(0, 1), (1, 0)],
            vec![(1, 0), (2, 0)],
            vec![(1, 1), (2, 1)],
        ];
        let (_, down) = neighbours(&layers, &chains);
        let ordered = order_layers(&layers, &chains, &[], &unbounded());
        assert_eq!(crossings(&ordered, &down, &unbounded()), 0);
    }

    #[test]
    fn a_spent_budget_stops_the_ordering_of_a_dense_layer_pair() {
        let layers = vec![
            (0..64).map(item).collect::<Vec<_>>(),
            (64..128).map(item).collect(),
        ];
        let chains: Vec<Vec<(usize, usize)>> = (0..64)
            .flat_map(|top| {
                (0..CHECK_EVERY / 64).map(move |step| vec![(0, top), (1, (63 - top + step) % 64)])
            })
            .collect();
        let initial: Vec<Vec<f64>> = layers
            .iter()
            .map(|layer| (0..layer.len()).map(|slot| slot as f64).collect())
            .collect();
        assert_ne!(
            order_layers(&layers, &chains, &[], &unbounded()),
            initial,
            "the test needs a reorder"
        );
        assert_eq!(
            order_layers(&layers, &chains, &[], &ending_at(past())),
            initial
        );
    }
}
