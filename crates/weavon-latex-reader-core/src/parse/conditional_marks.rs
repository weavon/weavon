//! The `\else` and the `\fi` of each conditional of the input. A new flag of
//! `\newif` changes the count of its own words only, so many flags do not match
//! the conditionals of the whole input again.

use super::DEADLINE_STEPS;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::ops::Range;
use weavon_ast::Text;

/// Roles folded into one leaf of the segment tree.
const BLOCK: usize = 32;

/// Position of a matching `\else` or `\fi` in the source token stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CondMark {
    index: u32,
    /// When the marker occurred inside a `\verb|...|` token, the non-zero byte
    /// offset inside that token's text immediately after the keyword.
    verb_tail: Option<NonZeroU32>,
}

impl CondMark {
    #[inline]
    pub fn new(index: usize, verb_tail: Option<usize>) -> Self {
        Self {
            index: u32::try_from(index).unwrap_or(u32::MAX),
            verb_tail: verb_tail
                .and_then(|off| NonZeroU32::new(u32::try_from(off).unwrap_or(u32::MAX))),
        }
    }

    #[inline]
    pub fn index(self) -> usize {
        self.index as usize
    }

    #[inline]
    pub fn verb_tail(self) -> Option<usize> {
        self.verb_tail.map(|off| off.get() as usize)
    }
}

/// What a conditional word does to the number of open conditionals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Starts,
    Divides,
    Ends,
    None,
}

const FAR: i32 = i32::MAX / 2;

#[derive(Clone, Copy)]
pub struct Nesting {
    sum: i32,
    /// The least sum of the words up to and including one of them.
    least: i32,
    /// The least sum of the words before an `\else`.
    least_at_else: i32,
    /// The most that a range of words up to the end of this one adds.
    most_at_end: i32,
}

impl Nesting {
    pub const EMPTY: Nesting = Nesting {
        sum: 0,
        least: FAR,
        least_at_else: FAR,
        most_at_end: -FAR,
    };

    pub fn of(role: Role) -> Nesting {
        let sum = match role {
            Role::Starts => 1,
            Role::Ends => -1,
            Role::Divides | Role::None => 0,
        };
        Nesting {
            sum,
            least: sum,
            least_at_else: if role == Role::Divides { 0 } else { FAR },
            most_at_end: sum,
        }
    }

    pub fn then(self, next: Nesting) -> Nesting {
        Nesting {
            sum: self.sum + next.sum,
            least: self.least.min(self.sum + next.least),
            least_at_else: self.least_at_else.min(self.sum + next.least_at_else),
            most_at_end: next.most_at_end.max(next.sum + self.most_at_end),
        }
    }

    fn outer_ends(self) -> usize {
        usize::try_from(-self.least).unwrap_or(0)
    }

    pub fn divides_outer(self) -> bool {
        self.least_at_else <= 0
    }

    /// The number of open conditionals at the end of the range, or `None` when
    /// a `\fi` of the range ends a conditional from before it.
    pub fn open(self) -> Option<usize> {
        usize::try_from(self.sum)
            .ok()
            .filter(|_| self.outer_ends() == 0)
    }
}

#[derive(Default)]
pub struct FiProfile {
    /// For each token of `pending`, the nesting of the conditional words below it.
    pub sums: Vec<Nesting>,
    /// The number of changed words that `sums` includes.
    pub changes_read: usize,
}

#[inline(never)]
fn fold_roles(roles: &[Role]) -> Nesting {
    roles
        .iter()
        .fold(Nesting::EMPTY, |acc, &role| acc.then(Nesting::of(role)))
}

#[inline(never)]
fn block_nesting(roles: &[Role], block: usize) -> Nesting {
    let start = block * BLOCK;
    let end = (start + BLOCK).min(roles.len());
    fold_roles(&roles[start..end])
}

