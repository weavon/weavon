//! Rule 2: the chain of blocks with equal keys that keep their order.

use weavon_ast::align::{Budget, Edit, SearchLimits, myers};
use weavon_ast::slicing::SliceExt as _;

use crate::positions::Positions;

pub(crate) const MYERS_CAP: usize = 64;

pub(crate) type Pair = (u32, u32);

pub(crate) fn lis(pairs: &[Pair], budget: &mut Budget<'_>) -> Vec<Pair> {
    let mut tails: Vec<u32> = Vec::new();
    let mut tail_ix: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    budget.spend(pairs.len());
    for (i, &(_, t)) in pairs.iter().enumerate() {
        let k = tails.partition_point(|&x| x < t);
        if k == tails.len() {
            tails.push(t);
            tail_ix.push(i);
        } else {
            *tails.at_mut(k) = t;
            *tail_ix.at_mut(k) = i;
        }
        prev.push(k.checked_sub(1).map(|k| tail_ix.copy_at(k)));
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut at = tail_ix.last().copied();
    while let Some(i) = at {
        out.push(pairs.copy_at(i));
        at = prev.copy_at(i);
    }
    out.reverse();
    out
}

pub(crate) fn chain(a: &[u64], b: &[u64], budget: &mut Budget<'_>) -> Vec<Pair> {
    let mut out = Vec::new();
    let (a0, a1, b0, b1, tail) = trim(a, b, (0, a.len()), (0, b.len()), &mut out, budget);
    let (in_a, in_b) = (Positions::new(a.at(a0..a1)), Positions::new(b.at(b0..b1)));
    budget.spend(2 * ((a1 - a0) + (b1 - b0)));
    let unique: Vec<Pair> = a
        .at(a0..a1)
        .iter()
        .filter_map(|&key| Some((a0 as u32 + in_a.only(key)?, b0 as u32 + in_b.only(key)?)))
        .collect();
    let anchors = lis(&unique, budget);
    let (mut pa, mut pb) = (a0, b0);
    for &(na, nb) in &anchors {
        gap(a, b, (pa, na as usize), (pb, nb as usize), &mut out, budget);
        out.push((na, nb));
        (pa, pb) = (na as usize + 1, nb as usize + 1);
    }
    gap(a, b, (pa, a1), (pb, b1), &mut out, budget);
    out.extend(tail);
    out
}

type Trimmed = (usize, usize, usize, usize, Vec<Pair>);

fn trim(
    a: &[u64],
    b: &[u64],
    (mut a0, mut a1): (usize, usize),
    (mut b0, mut b1): (usize, usize),
    out: &mut Vec<Pair>,
    budget: &mut Budget<'_>,
) -> Trimmed {
    let start = out.len();
    while a0 < a1 && b0 < b1 && a.copy_at(a0) == b.copy_at(b0) {
        out.push((a0 as u32, b0 as u32));
        a0 += 1;
        b0 += 1;
    }
    let mut tail = Vec::new();
    while a0 < a1 && b0 < b1 && a.copy_at(a1 - 1) == b.copy_at(b1 - 1) {
        a1 -= 1;
        b1 -= 1;
        tail.push((a1 as u32, b1 as u32));
    }
    budget.spend(out.len() - start + tail.len() + 1);
    tail.reverse();
    (a0, a1, b0, b1, tail)
}

fn gap(
    a: &[u64],
    b: &[u64],
    ra: (usize, usize),
    rb: (usize, usize),
    out: &mut Vec<Pair>,
    budget: &mut Budget<'_>,
) {
    let (a0, a1, b0, b1, tail) = trim(a, b, ra, rb, out, budget);
    if a0 < a1 && b0 < b1 {
        let (sa, sb) = (a.at(a0..a1), b.at(b0..b1));
        let limits = SearchLimits {
            max_edit_distance: MYERS_CAP,
            max_work: (MYERS_CAP + 1) * (sa.len() + sb.len() + MYERS_CAP + 1),
        };
        let mid = match myers(sa.len(), sb.len(), limits, budget, |i, j| sa[i] == sb[j]) {
            Some(edits) => same_pairs(&edits),
            None => {
                let forward = lis(&rank_pairs(sa, sb, budget), budget);
                let reversed = |keys: &[u64]| keys.iter().rev().copied().collect::<Vec<_>>();
                let mut backward = rank_pairs(&reversed(sa), &reversed(sb), budget);
                backward.reverse();
                for (i, j) in &mut backward {
                    *i = sa.len() as u32 - 1 - *i;
                    *j = sb.len() as u32 - 1 - *j;
                }
                let backward = lis(&backward, budget);
                if forward.len() >= backward.len() {
                    forward
                } else {
                    backward
                }
            }
        };
        out.extend(mid.into_iter().map(|(i, j)| (i + a0 as u32, j + b0 as u32)));
    }
    out.extend(tail);
}

fn same_pairs(edits: &[Edit]) -> Vec<Pair> {
    let (mut i, mut j) = (0u32, 0u32);
    let mut out = Vec::new();
    for edit in edits {
        match edit {
            Edit::Same => {
                out.push((i, j));
                i += 1;
                j += 1;
            }
            Edit::Old => i += 1,
            Edit::New => j += 1,
        }
    }
    out
}

/// Pairs the first copy of each key with its first copy in `b`, the second with
/// the second, and so on.
fn rank_pairs(a: &[u64], b: &[u64], budget: &mut Budget<'_>) -> Vec<Pair> {
    let mut copies = Positions::new(b);
    budget.spend(2 * (a.len() + b.len()));
    (0..)
        .zip(a)
        .filter_map(|(i, &key)| Some((i, copies.take(key)?)))
        .collect()
}
