//! The `\else` and the `\fi` of each conditional of the input. A new flag of
//! `\newif` changes the count of its own words only, so many flags do not match
//! the conditionals of the whole input again.

use std::collections::HashMap;
use std::ops::Range;

/// Position of a matching `\else` or `\fi` in the source token stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CondMark {
    pub index: usize,
    /// When the marker occurred inside a `\verb|...|` token, the byte offset
    /// inside that token's text immediately after the keyword.
    pub verb_tail: Option<usize>,
}

/// What a conditional word does to the number of open conditionals.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Starts,
    Divides,
    Ends,
    /// The word starts a conditional only while a flag or a macro makes it one.
    None,
}

const FAR: i32 = i32::MAX / 2;

/// How the words of a range nest. `sum` is the number of conditionals that the
/// range opens minus the number that it ends.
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

    /// The number of conditionals from before the range that it ends.
    fn outer_ends(self) -> usize {
        usize::try_from(-self.least).unwrap_or(0)
    }

    /// True when a `\fi` of the range ends a conditional from before it.
    pub fn ends_outer(self) -> bool {
        self.outer_ends() > 0
    }

    /// True when an `\else` of the range divides a conditional from before it.
    pub fn divides_outer(self) -> bool {
        self.least_at_else <= 0
    }

    /// The number of conditionals that a range without a `\fi` for an earlier
    /// conditional leaves open.
    pub fn open(self) -> usize {
        usize::try_from(self.sum).unwrap_or(0)
    }
}

/// A binary tree of [`Nesting`]s. The root is at 1, and the children of `node`
/// are at `2 * node` and `2 * node + 1`.
#[derive(Default)]
struct Tree {
    ranges: Vec<Nesting>,
    leaves: usize,
}

