//! The pairs of pages and the pairs of boxes.

use std::collections::HashMap;
use std::ops::Range;

use super::boxes::PageBox;
use super::{BoxDiff, BoxEdit, Prepared};
use crate::geometry::Rect;
use crate::sort::{sort_by_keys, total_cmp_key};

const MAX_PAGE_CELLS: usize = 1_000_000;
const PAGE_PERCENT: u32 = 30;
/// The boxes with equal content that a box is compared with.
const MAX_EQUAL: usize = 64;
/// The words of a page that count for its pair. The lists hold hashes in
/// order, so the first words of two lists are the same sample.
const PAGE_WORDS: usize = 512;
const TEXT_PERCENT: u32 = 50;
/// The largest distance of two fingerprints of pages with no text that are
/// the same page.
const LIKE_INK: u32 = 24;

type PagePairIndex = (Option<usize>, Option<usize>);

/// All pages of both lists, in order.
pub(super) fn pair_pages(old: &[Prepared], new: &[Prepared]) -> Vec<PagePairIndex> {
    let same =
        |(a, b): &(&Prepared, &Prepared)| a.side.fingerprint.same_layout(&b.side.fingerprint);
    let head = old.iter().zip(new).take_while(same).count();
    let shortest = old.len().min(new.len());
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(shortest - head)
        .take_while(same)
        .count();
    let middle = |pages: &[Prepared]| head..pages.len() - tail;
    let (a, b) = (middle(old), middle(new));
    let words = |pages: &[Prepared], range: &Range<usize>| -> Vec<Vec<u64>> {
        let pages = pages.get(range.clone()).unwrap_or(&[]);
        let words = |page: &Prepared| {
            let mut words: Vec<u64> = Vec::new();
            for item in &page.boxes {
                words.extend_from_slice(&item.words);
            }
            crate::sort::sort_u64(&mut words);
            words.truncate(PAGE_WORDS);
            words
        };
        pages.iter().map(words).collect()
    };
    let (old_words, new_words) = (words(old, &a), words(new, &b));
    let score = |i: usize, j: usize| {
        let (Some(x), Some(y)) = (old_words.get(i), new_words.get(j)) else {
            return 0;
        };
        if !x.is_empty() || !y.is_empty() {
            let percent = dice_percent(x, y);
            return if percent < PAGE_PERCENT { 0 } else { percent };
        }
        let print = |pages: &[Prepared], at: usize| Some(pages.get(at)?.side.fingerprint);
        match (print(old, a.start + i), print(new, b.start + j)) {
            (Some(x), Some(y)) if x.same_content(&y) => 100,
            (Some(x), Some(y)) if x.distance(&y) <= LIKE_INK => 50,
            _ => 0,
        }
    };
    let mut out: Vec<PagePairIndex> = (0..head).map(|page| (Some(page), Some(page))).collect();
    let (mut i, mut j) = (0, 0);
    let end = (a.len(), b.len());
    for (next_i, next_j) in best_pairs(end.0, end.1, &score).into_iter().chain([end]) {
        let (gap_a, gap_b) = (next_i - i, next_j - j);
        for step in 0..gap_a.max(gap_b) {
            let at = |start: usize, step: usize, gap: usize| (step < gap).then_some(start + step);
            let (x, y) = (at(a.start + i, step, gap_a), at(b.start + j, step, gap_b));
            if gap_a == gap_b {
                out.push((x, y));
            } else {
                out.extend(x.map(|x| (Some(x), None)));
                out.extend(y.map(|y| (None, Some(y))));
            }
        }
        if (next_i, next_j) != end {
            out.push((Some(a.start + next_i), Some(b.start + next_j)));
        }
        (i, j) = (next_i + 1, next_j + 1);
    }
    let last = (0..tail).map(|page| (Some(a.end + page), Some(b.end + page)));
    out.extend(last);
    out
}

