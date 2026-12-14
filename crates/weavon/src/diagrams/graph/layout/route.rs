//! Edge waypoints for the layered layout.

use super::coordinate::Grid;

/// The bend points of each edge, in edge direction.
pub(super) fn edge_middle(
    chains: &[Vec<(usize, usize)>],
    reversed: &[bool],
    grid: &Grid,
) -> Vec<Vec<(f64, f64)>> {
    chains
        .iter()
        .zip(reversed)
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
        .collect()
}