#[inline(never)]
fn scan_first(
    roles: &[Role],
    from: usize,
    end: usize,
    sum: &mut i32,
    limit: i32,
    least: fn(Nesting) -> i32,
) -> Option<usize> {
    let slice = roles.get(from..end)?;
    for (offset, &role) in slice.iter().enumerate() {
        let n = Nesting::of(role);
        if *sum + least(n) <= limit {
            return Some(from + offset);
        }
        *sum += n.sum;
    }
    None
}

#[inline(never)]
fn scan_last_open(roles: &[Role], start: usize, end: usize, sum: &mut i32) -> Option<usize> {
    let slice = roles.get(start..end)?;
    for (offset, &role) in slice.iter().enumerate().rev() {
        let n = Nesting::of(role);
        if *sum + n.most_at_end > 0 {
            return Some(start + offset);
        }
        *sum += n.sum;
    }
    None
}

#[derive(Default)]
struct Tree {
    ranges: Vec<Nesting>,
    leaves: usize,
}

impl Tree {
    #[inline(never)]
    fn new(roles: &[Role], keep_going: &mut dyn FnMut() -> bool) -> Option<Tree> {
        if !keep_going() {
            return None;
        }
        if roles.is_empty() {
            return Some(Tree::default());
        }
        let num_blocks = roles.len().div_ceil(BLOCK);
        let leaves = num_blocks.next_power_of_two();
        let nodes = leaves + num_blocks;
        let block_step = (DEADLINE_STEPS / BLOCK).max(1);
        let mut ranges = Vec::with_capacity(nodes);
        for start in (0..nodes).step_by(DEADLINE_STEPS) {
            if start > 0 && !keep_going() {
                return None;
            }
            let end = (start + DEADLINE_STEPS).min(nodes);
            ranges.resize(end, Nesting::EMPTY);
        }
        for block_start in (0..num_blocks).step_by(block_step) {
            if block_start > 0 && !keep_going() {
                return None;
            }
            let block_end = (block_start + block_step).min(num_blocks);
            for block in block_start..block_end {
                if let Some(slot) = ranges.get_mut(leaves + block) {
                    *slot = block_nesting(roles, block);
                }
            }
        }
        let mut tree = Tree { ranges, leaves };
        for node in (1..leaves).rev() {
            if node.is_multiple_of(DEADLINE_STEPS) && !keep_going() {
                return None;
            }
            tree.join(node);
        }
        Some(tree)
    }

    fn range(&self, node: usize) -> Nesting {
        self.ranges.get(node).copied().unwrap_or(Nesting::EMPTY)
    }

    fn join(&mut self, node: usize) {
        let joined = self.range(2 * node).then(self.range(2 * node + 1));
        if let Some(range) = self.ranges.get_mut(node) {
            *range = joined;
        }
    }

    #[inline(never)]
    fn set(&mut self, words: &[usize], roles: &[Role]) {
        if self.leaves == 0 {
            return;
        }
        let mut nodes = Vec::with_capacity(words.len());
        for &word in words {
            let block = word / BLOCK;
            let node = block + self.leaves;
            if nodes.last() != Some(&node) {
                if let Some(range) = self.ranges.get_mut(node) {
                    *range = block_nesting(roles, block);
                }
                nodes.push(node);
            }
        }
        while nodes.first().is_some_and(|&node| node > 1) {
            nodes.iter_mut().for_each(|node| *node /= 2);
            nodes.dedup();
            nodes.iter().for_each(|&node| self.join(node));
        }
    }

    fn open_before(&self, to: usize, roles: &[Role]) -> i32 {
        let before = self.between(0..to, roles);
        before.sum - before.least.min(0)
    }

    #[inline(never)]
    fn between_blocks(&self, blocks: Range<usize>) -> Nesting {
        let (mut from, mut to) = (blocks.start + self.leaves, blocks.end + self.leaves);
        let (mut first, mut last) = (Nesting::EMPTY, Nesting::EMPTY);
        while from < to {
            if from % 2 == 1 {
                first = first.then(self.range(from));
                from += 1;
            }
            if to % 2 == 1 {
                to -= 1;
                last = self.range(to).then(last);
            }
            from /= 2;
            to /= 2;
        }
        first.then(last)
    }