/// The increasing pairs with the largest sum of scores. For long lists, only
/// pairs near the diagonal count.
fn best_pairs(n: usize, m: usize, score: &dyn Fn(usize, usize) -> u32) -> Vec<(usize, usize)> {
    if n == 0 || m == 0 {
        return Vec::new();
    }
    let width = if n.saturating_mul(m) <= MAX_PAGE_CELLS {
        m
    } else {
        (MAX_PAGE_CELLS / n).clamp(1, m)
    };
    let start = |i: usize| (i * m / n).saturating_sub(width / 2).min(m - width);
    // `best[j]` is the largest sum for the rows so far and `j` columns.
    let mut best = vec![0u64; m + 1];
    let mut paired: Vec<bool> = vec![false; n.saturating_mul(width)];
    let mut left: Vec<bool> = vec![false; n.saturating_mul(width)];
    let mut reached = m;
    for i in 0..n {
        let from = start(i);
        let known = best.get(reached).copied().unwrap_or(0);
        for value in best.iter_mut().skip(reached + 1) {
            *value = known;
        }
        reached = from + width;
        let mut diagonal = best.get(from).copied().unwrap_or(0);
        let mut before = diagonal;
        for step in 0..width {
            let j = from + step;
            let up = best.get(j + 1).copied().unwrap_or(0);
            let value = u64::from(score(i, j));
            let pair = diagonal + value;
            let is_pair = value > 0 && pair > up && pair > before;
            let total = if is_pair { pair } else { up.max(before) };
            if let Some(slot) = paired.get_mut(i * width + step) {
                *slot = is_pair;
            }
            if let Some(slot) = left.get_mut(i * width + step) {
                *slot = !is_pair && before > up;
            }
            if let Some(slot) = best.get_mut(j + 1) {
                *slot = total;
            }
            (diagonal, before) = (up, total);
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let from = start(i - 1);
        j = j.min(from + width);
        if j <= from {
            i -= 1;
            continue;
        }
        let at = (i - 1) * width + (j - 1 - from);
        if paired.get(at) == Some(&true) {
            i -= 1;
            j -= 1;
            out.push((i, j));
        } else if left.get(at) == Some(&true) {
            j -= 1;
        } else {
            i -= 1;
        }
    }
    out.reverse();
    out
}

/// The Dice score of two sorted lists in percent.
fn dice_percent(a: &[u64], b: &[u64]) -> u32 {
    let (mut x, mut y) = (a.iter().peekable(), b.iter().peekable());
    let mut shared = 0usize;
    while let (Some(p), Some(q)) = (x.peek(), y.peek()) {
        match p.cmp(q) {
            std::cmp::Ordering::Less => _ = x.next(),
            std::cmp::Ordering::Greater => _ = y.next(),
            std::cmp::Ordering::Equal => {
                shared += 1;
                x.next();
                y.next();
            }
        }
    }
    (200 * shared / (a.len() + b.len()).max(1)) as u32
}

/// The comparisons of boxes that remain for all pages.
pub(super) struct Effort {
    left: usize,
    /// `false` when a page did not get its comparisons.
    pub(super) complete: bool,
}

impl Effort {
    pub(super) fn new(left: usize) -> Self {
        Self {
            left,
            complete: true,
        }
    }

    fn take(&mut self, count: usize) -> bool {
        let left = self.left.checked_sub(count);
        self.left = left.unwrap_or(self.left);
        self.complete &= left.is_some();
        left.is_some()
    }
}

fn free<'b>(boxes: &'b [PageBox], partners: &[Option<usize>]) -> Vec<(usize, &'b PageBox)> {
    let mut found = Vec::new();
    for (at, (item, partner)) in boxes.iter().zip(partners).enumerate() {
        if partner.is_none() {
            found.push((at, item));
        }
    }
    found
}

struct Matcher<'b> {
    old: &'b [PageBox],
    new: &'b [PageBox],
    of_old: Vec<Option<usize>>,
    of_new: Vec<Option<usize>>,
}