impl Tree {
    fn new(roles: &[Role]) -> Tree {
        let leaves = roles.len().next_power_of_two();
        let mut ranges = vec![Nesting::EMPTY; leaves];
        ranges.extend(roles.iter().map(|&role| Nesting::of(role)));
        ranges.resize(2 * leaves, Nesting::EMPTY);
        let mut tree = Tree { ranges, leaves };
        for node in (1..leaves).rev() {
            tree.join(node);
        }
        tree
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

    fn set(&mut self, word: usize, role: Role) {
        let mut node = word + self.leaves;
        if let Some(range) = self.ranges.get_mut(node) {
            *range = Nesting::of(role);
        }
        while node > 1 {
            node /= 2;
            self.join(node);
        }
    }

    fn between(&self, words: Range<usize>) -> Nesting {
        let (mut from, mut to) = (words.start + self.leaves, words.end + self.leaves);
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

    /// The first word from `from` on where `least` of the words since `from` is
    /// `limit` or less.
    fn first(&self, from: usize, limit: i32, least: fn(Nesting) -> i32) -> Option<usize> {
        if from >= self.leaves {
            return None;
        }
        let mut node = from + self.leaves;
        let mut sum = 0;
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
        Some(node - self.leaves)
    }

    /// The last word before `to` that starts a conditional which is open there.
    fn last_open(&self, to: usize) -> Option<usize> {
        if to == 0 {
            return None;
        }
        let mut node = to + self.leaves;
        let mut sum = 0;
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
        Some(node - self.leaves)
    }
}

/// The places of one word that is not a conditional of TeX.
#[derive(Default)]
struct Uses {
    starts: bool,
    /// The place, and the index of the `\newif` before it.
    words: Vec<(usize, Option<usize>)>,
}

#[derive(Default)]
pub struct ConditionalMarks {
    words: Vec<CondMark>,
    roles: Vec<Role>,
    tree: Tree,
    uses: HashMap<Box<str>, Uses>,
    /// The number of entries of `Parser::changed_words` that the marks know.
    pub changes_read: usize,
    /// The marks hold each control word, because a macro can make each one a
    /// conditional.
    pub has_all_words: bool,
    /// The words depend on the conditionals at the start of the match, because a
    /// `\verb` token counts only in a conditional.
    pub has_verb: bool,
}

impl ConditionalMarks {
    pub fn push(&mut self, mark: CondMark, role: Role) {
        self.words.push(mark);
        self.roles.push(role);
    }

    /// Adds a word that is not a conditional of TeX.
    pub fn push_use(&mut self, mark: CondMark, word: &str, starts: bool, newif: Option<usize>) {
        if !self.uses.contains_key(word) {
            self.uses.insert(word.into(), Uses::default());
        }
        if let Some(uses) = self.uses.get_mut(word) {
            uses.starts = starts;
            uses.words.push((self.words.len(), newif));
        }
        let role = if starts { Role::Starts } else { Role::None };
        self.push(mark, role);
    }

    pub fn finish(&mut self) {
        self.tree = Tree::new(&self.roles);
    }

    pub fn uses_word(&self, word: &str) -> bool {
        self.uses.contains_key(word)
    }

    /// The number of places that change when `word` starts or stops to be a
    /// conditional.
    pub fn count_changes(&self, word: &str, starts: bool) -> usize {
        self.uses
            .get(word)
            .filter(|uses| uses.starts != starts)
            .map_or(0, |uses| uses.words.len())
    }

    /// Gives the places of `word` their new role. The parser read each `\newif`
    /// before `position`, so the name after it is no conditional. Returns the
    /// index of the last token that the change can concern.
    pub fn set_word(&mut self, word: &str, starts: bool, position: usize) -> Option<usize> {
        let uses = self.uses.get_mut(word)?;
        uses.starts = starts;
        let mut last = None;
        for &(word, newif) in &uses.words {
            let starts = starts && newif.is_none_or(|newif| newif >= position);
            let role = if starts { Role::Starts } else { Role::None };
            let Some(old) = self.roles.get_mut(word).filter(|old| **old != role) else {
                continue;
            };
            *old = role;
            let before = self.tree.between(0..word).then(Nesting::of(Role::Starts));
            // After this word, no conditional from before the change is open.
            let closed = before.least.min(0) - before.sum;
            let end = self.tree.first(word + 1, closed, |range| range.least);
            let end = end.map_or(usize::MAX, |end| self.words.get(end).map_or(0, |w| w.index));
            last = last.max(Some(end));
            self.tree.set(word, role);
        }
        last
    }

    fn word_at(&self, index: usize) -> Option<usize> {
        let word = self.words.partition_point(|mark| mark.index < index);
        let mark = self.words.get(word)?;
        (mark.index == index && mark.verb_tail.is_none()).then_some(word)
    }

    /// The `\else` and the `\fi`, from `word` on, of the conditional that is
    /// open there.
    fn marks_from(&self, word: usize) -> Option<(Option<usize>, usize)> {
        let end = self.tree.first(word, -1, |range| range.least)?;
        let divides = self.tree.first(word, 0, |range| range.least_at_else);
        Some((divides.filter(|&word| word < end), end))
    }

    fn found(&self, marks: (Option<usize>, usize)) -> Option<(Option<CondMark>, CondMark)> {
        let (divides, end) = marks;
        let divides = divides.and_then(|word| self.words.get(word).copied());
        Some((divides, *self.words.get(end)?))
    }

    /// The `\else` and the `\fi` of the conditional that starts at the token
    /// `index`.
    pub fn branches(&self, index: usize) -> Option<(Option<CondMark>, CondMark)> {
        let start = self.word_at(index)?;
        if self.roles.get(start) != Some(&Role::Starts) {
            return None;
        }
        self.found(self.marks_from(start + 1)?)
    }

    /// The `\else` and the `\fi` in the input tokens `range` of the outermost of
    /// `open` conditionals that start before it. The error is the number of them
    /// that stay open.
    pub fn branches_in(
        &self,
        range: Range<usize>,
        open: usize,
    ) -> (Option<CondMark>, Result<CondMark, usize>) {
        let word_from = |index: usize| self.words.partition_point(|mark| mark.index < index);
        let (mut from, mut to) = (word_from(range.start), word_from(range.end));
        let ended = self.tree.between(from..to).outer_ends();
        let end_of = |from: usize, count: usize| {
            let end = self.tree.first(from, -(count as i32), |range| range.least);
            end.and_then(|end| Some((end, *self.words.get(end)?)))
        };
        let end = end_of(from, open).filter(|_| ended >= open);
        if ended + 1 < open {
            return (None, Err(open - ended));
        }
        if open > 1 {
            from = end_of(from, open - 1).map_or(to, |(end, _)| end + 1);
        }
        to = end.map_or(to, |(end, _)| end);
        let divides = self.tree.first(from, 0, |range| range.least_at_else);
        let divides = divides.filter(|&word| word < to);
        (
            divides.and_then(|word| self.words.get(word).copied()),
            end.map(|(_, mark)| mark).ok_or(1),
        )
    }

    /// The index of the token that starts the conditional which the token
    /// `index` divides or ends.
    pub fn start_of(&self, index: usize) -> Option<usize> {
        let word = self.word_at(index)?;
        let start = self.tree.last_open(word)?;
        let (divides, end) = self.marks_from(start + 1)?;
        let mark = self.words.get(start)?;
        (mark.verb_tail.is_none() && (divides == Some(word) || end == word)).then_some(mark.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        (0..marks.words.len())
            .map(|index| {
                let (divides, end) = marks.branches(index)?;
                assert_eq!(marks.start_of(end.index), Some(index));
                if let Some(divides) = divides {
                    assert_eq!(marks.start_of(divides.index), Some(index));
                }
                Some((divides.map(|mark| mark.index), end.index))
            })
            .collect()
    }

    /// The result of [`ConditionalMarks::branches_in`] from one conditional at a
    /// time.
    fn branches_one_by_one(
        marks: &ConditionalMarks,
        mut range: Range<usize>,
        mut open: usize,
    ) -> (Option<CondMark>, Result<CondMark, usize>) {
        while open > 1 {
            let Ok(end) = marks.branches_in(range.clone(), 1).1 else {
                return (None, Err(open));
            };
            range.start = end.index + 1;
            open -= 1;
        }
        marks.branches_in(range, 1)
    }

    #[test]
    fn new_conditionals_give_the_matches_of_a_stack() {
        let mut seed = 7u32;
        let mut next = |count: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % count
        };
        for size in 0..60 {
            let mut marks = ConditionalMarks::default();
            for index in 0..size {
                let mark = CondMark {
                    index,
                    verb_tail: None,
                };
                match next(6) {
                    0 => marks.push(mark, Role::Starts),
                    1 => marks.push(mark, Role::Divides),
                    2 | 3 => marks.push(mark, Role::Ends),
                    _ => marks.push_use(mark, ["a", "b", "c"][next(3) as usize], false, None),
                }
            }
            marks.finish();
            assert_eq!(found(&marks), expected(&marks.roles));
            for start in 0..size {
                let range = start..start + (size - start) / 2;
                for open in 1..4 {
                    assert_eq!(
                        marks.branches_in(range.clone(), open),
                        branches_one_by_one(&marks, range.clone(), open)
                    );
                }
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