    #[inline(never)]
    fn between(&self, words: Range<usize>, roles: &[Role]) -> Nesting {
        let end = words.end.min(roles.len());
        if words.start >= end {
            return Nesting::EMPTY;
        }
        let b_start = words.start / BLOCK;
        let b_end = end / BLOCK;
        if b_start == b_end {
            return fold_roles(&roles[words.start..end]);
        }
        let (prefix, tree_from) = if !words.start.is_multiple_of(BLOCK) {
            (
                fold_roles(&roles[words.start..(b_start + 1) * BLOCK]),
                b_start + 1,
            )
        } else {
            (Nesting::EMPTY, b_start)
        };
        let middle = if tree_from < b_end {
            self.between_blocks(tree_from..b_end)
        } else {
            Nesting::EMPTY
        };
        let suffix = if !end.is_multiple_of(BLOCK) {
            fold_roles(&roles[b_end * BLOCK..end])
        } else {
            Nesting::EMPTY
        };
        prefix.then(middle).then(suffix)
    }

    /// The first word from `from` on where `least` of the words since `from` is
    /// `limit` or less.
    #[inline(never)]
    fn first(
        &self,
        from: usize,
        limit: i32,
        least: fn(Nesting) -> i32,
        roles: &[Role],
    ) -> Option<usize> {
        if from >= roles.len() || self.leaves == 0 {
            return None;
        }
        let mut sum = 0i32;
        let b = from / BLOCK;
        let b_start = if !from.is_multiple_of(BLOCK) {
            let block_end = ((b + 1) * BLOCK).min(roles.len());
            if let Some(found) = scan_first(roles, from, block_end, &mut sum, limit, least) {
                return Some(found);
            }
            b + 1
        } else {
            b
        };
        if b_start >= self.leaves || b_start * BLOCK >= roles.len() {
            return None;
        }
        let mut node = b_start + self.leaves;
        loop {
            while node.is_multiple_of(2) {
                node /= 2;
            }
            if sum + least(self.range(node)) <= limit {
                break;
            }
            sum += self.range(node).sum;
            node += 1;
            if node.is_power_of_two() {
                return None;
            }
        }
        while node < self.leaves {
            node *= 2;
            if sum + least(self.range(node)) > limit {
                sum += self.range(node).sum;
                node += 1;
            }
        }
        let start = (node - self.leaves) * BLOCK;
        let end = (start + BLOCK).min(roles.len());
        scan_first(roles, start, end, &mut sum, limit, least)
    }

    /// The last word before `to` that starts a conditional which is open there.
    #[inline(never)]
    fn last_open(&self, to: usize, roles: &[Role]) -> Option<usize> {
        let to = to.min(roles.len());
        if to == 0 || self.leaves == 0 {
            return None;
        }
        let mut sum = 0i32;
        let b_end = to / BLOCK;
        if !to.is_multiple_of(BLOCK)
            && let Some(found) = scan_last_open(roles, b_end * BLOCK, to, &mut sum)
        {
            return Some(found);
        }
        if b_end == 0 {
            return None;
        }
        let mut node = b_end + self.leaves;
        loop {
            node -= 1;
            while node > 1 && node % 2 == 1 {
                node /= 2;
            }
            if sum + self.range(node).most_at_end > 0 {
                break;
            }
            sum += self.range(node).sum;
            if node.is_power_of_two() {
                return None;
            }
        }
        while node < self.leaves {
            node = 2 * node + 1;
            if sum + self.range(node).most_at_end <= 0 {
                sum += self.range(node).sum;
                node -= 1;
            }
        }
        let start = (node - self.leaves) * BLOCK;
        let end = (start + BLOCK).min(roles.len());
        scan_last_open(roles, start, end, &mut sum)
    }
}