impl Matcher<'_> {
    fn link(&mut self, old: usize, new: usize) -> bool {
        match (self.of_old.get_mut(old), self.of_new.get_mut(new)) {
            (Some(of_old @ None), Some(of_new @ None)) => {
                *of_old = Some(new);
                *of_new = Some(old);
                true
            }
            _ => false,
        }
    }

    fn free_old(&self) -> Vec<(usize, &PageBox)> {
        free(self.old, &self.of_old)
    }

    fn free_new(&self) -> Vec<(usize, &PageBox)> {
        free(self.new, &self.of_new)
    }

    fn link_unmoved(&mut self, tolerance: f32) {
        let step = f64::from(tolerance.max(0.05)) * 2.0;
        let cell = |rect: Rect| {
            let at = |value: f32| (f64::from(value) / step).floor() as i64;
            (at(rect.x0()), at(rect.y0()))
        };
        let mut by_place: HashMap<(u64, i64, i64), Vec<usize>> = HashMap::new();
        for (at, item) in self.new.iter().enumerate().rev() {
            let (x, y) = cell(item.bbox);
            by_place.entry((item.content, x, y)).or_default().push(at);
        }
        for (at, item) in self.old.iter().enumerate() {
            let (x, y) = cell(item.bbox);
            for around in 0..9 {
                let (dx, dy) = (around / 3 - 1, around % 3 - 1);
                let key = (item.content, x.saturating_add(dx), y.saturating_add(dy));
                let Some(places) = by_place.get_mut(&key) else {
                    continue;
                };
                let near = places.iter().rev().take(MAX_EQUAL).position(|&place| {
                    let other = self.new.get(place);
                    other.is_some_and(|other| distance(item.bbox, other.bbox) <= tolerance)
                });
                if let Some(near) = near {
                    let place = places.remove(places.len() - 1 - near);
                    self.link(at, place);
                    break;
                }
            }
        }
    }

    fn link_moved(&mut self) {
        let mut by_content: HashMap<u64, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (at, item) in self.free_old() {
            by_content.entry(item.content).or_default().0.push(at);
        }
        for (at, item) in self.free_new() {
            if let Some(lists) = by_content.get_mut(&item.content) {
                lists.1.push(at);
            }
        }
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (mut old, mut new) in by_content.into_values() {
            if old.len().max(new.len()) <= MAX_EQUAL {
                for &a in &old {
                    pairs.extend(new.iter().filter_map(|&b| {
                        let far = distance(self.old.get(a)?.bbox, self.new.get(b)?.bbox);
                        Some((far, a, b))
                    }));
                }
                continue;
            }
            let order = |boxes: &[PageBox], list: &mut Vec<usize>| {
                let mut keyed: Vec<(u32, u32, usize)> = list
                    .iter()
                    .map(|&at| {
                        let edges = boxes.get(at).map_or([0.0; 4], |item| item.bbox.edges());
                        (total_cmp_key(edges[1]), total_cmp_key(edges[0]), at)
                    })
                    .collect();
                sort_by_keys(&mut keyed, &[|entry| entry.0, |entry| entry.1]);
                list.clear();
                list.extend(keyed.into_iter().map(|entry| entry.2));
            };
            order(self.old, &mut old);
            order(self.new, &mut new);
            pairs.extend(old.into_iter().zip(new).map(|(a, b)| (0.0, a, b)));
        }
        sort_by_keys(&mut pairs, &[|pair| total_cmp_key(pair.0)]);
        for (_, a, b) in pairs {
            self.link(a, b);
        }
    }

    /// Boxes with a new content at almost the same place, or with almost the
    /// same text.
    fn link_edited(&mut self, effort: &mut Effort) {
        let (old, new) = (self.free_old(), self.free_new());
        if !effort.take(old.len().saturating_mul(new.len())) {
            return;
        }
        let mut pairs: Vec<(u32, f32, usize, usize)> = Vec::new();
        for &(a, x) in &old {
            for &(b, y) in new.iter().filter(|(_, y)| y.kind == x.kind) {
                if x.word_bits & y.word_bits == 0 && x.bbox.intersect(y.bbox).is_none() {
                    continue;
                }
                let overlap = (x.bbox.iou(y.bbox) * 100.0) as u32;
                let words = dice_percent(&x.words, &y.words);
                let is_near = overlap >= 50 || overlap >= 20 && on_one_line(x.bbox, y.bbox);
                if is_near || words >= TEXT_PERCENT {
                    pairs.push((overlap + words, distance(x.bbox, y.bbox), a, b));
                }
            }
        }
        sort_by_keys(&mut pairs, &[|pair| !pair.0, |pair| total_cmp_key(pair.1)]);
        for (.., a, b) in pairs {
            self.link(a, b);
        }
    }
}

