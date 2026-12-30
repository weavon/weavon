//! The alignment of two block sequences.
//!
//! Equal blocks pair first, in order. Then equal blocks that moved pair. An
//! edited block pairs with its base by text overlap in the same gap. A
//! `w14:paraId` decides only what the content leaves open: which of two
//! repeated blocks is which, and where an edited block moved to.

use std::cmp::Ordering;
use std::ops::Range;

use super::Refusal;
use crate::crypto::Sha256Digest;
use crate::ids::ParaId;
use crate::normalize::BlockKind;

/// The largest table of an exact alignment, in cells.
const MAX_EXACT_CELLS: usize = 1 << 22;
/// The largest table of a text overlap alignment, in cells.
const MAX_OVERLAP_CELLS: usize = 1 << 14;
/// The least text overlap of a block and its edited form.
const MIN_OVERLAP: f64 = 0.3;

/// The identity of a block in an alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Key {
    pub(super) kind: BlockKind,
    pub(super) digest: Sha256Digest,
}

/// A block of one side of an alignment.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item<'a> {
    pub(super) key: Key,
    pub(super) para_id: Option<ParaId>,
    /// The normalized text, when the side knows it.
    pub(super) text: Option<&'a str>,
}

/// The pairs of a base sequence and another sequence.
#[derive(Debug, Clone, Default)]
pub(super) struct Alignment {
    /// The position in the other sequence of each base block.
    pub(super) to_other: Vec<Option<usize>>,
    /// The position in the base sequence of each other block.
    pub(super) to_base: Vec<Option<usize>>,
    /// `true` for each other block that is a pair but not in base order.
    pub(super) is_moved: Vec<bool>,
    /// `true` when a `w14:paraId` decided a pair.
    pub(super) used_para_id: bool,
}

impl Alignment {
    fn new(base: usize, other: usize) -> Self {
        Alignment {
            to_other: vec![None; base],
            to_base: vec![None; other],
            is_moved: vec![false; other],
            used_para_id: false,
        }
    }

    fn pair(&mut self, base: usize, other: usize) {
        self.to_other[base] = Some(other);
        self.to_base[other] = Some(base);
    }

    fn is_free(&self, base: usize, other: usize) -> bool {
        self.to_other[base].is_none() && self.to_base[other].is_none()
    }

    fn free_base(&self, range: Range<usize>) -> Vec<usize> {
        range.filter(|i| self.to_other[*i].is_none()).collect()
    }

    fn free_other(&self, range: Range<usize>) -> Vec<usize> {
        range.filter(|i| self.to_base[*i].is_none()).collect()
    }

    pub(super) fn reordered(&self) -> Vec<bool> {
        let mut reordered = vec![false; self.to_other.len()];
        let mut largest = 0;
        for &at in self.to_base.iter().flatten() {
            reordered[at] = at < largest;
            largest = largest.max(at);
        }
        let mut smallest = self.to_other.len();
        for &at in self.to_base.iter().rev().flatten() {
            reordered[at] |= at > smallest;
            smallest = smallest.min(at);
        }
        reordered
    }

    fn pair_count(&self) -> usize {
        self.to_other.iter().flatten().count()
    }
}

pub(super) fn align(base: &[Item<'_>], other: &[Item<'_>]) -> Result<Alignment, Refusal> {
    let hints = para_id_pairs(base, other);
    let mut alignment = align_equal(base, other, &hints);
    pair_equal_moved(base, other, &mut alignment);
    let mut unmatched: Vec<Key> = base
        .iter()
        .zip(&alignment.to_other)
        .chain(other.iter().zip(&alignment.to_base))
        .filter_map(|(item, pair)| pair.is_none().then_some(item.key))
        .collect();
    weavon_base::sort::sort_unstable(&mut unmatched);
    unmatched.dedup();
    if alignment.to_other.iter().enumerate().any(|(b, o)| {
        o.is_some_and(|o| {
            unmatched.binary_search(&base[b].key).is_ok() && hints.binary_search(&(b, o)).is_err()
        })
    }) {
        return Err(Refusal::AmbiguousMatch);
    }

    let has_same_kind = |b: usize, o: usize| base[b].key.kind == other[o].key.kind;
    let has_same_text = |b: usize, o: usize| match (base[b].text, other[o].text) {
        (Some(left), Some(right)) => overlap(&grams(left), &grams(right)) >= MIN_OVERLAP,
        _ => false,
    };
    let pair_hints = |alignment: &mut Alignment, accept: &dyn Fn(usize, usize) -> bool| {
        for &(b, o) in &hints {
            if alignment.is_free(b, o) && accept(b, o) {
                alignment.pair(b, o);
                alignment.used_para_id = true;
            }
        }
        mark_moved(alignment);
    };
    pair_hints(&mut alignment, &has_same_text);
    for (base_gap, other_gap) in gaps(&alignment) {
        let free_base = alignment.free_base(base_gap);
        let free_other = alignment.free_other(other_gap);
        for (b, o) in pair_edited(base, other, &free_base, &free_other) {
            alignment.pair(b, o);
        }
    }
    pair_hints(&mut alignment, &has_same_kind);
    Ok(alignment)
}

