//! Geometry for Mermaid crossing bridges and column placement.
use super::super::budget::Budget;
use super::Direction;

/// Finds the points where a horizontal segment of one edge crosses a
/// vertical segment of another edge.
pub(super) fn edge_bridges(
    routes: &[Vec<(f64, f64)>],
    budget: &Budget,
) -> crate::StrResult<Vec<Vec<(f64, f64)>>> {
    let mut bridges: Vec<Vec<(f64, f64)>> = vec![Vec::new(); routes.len()];
    for (index, points) in routes.iter().enumerate() {
        for pair in points.windows(2) {
            budget.step()?;
            let (a, b) = (pair[0], pair[1]);
            if (a.1 - b.1).abs() >= 0.05 || (a.0 - b.0).abs() < 0.05 {
                continue;
            }
            let (low, high) = if a.0 < b.0 { (a.0, b.0) } else { (b.0, a.0) };
            for (other_index, other) in routes.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                for other_pair in other.windows(2) {
                    budget.step()?;
                    let (c, d) = (other_pair[0], other_pair[1]);
                    if (c.0 - d.0).abs() >= 0.05 || (c.1 - d.1).abs() < 0.05 {
                        continue;
                    }
                    let x = c.0;
                    let y = a.1;
                    let (bottom, top) = if c.1 < d.1 { (c.1, d.1) } else { (d.1, c.1) };
                    if x > low + 0.5
                        && x < high - 0.5
                        && y > bottom + 0.5
                        && y < top - 0.5
                        && !bridges[index]
                            .iter()
                            .any(|&(px, py)| (px - x).abs() < 0.05 && (py - y).abs() < 0.05)
                    {
                        bridges[index].push((x, y));
                    }
                }
            }
        }
    }
    Ok(bridges)
}

/// Returns the point where a rectangular box meets a straight line along
/// `direction` at the lateral coordinate of `toward`.
pub(crate) fn orthogonal_rect_boundary(
    (width, height): (f64, f64),
    center: (f64, f64),
    toward: (f64, f64),
    direction: Direction,
) -> (f64, f64) {
    let (half_w, half_h) = (width / 2.0, height / 2.0);
    if direction.horizontal() {
        let lateral = (toward.1 - center.1).clamp(-half_h, half_h);
        let sign = if toward.0 >= center.0 { 1.0 } else { -1.0 };
        (center.0 + sign * half_w, center.1 + lateral)
    } else {
        let lateral = (toward.0 - center.0).clamp(-half_w, half_w);
        let sign = if toward.1 >= center.1 { 1.0 } else { -1.0 };
        (center.0 + lateral, center.1 + sign * half_h)
    }
}
