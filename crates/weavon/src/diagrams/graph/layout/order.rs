//! Layer ordering for the layered layout.

use super::{Item, SWEEPS};
use weavon_ast::SortCold as _;

pub(super) fn order_layers(layers: &[Vec<Item>], chains: &[Vec<(usize, usize)>]) -> Vec<Vec<f64>> {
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