/// Pairs equal blocks in order. The hints decide between repeated blocks only
/// when the result has as many pairs as the result with no hints.
fn align_equal(base: &[Item<'_>], other: &[Item<'_>], hints: &[(usize, usize)]) -> Alignment {
    let mut plain = Alignment::new(base.len(), other.len());
    pair_equal_in_order(base, other, &mut plain);
    let mut hinted = Alignment::new(base.len(), other.len());
    pair_repeated_by_hint(base, other, hints, &mut hinted);
    if !hinted.used_para_id {
        return plain;
    }
    pair_equal_in_order(base, other, &mut hinted);
    hinted.used_para_id = hinted.to_other != plain.to_other;
    if hinted.used_para_id && hinted.pair_count() >= plain.pair_count() {
        hinted
    } else {
        plain
    }
}

/// Returns the pairs of blocks with the same `w14:paraId`, when the
/// identifier occurs one time on each side.
fn para_id_pairs(base: &[Item<'_>], other: &[Item<'_>]) -> Vec<(usize, usize)> {
    let ids = |items: &[Item<'_>]| {
        let ids = items.iter().enumerate();
        unique_positions(ids.filter_map(|(at, item)| Some((item.para_id?, at))))
    };
    let other = ids(other);
    let mut pairs: Vec<_> = ids(base)
        .into_iter()
        .filter_map(|(id, at)| {
            let pos = other.binary_search_by(|(k, _)| k.cmp(&id)).ok()?;
            Some((at, other[pos].1))
        })
        .collect();
    weavon_base::sort::sort_unstable(&mut pairs);
    pairs
}

fn unique_positions<K: Ord + Copy>(items: impl Iterator<Item = (K, usize)>) -> Vec<(K, usize)> {
    let mut list: Vec<(K, usize)> = items.collect();
    weavon_base::sort::sort_unstable_by(&mut list, |a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        let mut j = i + 1;
        while j < list.len() && list[j].0 == list[i].0 {
            j += 1;
        }
        if j == i + 1 {
            out.push(list[i]);
        }
        i = j;
    }
    out
}