fn on_one_line(a: Rect, b: Rect) -> bool {
    let common = a.y1().min(b.y1()) - a.y0().max(b.y0());
    common >= 0.8 * a.height().max(b.height())
}

/// The largest distance of two equal edges.
fn distance(a: Rect, b: Rect) -> f32 {
    let edges = a.edges().into_iter().zip(b.edges());
    edges.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

pub(super) fn pair_boxes(
    old: &[PageBox],
    new: &[PageBox],
    tolerance: f32,
    effort: &mut Effort,
) -> Vec<BoxDiff> {
    let mut matcher = Matcher {
        old,
        new,
        of_old: vec![None; old.len()],
        of_new: vec![None; new.len()],
    };
    matcher.link_unmoved(tolerance);
    matcher.link_moved();
    matcher.link_edited(effort);
    let added = matcher.free_new().into_iter().map(|(_, item)| BoxDiff {
        kind: item.kind,
        old: None,
        new: Some(item.side()),
        edits: Vec::new(),
    });
    let mut out: Vec<BoxDiff> = Vec::new();
    for (item, partner) in old.iter().zip(&matcher.of_old) {
        let partner = partner.and_then(|at| new.get(at));
        let edits = partner.map_or_else(Vec::new, |partner| edits(item, partner, tolerance));
        if partner.is_none() || !edits.is_empty() {
            out.push(BoxDiff {
                kind: item.kind,
                old: Some(item.side()),
                new: partner.map(PageBox::side),
                edits,
            });
        }
    }
    // A box that is gone comes before a new box at the same place.
    out.extend(added);
    fn diff_edge(diff: &BoxDiff, edge: usize) -> u32 {
        let side = diff.new.as_ref().or(diff.old.as_ref());
        total_cmp_key(side.map_or(0.0, |side| side.bbox.edges()[edge]))
    }
    sort_by_keys(
        &mut out,
        &[
            |diff| diff_edge(diff, 1),
            |diff| diff_edge(diff, 0),
            |diff| diff.kind as u32,
        ],
    );
    out
}

fn edits(old: &PageBox, new: &PageBox, tolerance: f32) -> Vec<BoxEdit> {
    let mut out = Vec::new();
    let (a, b) = (old.bbox, new.bbox);
    let (dx, dy) = (b.x0() - a.x0(), b.y0() - a.y0());
    if dx.abs() > tolerance || dy.abs() > tolerance {
        out.push(BoxEdit::Moved { dx, dy });
    }
    let is_new_content = old.content != new.content;
    let (dw, dh) = (b.width() - a.width(), b.height() - a.height());
    // A new text has a new width.
    let width_counts = !(is_new_content && old.text.is_some());
    if dw.abs() > tolerance && width_counts || dh.abs() > tolerance {
        out.push(BoxEdit::Resized { dw, dh });
    }
    if is_new_content {
        out.push(BoxEdit::Content);
    }
    // The style of a line with more than one style depends on its text.
    if old.style != new.style && (!is_new_content || old.one_style && new.one_style) {
        out.push(BoxEdit::Style);
    }
    out
}