struct Use {
    word: u32,
    newif_before: Option<u32>,
}

#[derive(Default)]
struct Uses {
    starts: bool,
    places: Vec<Use>,
}

/// The end of the outermost conditional that is open at the start of a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchEnd {
    Found(CondMark),
    /// The number of conditionals that stay open.
    StillOpen(usize),
}

#[derive(Default)]
pub struct ConditionalMarks {
    words: Vec<CondMark>,
    roles: Vec<Role>,
    tree: Tree,
    uses: HashMap<Text, usize>,
    use_entries: Vec<Uses>,
    pub changes_read: usize,
    pub has_all_words: bool,
    pub depends_on_open: bool,
}

impl ConditionalMarks {
    pub fn with_capacity(words: usize) -> ConditionalMarks {
        ConditionalMarks {
            words: Vec::with_capacity(words),
            roles: Vec::with_capacity(words),
            ..ConditionalMarks::default()
        }
    }

    pub fn push(&mut self, mark: CondMark, role: Role) {
        self.words.push(mark);
        self.roles.push(role);
    }

    pub fn push_use(
        &mut self,
        mark: CondMark,
        word: &str,
        starts: bool,
        newif_before: Option<usize>,
    ) {
        let entry_idx = match self.uses.get(word).copied() {
            Some(idx) => idx,
            None => {
                let idx = self.use_entries.len();
                self.use_entries.push(Uses::default());
                self.uses.insert(Text::from(word), idx);
                idx
            }
        };
        if let Some(uses) = self.use_entries.get_mut(entry_idx) {
            uses.starts = starts;
            uses.places.push(Use {
                word: self.words.len() as u32,
                newif_before: newif_before.map(|newif| newif as u32),
            });
        }
        let role = if starts { Role::Starts } else { Role::None };
        self.push(mark, role);
    }

    pub fn finish(&mut self) {
        self.finish_with_check(&mut || true);
    }

    /// Builds the index in batches. A stop leaves the previous index untouched.
    pub fn finish_with_check(&mut self, keep_going: &mut dyn FnMut() -> bool) -> bool {
        let Some(tree) = Tree::new(&self.roles, keep_going) else {
            return false;
        };
        self.tree = tree;
        true
    }

    pub fn uses_word(&self, word: &str) -> bool {
        self.uses.contains_key(word)
    }

    pub fn count_changes(&self, word: &str, starts: bool) -> usize {
        self.uses
            .get(word)
            .and_then(|&idx| self.use_entries.get(idx))
            .filter(|uses| uses.starts != starts)
            .map_or(0, |uses| uses.places.len())
    }

    /// Gives each use of `word` its new role. Returns the index of the last
    /// token that the change affects, `usize::MAX` for the rest of the input,
    /// or `None` when no use changes.
    pub fn set_word(&mut self, word: &str, starts: bool, position: usize) -> Option<usize> {
        let &entry_idx = self.uses.get(word)?;
        let uses = self.use_entries.get_mut(entry_idx)?;
        uses.starts = starts;
        let mut changed = Vec::with_capacity(uses.places.len());
        for &Use { word, newif_before } in &uses.places {
            let word = word as usize;
            let starts = starts && newif_before.is_none_or(|newif| newif as usize >= position);
            let role = if starts { Role::Starts } else { Role::None };
            if let Some(old) = self.roles.get_mut(word).filter(|old| **old != role) {
                *old = role;
                changed.push(word);
            }
        }
        let after = changed.last()? + 1;
        let open = self.tree.open_before(after, &self.roles);
        self.tree.set(&changed, &self.roles);
        let open = open.max(self.tree.open_before(after, &self.roles));
        let end = match open {
            0 => Some(after - 1),
            _ => self
                .tree
                .first(after, -open, |range| range.least, &self.roles),
        };
        let index = |end: usize| self.words.get(end).map_or(0, |mark| mark.index());
        Some(end.map_or(usize::MAX, index))
    }

