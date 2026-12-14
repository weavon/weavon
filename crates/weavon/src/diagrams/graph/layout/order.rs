//! Layer ordering for the layered layout.

use super::{Item, SWEEPS};
use weavon_ast::SortCold as _;

/// The neighbour slots of each slot, for each layer.
type Neighbours = Vec<Vec<Vec<usize>>>;

pub(super) fn order_layers(layers: &[Vec<Item>], chains: &[Vec<(usize, usize)>]) -> Vec<Vec<f64>> {
    let (neighbours_up, neighbours_down) = neighbours(layers, chains);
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
    transpose(layers, &neighbours_up, &neighbours_down, &mut place);
    place
}

/// The neighbours of each slot in the layer above and below.
fn neighbours(layers: &[Vec<Item>], chains: &[Vec<(usize, usize)>]) -> (Neighbours, Neighbours) {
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

/// How many passes the adjacent swap does.
const TRANSPOSE_PASSES: usize = 4;

/// Swaps adjacent slots while the swap removes crossings.
fn transpose(layers: &[Vec<Item>], up: &Neighbours, down: &Neighbours, place: &mut [Vec<f64>]) {
    for _ in 0..TRANSPOSE_PASSES {
        let mut improved = false;
        for (layer_index, layer) in layers.iter().enumerate() {
            let Some(layer_place) = place.get_mut(layer_index) else {
                continue;
            };
            let mut order: Vec<usize> = (0..layer.len()).collect();
            order.sort_cold_by(|&a, &b| layer_place[a].total_cmp(&layer_place[b]));
            let mut index = 0;
            while index + 1 < order.len() {
                let (a, b) = (order[index], order[index + 1]);
                let same_group =
                    layer.get(a).map(|item| item.group) == layer.get(b).map(|item| item.group);
                if !same_group {
                    index += 1;
                    continue;
                }
                let mut before = 0;
                let mut after = 0;
                for neighbours in [up.get(layer_index), down.get(layer_index)] {
                    let Some(neighbours) = neighbours else {
                        continue;
                    };
                    let first = neighbours.get(a).map_or(&[][..], Vec::as_slice);
                    let second = neighbours.get(b).map_or(&[][..], Vec::as_slice);
                    before += inversions(first, second);
                    after += inversions(second, first);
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
        if !improved {
            break;
        }
    }
}

/// The number of pairs `x > y` for `x` in `first` and `y` in `second`.
fn inversions(first: &[usize], second: &[usize]) -> usize {
    first
        .iter()
        .map(|&x| second.iter().filter(|&&y| y < x).count())
        .sum()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagrams::graph::layout::Item;

    fn item(node: usize) -> Item {
        Item {
            node: Some(node),
            along: 10.0,
            across: 10.0,
            group: None,
        }
    }

    /// The crossings of the current order, counting each layer pair once.
    fn crossings(place: &[Vec<f64>], down: &Neighbours) -> usize {
        let mut total = 0;
        for (layer, points) in place.iter().enumerate() {
            let mut order: Vec<usize> = (0..points.len()).collect();
            order.sort_by(|&a, &b| points[a].total_cmp(&points[b]));
            for (index, &a) in order.iter().enumerate() {
                for &b in order.iter().skip(index + 1) {
                    let first = down
                        .get(layer)
                        .and_then(|layer| layer.get(a))
                        .map_or(&[][..], Vec::as_slice);
                    let second = down
                        .get(layer)
                        .and_then(|layer| layer.get(b))
                        .map_or(&[][..], Vec::as_slice);
                    total += inversions(first, second);
                }
            }
        }
        total
    }

    #[test]
    fn transpose_removes_a_crossing() {
        let layers = vec![vec![item(0), item(1)], vec![item(2), item(3)]];
        let chains = vec![vec![(0, 0), (1, 1)], vec![(0, 1), (1, 0)]];
        let (up, down) = neighbours(&layers, &chains);
        let mut place = vec![vec![0.0, 1.0], vec![0.0, 1.0]];
        let before = crossings(&place, &down);
        transpose(&layers, &up, &down, &mut place);
        let after = crossings(&place, &down);
        assert!(before > 0, "the test needs a crossing");
        assert!(after < before, "{after} is not less than {before}");
    }
}