/// Pairs equal blocks with the same `w14:paraId` when the content occurs more
/// than one time. The pairs stay in order, so that they can bound a gap.
fn pair_repeated_by_hint(
    base: &[Item<'_>],
    other: &[Item<'_>],
    hints: &[(usize, usize)],
    alignment: &mut Alignment,
) {
    let mut keys: Vec<Key> = base.iter().map(|item| item.key).collect();
    weavon_base::sort::sort_unstable(&mut keys);
    let mut repeated: Vec<Key> = keys
        .windows(2)
        .filter_map(|pair| (pair[0] == pair[1]).then_some(pair[0]))
        .collect();
    repeated.dedup();
    let pairs: Vec<(usize, usize)> = hints
        .iter()
        .copied()
        .filter(|&(b, o)| {
            base[b].key == other[o].key && repeated.binary_search(&base[b].key).is_ok()
        })
        .collect();
    let in_order = longest_increasing(&pairs.iter().map(|&(_, o)| o).collect::<Vec<_>>());
    for index in in_order {
        let (b, o) = pairs[index];
        alignment.pair(b, o);
        alignment.used_para_id = true;
    }
}

fn pair_equal_in_order(base: &[Item<'_>], other: &[Item<'_>], alignment: &mut Alignment) {
    let mut work = gaps(alignment);
    while let Some((mut b, mut o)) = work.pop() {
        while !b.is_empty() && !o.is_empty() && base[b.start].key == other[o.start].key {
            alignment.pair(b.start, o.start);
            b.start += 1;
            o.start += 1;
        }
        while !b.is_empty() && !o.is_empty() && base[b.end - 1].key == other[o.end - 1].key {
            b.end -= 1;
            o.end -= 1;
            alignment.pair(b.end, o.end);
        }
        if b.is_empty() || o.is_empty() {
            continue;
        }
        let anchors = unique_anchors(base, other, &b, &o);
        if anchors.is_empty() {
            for (x, y) in longest_common(base, other, &b, &o) {
                alignment.pair(x, y);
            }
            continue;
        }
        let (mut next_b, mut next_o) = (b.start, o.start);
        for (x, y) in anchors {
            alignment.pair(x, y);
            work.push((next_b..x, next_o..y));
            (next_b, next_o) = (x + 1, y + 1);
        }
        work.push((next_b..b.end, next_o..o.end));
    }
}

/// Returns the longest list of pairs in order whose content occurs one time
/// in each range.
fn unique_anchors(
    base: &[Item<'_>],
    other: &[Item<'_>],
    b: &Range<usize>,
    o: &Range<usize>,
) -> Vec<(usize, usize)> {
    let keys = |items: &[Item<'_>], range: &Range<usize>| {
        unique_positions(range.clone().map(|at| (items[at].key, at)))
    };
    let in_other = keys(other, o);
    let mut pairs: Vec<(usize, usize)> = keys(base, b)
        .into_iter()
        .filter_map(|(key, at)| {
            let pos = in_other.binary_search_by(|(k, _)| k.cmp(&key)).ok()?;
            Some((at, in_other[pos].1))
        })
        .collect();
    weavon_base::sort::sort_unstable(&mut pairs);
    longest_increasing(&pairs.iter().map(|&(_, y)| y).collect::<Vec<_>>())
        .into_iter()
        .map(|index| pairs[index])
        .collect()
}

/// Returns a longest common subsequence, or the first match of each base
/// block in order when the ranges are too large for a table.
fn longest_common(
    base: &[Item<'_>],
    other: &[Item<'_>],
    b: &Range<usize>,
    o: &Range<usize>,
) -> Vec<(usize, usize)> {
    let is_equal = |x: usize, y: usize| base[x].key == other[y].key;
    if b.len().saturating_mul(o.len()) > MAX_EXACT_CELLS {
        let mut positions: Vec<(Key, usize)> = o.clone().map(|y| (other[y].key, y)).collect();
        weavon_base::sort::sort_unstable(&mut positions);
        let mut next = o.start;
        return b
            .clone()
            .filter_map(|x| {
                let key = base[x].key;
                let idx = positions.partition_point(|&(k, y)| (k, y) < (key, next));
                let &(found_key, y) = positions.get(idx)?;
                if found_key != key {
                    return None;
                }
                next = y + 1;
                Some((x, y))
            })
            .collect();
    }
    let b_vec: Vec<usize> = b.clone().collect();
    let o_vec: Vec<usize> = o.clone().collect();
    best_in_order(&b_vec, &o_vec, &|x, y| {
        if is_equal(x, y) { 1.0 } else { 0.0 }
    })
}

/// Returns the pairs in order with the largest sum of scores. A pair with the
/// score 0 is never in the result.
#[inline(never)]
fn best_in_order(
    b: &[usize],
    o: &[usize],
    score: &dyn Fn(usize, usize) -> f64,
) -> Vec<(usize, usize)> {
    let width = o.len() + 1;
    let mut sums = vec![0.0f64; (b.len() + 1) * width];
    for x in (0..b.len()).rev() {
        for y in (0..o.len()).rev() {
            let skip = sums[(x + 1) * width + y].max(sums[x * width + y + 1]);
            let pair = score(b[x], o[y]);
            sums[x * width + y] = if pair > 0.0 {
                skip.max(pair + sums[(x + 1) * width + y + 1])
            } else {
                skip
            };
        }
    }
    let mut out = Vec::new();
    let (mut x, mut y) = (0, 0);
    while x < b.len() && y < o.len() {
        let here = sums[x * width + y];
        if here == sums[(x + 1) * width + y] {
            x += 1;
        } else if here == sums[x * width + y + 1] {
            y += 1;
        } else {
            out.push((b[x], o[y]));
            x += 1;
            y += 1;
        }
    }
    out
}

fn pair_equal_moved(base: &[Item<'_>], other: &[Item<'_>], alignment: &mut Alignment) {
    let mut raw: Vec<(Key, usize)> = alignment
        .free_other(0..other.len())
        .into_iter()
        .map(|o| (other[o].key, o))
        .collect();
    weavon_base::sort::sort_unstable_by(&mut raw, |a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut free: Vec<(Key, Vec<usize>)> = Vec::new();
    for (key, o) in raw {
        if let Some(last) = free.last_mut()
            && last.0 == key
        {
            last.1.push(o);
        } else {
            free.push((key, vec![o]));
        }
    }
    for b in alignment.free_base(0..base.len()) {
        if let Ok(pos) = free.binary_search_by(|(k, _)| k.cmp(&base[b].key))
            && let Some(o) = free[pos].1.pop()
        {
            alignment.pair(b, o);
        }
    }
}

/// Marks each paired block that is not in the longest run in base order.
fn mark_moved(alignment: &mut Alignment) {
    let pairs: Vec<(usize, usize)> = alignment
        .to_base
        .iter()
        .enumerate()
        .filter_map(|(o, b)| Some((o, (*b)?)))
        .collect();
    let in_order = longest_increasing(&pairs.iter().map(|&(_, b)| b).collect::<Vec<_>>());
    for (index, (o, _)) in pairs.into_iter().enumerate() {
        alignment.is_moved[o] = in_order.binary_search(&index).is_err();
    }
}

/// Returns the ranges between two pairs in base order.
fn gaps(alignment: &Alignment) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out = Vec::new();
    let (mut next_b, mut next_o) = (0, 0);
    for (o, b) in alignment.to_base.iter().enumerate() {
        if let Some(b) = *b
            && !alignment.is_moved[o]
        {
            out.push((next_b..b, next_o..o));
            (next_b, next_o) = (b + 1, o + 1);
        }
    }
    out.push((
        next_b..alignment.to_other.len(),
        next_o..alignment.to_base.len(),
    ));
    out
}

fn pair_edited(
    base: &[Item<'_>],
    other: &[Item<'_>],
    free_base: &[usize],
    free_other: &[usize],
) -> Vec<(usize, usize)> {
    let is_same_kind = |b: usize, o: usize| base[b].key.kind == other[o].key.kind;
    let in_order = || free_base.iter().copied().zip(free_other.iter().copied());
    let is_one_to_one =
        free_base.len() == free_other.len() && in_order().all(|(b, o)| is_same_kind(b, o));
    let is_text_known = free_base.iter().all(|b| base[*b].text.is_some());
    if is_one_to_one && (free_base.len() == 1 || !is_text_known) {
        return in_order().collect();
    }
    if free_base.len().saturating_mul(free_other.len()) > MAX_OVERLAP_CELLS {
        return in_order().filter(|&(b, o)| is_same_kind(b, o)).collect();
    }
    let grams_of = |items: &[Item<'_>], free: &[usize]| -> Vec<Option<Vec<Gram>>> {
        free.iter().map(|&at| items[at].text.map(grams)).collect()
    };
    let base_grams = grams_of(base, free_base);
    let other_grams = grams_of(other, free_other);
    let b_idx: Vec<usize> = (0..free_base.len()).collect();
    let o_idx: Vec<usize> = (0..free_other.len()).collect();
    best_in_order(&b_idx, &o_idx, &|bi, oi| {
        match (&base_grams[bi], &other_grams[oi]) {
            (Some(left), Some(right)) => {
                Some(overlap(left, right)).filter(|overlap| *overlap >= MIN_OVERLAP)
            }
            _ => None,
        }
        .unwrap_or(0.0)
    })
    .into_iter()
    .map(|(bi, oi)| (free_base[bi], free_other[oi]))
    .collect()
}

/// Four characters in a row. Two unrelated English paragraphs share many
/// pairs of characters, but few groups of four.
type Gram = [char; 4];

fn grams(text: &str) -> Vec<Gram> {
    let chars: Vec<char> = text.chars().collect();
    let mut grams: Vec<Gram> = chars.windows(4).map(|w| [w[0], w[1], w[2], w[3]]).collect();
    weavon_base::sort::sort(&mut grams);
    grams
}

/// Returns the Dice coefficient of two sorted lists.
fn overlap(left: &[Gram], right: &[Gram]) -> f64 {
    let total = left.len() + right.len();
    if total == 0 {
        return 0.0;
    }
    let (mut x, mut y, mut common) = (0, 0, 0usize);
    while x < left.len() && y < right.len() {
        match left[x].cmp(&right[y]) {
            Ordering::Less => x += 1,
            Ordering::Greater => y += 1,
            Ordering::Equal => {
                common += 1;
                x += 1;
                y += 1;
            }
        }
    }
    2.0 * common as f64 / total as f64
}

/// Returns the positions of a longest strictly increasing subsequence.
fn longest_increasing(values: &[usize]) -> Vec<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::with_capacity(values.len());
    for (at, value) in values.iter().enumerate() {
        let len = tails.partition_point(|tail| values[*tail] < *value);
        previous.push(len.checked_sub(1).map(|len| tails[len]));
        if len == tails.len() {
            tails.push(at);
        } else {
            tails[len] = at;
        }
    }
    let mut out: Vec<usize> =
        std::iter::successors(tails.last().copied(), |at| previous[*at]).collect();
    out.reverse();
    out
}