    fn word_at(&self, index: usize) -> Option<usize> {
        let word = self.words.partition_point(|mark| mark.index() < index);
        let mark = self.words.get(word)?;
        (mark.index() == index && mark.verb_tail().is_none()).then_some(word)
    }

    fn marks_from(&self, word: usize) -> Option<(Option<usize>, usize)> {
        let end = self
            .tree
            .first(word, -1, |range| range.least, &self.roles)?;
        let divides = self
            .tree
            .first(word, 0, |range| range.least_at_else, &self.roles);
        Some((divides.filter(|&word| word < end), end))
    }

    pub fn starts_at(&self, index: usize) -> bool {
        let word = self.word_at(index);
        word.is_some_and(|word| self.roles.get(word) == Some(&Role::Starts))
    }

    pub fn branches_in(&self, range: Range<usize>, open: usize) -> (Option<CondMark>, BranchEnd) {
        let word_from = |index: usize| self.words.partition_point(|mark| mark.index() < index);
        let from = word_from(range.start);
        if open == 1
            && self.roles.get(from) == Some(&Role::Ends)
            && let Some(&end) = self.words.get(from)
            && end.index() < range.end
        {
            return (None, BranchEnd::Found(end));
        }
        let to = if range.end == usize::MAX {
            self.words.len()
        } else {
            word_from(range.end)
        };
        let all_end = -(open as i32);
        let end = self
            .tree
            .first(from, all_end, |range| range.least, &self.roles);
        let end = end.filter(|&word| word < to);
        let only_outermost = all_end + 1;
        let divides = self.tree.first(
            from,
            only_outermost,
            |range| range.least_at_else,
            &self.roles,
        );
        let divides = divides.filter(|&word| word < end.unwrap_or(to));
        let mark = |word: usize| self.words.get(word).copied();
        let still_open = || {
            let change = self.tree.between(from..to, &self.roles).sum;
            BranchEnd::StillOpen(open.saturating_add_signed(change as isize))
        };
        (
            divides.and_then(mark),
            end.and_then(mark).map_or_else(still_open, BranchEnd::Found),
        )
    }

