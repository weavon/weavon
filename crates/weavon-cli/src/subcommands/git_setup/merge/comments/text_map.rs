//! The places of a text in a changed copy of the text.

use crate::lists::{CollectVec as _, PushAll as _};
use std::ops::{Range, RangeInclusive};

use weavon::ast::align::{Edit, SpacelessTokens};

use super::super::shortest_edits;
use super::{Marker, SEARCH};

pub(super) fn tokens(text: &str) -> Vec<&str> {
    let is_other = |c: char| !c.is_alphanumeric();
    let mut tokens = Vec::new();
    for run in text.split_inclusive(is_other) {
        let word = run.trim_end_matches(is_other);
        tokens.push_all(SpacelessTokens::new(word));
        tokens.extend(run.strip_prefix(word).filter(|other| !other.is_empty()));
    }
    tokens
}

#[derive(Clone, Copy)]
pub(super) struct Part {
    pub(super) len: usize,
    pub(super) is_word: bool,
}

struct Kept {
    old: usize,
    new: usize,
    len: usize,
    has_word: bool,
}

pub(super) struct TextMap {
    new_len: usize,
    kept: Vec<Kept>,
}

impl TextMap {
    pub(super) fn new<T: PartialEq>(
        old: &[T],
        new: &[T],
        part: impl Fn(&T) -> Part,
    ) -> Option<Self> {
        let same = |x: usize, y: usize| old.get(x) == new.get(y);
        let parts = [old, new].map(|items| items.iter().map(&part).collect_vec());
        Self::of_parts(parts, &same)
    }

    #[cold]
    #[inline(never)]
    fn of_parts([old, new]: [Vec<Part>; 2], same: &dyn Fn(usize, usize) -> bool) -> Option<Self> {
        let edits = shortest_edits(old.len(), new.len(), SEARCH, same)?;
        let [mut old_parts, mut new_parts] = [old, new].map(Vec::into_iter);
        let (mut old_len, mut new_len) = (0, 0);
        let mut kept: Vec<Kept> = Vec::new();
        let [mut old_non_words, mut new_non_words] = [Vec::new(), Vec::new()];
        for edit in edits {
            let old_part = (edit != Edit::New).then(|| old_parts.next()).flatten();
            let new_part = (edit != Edit::Old).then(|| new_parts.next()).flatten();
            if let (Some(part), Some(_)) = (old_part, new_part) {
                match kept.last_mut() {
                    Some(last)
                        if (last.old + last.len, last.new + last.len) == (old_len, new_len) =>
                    {
                        last.len += part.len;
                        last.has_word |= part.is_word;
                    }
                    _ => kept.push(Kept {
                        old: old_len,
                        new: new_len,
                        len: part.len,
                        has_word: part.is_word,
                    }),
                }
            }
            for (part, len, non_words) in [
                (old_part, &mut old_len, &mut old_non_words),
                (new_part, &mut new_len, &mut new_non_words),
            ] {
                non_words.push_all(part.filter(|part| !part.is_word).map(|_| *len));
                *len += part.map_or(0, |part| part.len);
            }
        }
        let kept =
            without_loose_non_words(kept, [&old_non_words, &new_non_words], [old_len, new_len]);
        Some(Self { new_len, kept })
    }

    fn kept_around(&self, old: usize) -> [Option<&Kept>; 2] {
        let before = self.kept.partition_point(|kept| kept.old < old);
        let after = self.kept.partition_point(|kept| kept.old + kept.len <= old);
        let before = before.checked_sub(1).and_then(|at| self.kept.get(at));
        [before, self.kept.get(after)]
    }

    pub(super) fn possible_places(&self, old: usize) -> RangeInclusive<usize> {
        let [before, after] = self.kept_around(old);
        let first = before.map_or(0, |kept| kept.new + (old - kept.old).min(kept.len));
        let last = after.map_or(self.new_len, |kept| kept.new + old.saturating_sub(kept.old));
        first..=last
    }

    /// A comment stays on its words that are in the new text, and covers the
    /// text that takes the place of the other words.
    pub(super) fn place(&self, kind: Marker, old: usize) -> usize {
        let [before, after] = self.kept_around(old);
        let is_kept = match kind {
            Marker::Start => after.is_some_and(|kept| kept.old <= old),
            Marker::End => before.is_some_and(|kept| old <= kept.old + kept.len),
        };
        let places = self.possible_places(old);
        match (kind, is_kept) {
            (Marker::Start, true) | (Marker::End, false) => *places.end(),
            (Marker::Start, false) | (Marker::End, true) => *places.start(),
        }
    }
}

/// Between two kept words, a space is the same space only when each text has
/// the same spaces and the same punctuation there.
#[cold]
#[inline(never)]
fn without_loose_non_words(
    kept: Vec<Kept>,
    non_words: [&[usize]; 2],
    lens: [usize; 2],
) -> Vec<Kept> {
    let count = |non_words: &[usize], places: Range<usize>| {
        let before = |place| non_words.partition_point(|at| *at < place);
        before(places.end) - before(places.start)
    };
    let [old_non_words, new_non_words] = non_words;
    let [old, new] = lens;
    let last = Kept {
        old,
        new,
        len: 0,
        has_word: true,
    };
    let mut words = Vec::new();
    let mut loose = Vec::new();
    let mut end = (0, 0);
    for kept in kept.into_iter().chain([last]) {
        if !kept.has_word {
            loose.push(kept);
            continue;
        }
        let in_loose = |loose: &Kept| count(old_non_words, loose.old..loose.old + loose.len);
        let same: usize = loose.iter().map(in_loose).sum();
        let old_and_new = [
            count(old_non_words, end.0..kept.old),
            count(new_non_words, end.1..kept.new),
        ];
        if old_and_new == [same; 2] {
            words.append(&mut loose);
        }
        loose.clear();
        end = (kept.old + kept.len, kept.new + kept.len);
        words.push(kept);
    }
    words
}
