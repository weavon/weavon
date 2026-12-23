//! Pairs two sequences: equal keys first, then the best scores in each gap.

use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;

use crate::chain::{Pair, chain};

const MAX_CELLS: usize = 250_000;

/// The pairs of `a` and `b` in order. Items with equal keys pair as
/// [`chain`] decides, and [`best_pairs`] pairs the items between them. A
/// `score` of 0 means that two items cannot pair.
pub(crate) fn pair_sequences(
    a: &[u64],
    b: &[u64],
    score: &mut dyn FnMut(usize, usize, &mut Budget<'_>) -> u32,
    budget: &mut Budget<'_>,
) -> Vec<Pair> {
    let mut out = Vec::new();
    let (mut pa, mut pb) = (0usize, 0usize);
    let anchors = chain(a, b, budget);
    let end = (a.len() as u32, b.len() as u32);
    for (na, nb) in anchors.into_iter().chain([end]) {
        let (n, m) = (na as usize - pa, nb as usize - pb);
        let found = best_pairs(
            n,
            m,
            &mut |i, j, budget| score(pa + i, pb + j, budget),
            budget,
        );
        out.extend(
            found
                .into_iter()
                .map(|(i, j)| (pa as u32 + i, pb as u32 + j)),
        );
        if (na, nb) != end {
            out.push((na, nb));
        }
        (pa, pb) = (na as usize + 1, nb as usize + 1);
    }
    out
}

/// The increasing pairs of `0..n` and `0..m` with the largest sum of scores.
/// Above [`MAX_CELLS`] scores, only pairs near the diagonal count.
fn best_pairs(
    n: usize,
    m: usize,
    score: &mut dyn FnMut(usize, usize, &mut Budget<'_>) -> u32,
    budget: &mut Budget<'_>,
) -> Vec<Pair> {
    if n == 0 || m == 0 {
        return Vec::new();
    }
    let width = if n.saturating_mul(m) <= MAX_CELLS {
        m
    } else {
        (MAX_CELLS / n).clamp(1, m)
    };
    let start = |i: usize| (i * m / n).saturating_sub(width / 2).min(m - width);
    let mut best: Vec<u64> = vec![0; m + 1];
    let mut steps: Vec<Move> = Vec::with_capacity(n.saturating_mul(width));
    for i in 0..n {
        let from = start(i);
        let mut diagonal = best.copy_at(from);
        if i > 0 {
            let reached = start(i - 1) + width;
            for j in reached + 1..=from + width {
                *best.at_mut(j) = best.copy_at(reached);
            }
        }
        for j in from..from + width {
            let up = best.copy_at(j + 1);
            let left = best.copy_at(j);
            let value = if budget.spend(1) {
                score(i, j, budget)
            } else {
                0
            };
            let paired = diagonal + u64::from(value);
            diagonal = up;
            let (total, step) = if value > 0 && paired > up && paired > left {
                (paired, Move::Pair)
            } else if up >= left {
                (up, Move::Up)
            } else {
                (left, Move::Left)
            };
            *best.at_mut(j + 1) = total;
            steps.push(step);
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let from = start(i - 1);
        if j > from + width {
            j = from + width;
            continue;
        }
        if j <= from {
            i -= 1;
            continue;
        }
        match steps.copy_at((i - 1) * width + (j - 1 - from)) {
            Move::Pair => {
                i -= 1;
                j -= 1;
                out.push((i as u32, j as u32));
            }
            Move::Up => i -= 1,
            Move::Left => j -= 1,
        }
    }
    out.reverse();
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Pair,
    Up,
    Left,
}

/// One stretch of two aligned sequences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stretch {
    /// Two items that pair.
    Pair(u32, u32),
    /// Items with no partner between two pairs.
    Gap(std::ops::Range<u32>, std::ops::Range<u32>),
}

pub(crate) fn stretches(pairs: &[Pair], n: usize, m: usize) -> Vec<Stretch> {
    let mut out = Vec::with_capacity(pairs.len() * 2 + 1);
    let (mut pa, mut pb) = (0u32, 0u32);
    for &(a, b) in pairs {
        if pa < a || pb < b {
            out.push(Stretch::Gap(pa..a, pb..b));
        }
        out.push(Stretch::Pair(a, b));
        (pa, pb) = (a + 1, b + 1);
    }
    if (pa as usize) < n || (pb as usize) < m {
        out.push(Stretch::Gap(pa..n as u32, pb..m as u32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn largest_sum(n: usize, m: usize, table: &[Vec<u32>]) -> u64 {
        if n == 0 || m == 0 {
            return 0;
        }
        let value = table[n - 1][m - 1];
        largest_sum(n - 1, m, table)
            .max(largest_sum(n, m - 1, table))
            .max(largest_sum(n - 1, m - 1, table) + u64::from(value))
    }

    #[test]
    fn the_pairs_have_the_largest_sum_of_scores() {
        let mut state = 7u64;
        for _ in 0..500 {
            let mut next = |bound: u64| {
                state = crate::compare::mix(state.wrapping_add(0x9e37_79b9_7f4a_7c15));
                state % bound
            };
            let (n, m) = (next(6) as usize, next(6) as usize);
            let table: Vec<Vec<u32>> = (0..n)
                .map(|_| {
                    (0..m)
                        .map(|_| [0, 0, 40, 70, 100][next(5) as usize])
                        .collect()
                })
                .collect();
            let mut check = || true;
            let mut budget = Budget::new(usize::MAX, &mut check);
            let pairs = best_pairs(n, m, &mut |i, j, _| table[i][j], &mut budget);
            assert!(pairs.windows(2).all(|p| p[0].0 < p[1].0 && p[0].1 < p[1].1));
            let sum: u64 = pairs
                .iter()
                .map(|&(i, j)| u64::from(table[i as usize][j as usize]))
                .sum();
            assert_eq!(sum, largest_sum(n, m, &table), "{table:?}");
        }
    }

    #[test]
    fn a_large_gap_pairs_near_the_diagonal_with_a_bounded_number_of_scores() {
        for (n, m) in [(3_000, 3_000), (200, 9_000), (9_000, 200), (300_000, 40)] {
            let mut check = || true;
            let mut budget = Budget::new(usize::MAX, &mut check);
            let mut scores = 0usize;
            let pairs = best_pairs(
                n,
                m,
                &mut |i, j, _| {
                    scores += 1;
                    if i * m / n == j { 100 } else { 0 }
                },
                &mut budget,
            );
            assert!(scores <= MAX_CELLS.max(n), "{n} {m} {scores}");
            assert_eq!(pairs.len(), n.min(m), "{n} {m}");
        }
    }
}