    /// The index of the token that starts the conditional which the token
    /// `index` divides or ends.
    pub fn start_of(&self, index: usize) -> Option<usize> {
        let word = self.word_at(index)?;
        if !matches!(self.roles.get(word), Some(Role::Divides | Role::Ends)) {
            return None;
        }
        if self.roles.get(word) == Some(&Role::Ends)
            && let Some(prev) = word.checked_sub(1)
            && self.roles.get(prev) == Some(&Role::Starts)
        {
            let start = self.words.get(prev)?;
            return start.verb_tail().is_none().then_some(start.index());
        }
        let start = self.tree.last_open(word, &self.roles)?;
        let (divides, end) = self.marks_from(start + 1)?;
        let mark = self.words.get(start)?;
        (mark.verb_tail().is_none() && (divides == Some(word) || end == word))
            .then_some(mark.index())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cond_mark_is_compact() {
        assert_eq!(size_of::<CondMark>(), 8);
    }

    #[test]
    fn a_stop_during_indexing_leaves_no_partial_matches() {
        let mut marks = ConditionalMarks::default();
        for index in 0..DEADLINE_STEPS * 4 {
            let mark = CondMark::new(index, None);
            marks.push(
                mark,
                if index % 2 == 0 {
                    Role::Starts
                } else {
                    Role::Ends
                },
            );
        }
        let mut first = true;
        assert!(!marks.finish_with_check(&mut || std::mem::take(&mut first)));
        assert!(marks.tree.ranges.is_empty());
        marks.finish();
        assert_eq!(marks.start_of(1), Some(0));
    }

    fn expected(roles: &[Role]) -> Vec<Option<(Option<usize>, usize)>> {
        let mut found = vec![None; roles.len()];
        let mut open: Vec<(usize, Option<usize>)> = Vec::new();
        for (word, role) in roles.iter().enumerate() {
            match role {
                Role::Starts => open.push((word, None)),
                Role::Divides => {
                    if let Some((_, divides @ None)) = open.last_mut() {
                        *divides = Some(word);
                    }
                }
                Role::Ends => {
                    if let Some((start, divides)) = open.pop() {
                        found[start] = Some((divides, word));
                    }
                }
                Role::None => {}
            }
        }
        found
    }

    fn found(marks: &ConditionalMarks) -> Vec<Option<(Option<usize>, usize)>> {
        let size = marks.words.len();
        (0..size)
            .map(|index| {
                if !marks.starts_at(index) {
                    return None;
                }
                let (divides, end) = marks.branches_in(index + 1..size, 1);
                let BranchEnd::Found(end) = end else {
                    return None;
                };
                assert_eq!(marks.start_of(end.index()), Some(index));
                if let Some(divides) = divides {
                    assert_eq!(marks.start_of(divides.index()), Some(index));
                }
                Some((divides.map(CondMark::index), end.index()))
            })
            .collect()
    }

    fn branches_of_a_stack(
        roles: &[Role],
        words: Range<usize>,
        mut open: usize,
    ) -> (Option<CondMark>, BranchEnd) {
        let mark = |index| CondMark::new(index, None);
        let mut divides = None;
        for word in words {
            match roles[word] {
                Role::Starts => open += 1,
                Role::Divides if open == 1 => divides = divides.or(Some(mark(word))),
                Role::Ends if open == 1 => return (divides, BranchEnd::Found(mark(word))),
                Role::Ends => open -= 1,
                Role::Divides | Role::None => {}
            }
        }
        (divides, BranchEnd::StillOpen(open))
    }

    fn assert_branches_of_a_stack(marks: &ConditionalMarks, words: Range<usize>) {
        for open in 1..=3 {
            assert_eq!(
                marks.branches_in(words.clone(), open),
                branches_of_a_stack(&marks.roles, words.clone(), open),
                "{:?} {words:?} {open}",
                marks.roles
            );
        }
    }

    #[test]
    fn the_branches_in_a_range_are_the_branches_of_a_stack() {
        let roles = [Role::Starts, Role::Divides, Role::Ends, Role::None];
        for number in 0..4usize.pow(5) {
            let mut marks = ConditionalMarks::default();
            for index in 0..5 {
                let mark = CondMark::new(index, None);
                marks.push(mark, roles[number / 4usize.pow(index as u32) % 4]);
            }
            marks.finish();
            assert_branches_of_a_stack(&marks, 0..5);
        }
    }

    #[test]
    fn new_conditionals_give_the_matches_of_a_stack() {
        let mut seed = 7u32;
        let mut next = |count: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % count
        };
        for size in (0..60).chain([63, 64, 65, 95, 96, 97, 160, 257]) {
            let mut marks = ConditionalMarks::default();
            for index in 0..size {
                let mark = CondMark::new(index, None);
                match next(6) {
                    0 => marks.push(mark, Role::Starts),
                    1 => marks.push(mark, Role::Divides),
                    2 | 3 => marks.push(mark, Role::Ends),
                    _ => marks.push_use(mark, ["a", "b", "c"][next(3) as usize], false, None),
                }
            }
            marks.finish();
            assert_eq!(found(&marks), expected(&marks.roles));
            for start in (0..size).step_by(if size > 64 { 7 } else { 1 }) {
                assert_branches_of_a_stack(&marks, start..start + (size - start) / 2);
            }
            for _ in 0..8 {
                let word = ["a", "b", "c"][next(3) as usize];
                let before = found(&marks);
                let last = marks.set_word(word, next(2) == 0, 0);
                let after = found(&marks);
                assert_eq!(after, expected(&marks.roles));
                let same_from = last.map_or(0, |last| last.saturating_add(1));
                assert_eq!(
                    before.get(same_from..).unwrap_or_default(),
                    after.get(same_from..).unwrap_or_default()
                );
            }
        }
    }
}
