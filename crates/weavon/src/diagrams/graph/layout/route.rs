//! Edge waypoints for the layered layout.

use super::coordinate::Grid;

/// The bend points of each edge, in edge direction. An edge goes straight
/// through a rank that it only passes, so it does not touch the nodes there.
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
                .flat_map(|&(layer, slot)| {
                    let (along, across) = grid.centers[layer][slot];
                    let half = grid.thickness[layer] / 2.0;
                    [(along, across - half), (along, across + half)]
                })
                .map(|point| grid.to_xy(point))
                .collect();
            if backward {
                middle.reverse();
            }
            middle
        })
        .collect()
}
