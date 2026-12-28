//! Geometry for Mermaid crossing bridges and column placement.
use super::super::budget::Budget;

type Point = (f64, f64);
pub(super) type Cost = (usize, usize, usize, f64);

pub(super) struct Geometry {
    pub(super) bridges: Vec<Vec<Point>>,
    pub(super) cost: Cost,
}

pub(super) fn analyze(
    routes: &[Vec<Point>],
    score: bool,
    budget: &Budget,
) -> crate::StrResult<Geometry> {
    let mut bridges: Vec<Vec<Point>> = vec![Vec::new(); routes.len()];
    let (mut crossings, mut overlaps, mut bends, mut length) = (0, 0, 0, 0.0);
    for (index, points) in routes.iter().enumerate() {
        bends += points.len().saturating_sub(2);
        for pair in points.windows(2) {
            budget.step()?;
            let (a, b) = (pair[0], pair[1]);
            let dx = (a.0 - b.0).abs();
            let dy = (a.1 - b.1).abs();
            length += dx + dy;
            let horizontal = dy < 0.05;
            if horizontal == (dx < 0.05) || (!score && !horizontal) {
                continue;
            }
            let axes = |(x, y)| if horizontal { (x, y) } else { (y, x) };
            let (start, fixed) = axes(a);
            let end = axes(b).0;
            let (low, high) = (start.min(end), start.max(end));
            for (other_index, other) in routes.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                for segment in other.windows(2) {
                    budget.step()?;
                    let (x, y) = axes(segment[0]);
                    let (u, v) = axes(segment[1]);
                    if (y - v).abs() < 0.05 {
                        if score
                            && (fixed - y).abs() < 0.5
                            && high.min(x.max(u)) - low.max(x.min(u)) > 0.5
                        {
                            overlaps += 1;
                        }
                    } else if horizontal
                        && (x - u).abs() < 0.05
                        && x > low + 0.5
                        && x < high - 0.5
                        && fixed > y.min(v) + 0.5
                        && fixed < y.max(v) - 0.5
                        && !bridges[index]
                            .iter()
                            .any(|&(px, py)| (px - x).abs() < 0.05 && (py - fixed).abs() < 0.05)
                    {
                        bridges[index].push((x, fixed));
                        crossings += 1;
                    }
                }
            }
        }
    }
    Ok(Geometry {
        bridges,
        cost: (crossings + 2 * overlaps, crossings, bends, length),
    })
}
