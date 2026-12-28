//! Finds the deleted parts that are at a new place.

use std::collections::HashMap;

use weavon_ast::slicing::SliceExt as _;
use weavon_scene::Role;

use super::text::{Ranges, Words};
use super::tree::{Differ, Part, Side as Tree};
use super::{Change, ChangeType, Unit};
use crate::address::Address;
use crate::compare::mix;
use crate::similar::{How, Positional, Side, Units, pair_gap};

const MOVE_PERCENT: u32 = 60;
const MOVE_WORDS: usize = 3;
const ROW_WORDS: usize = 2;
const TEXT_WORDS: usize = 4;
const TEXT_CHARS: u32 = 12;

/// A changed range of a leaf, and the record that shows it.
pub(super) struct TextHunk {
    pub(super) record: usize,
    pub(super) old: u32,
    pub(super) new: u32,
    pub(super) ranges: Ranges,
}

/// The parts with no partner, with the index of the record of each part.
#[derive(Default)]
pub(super) struct Leftovers {
    pub(super) deleted: Vec<(usize, Part)>,
    pub(super) inserted: Vec<(usize, Part)>,
    /// The records of one deleted part that one inserted part follows.
    pub(super) swaps: Vec<usize>,
    pub(super) texts: Vec<TextHunk>,
}

#[derive(Default)]
struct Rewrites {
    /// The records that take the place of a record.
    instead: HashMap<usize, Vec<Change>>,
    /// The records that follow a record.
    after: HashMap<usize, Vec<Change>>,
}

fn same_sort(a: Unit, b: Unit) -> bool {
    let block = |unit| matches!(unit, Unit::Block | Unit::Heading);
    a == b || block(a) && block(b)
}

impl Differ<'_, '_, '_, '_> {
    pub(super) fn find_moves(mut self) -> Vec<Change> {
        let left = std::mem::take(&mut self.left);
        let mut rewrites = Rewrites::default();
        let mut next_id = 1;
        for sort in [Unit::Block, Unit::Item, Unit::Row, Unit::Column] {
            let of = |parts: &[(usize, Part)]| -> Vec<(usize, Part)> {
                let same = parts.iter().filter(|(_, part)| same_sort(part.unit, sort));
                same.cloned().collect()
            };
            let least = match sort {
                Unit::Row | Unit::Column => ROW_WORDS,
                _ => MOVE_WORDS,
            };
            let (deleted, inserted) = (of(&left.deleted), of(&left.inserted));
            self.move_parts(&deleted, &inserted, least, &mut next_id, &mut rewrites);
        }
        self.move_texts(&left.texts, &mut next_id, &mut rewrites);

        let mut out = Vec::with_capacity(self.out.len());
        let mut records = std::mem::take(&mut self.out)
            .into_iter()
            .enumerate()
            .peekable();
        while let Some((index, mut change)) = records.next() {
            let swapped = left.swaps.binary_search(&index).is_ok() && change.move_id.is_none();
            if swapped && let Some((_, new)) = records.next_if(|(_, new)| new.move_id.is_none()) {
                change.change_type = ChangeType::Replace;
                change.unit = new.unit;
                change.address_b = new.address_b;
                change.new_text = new.new_text;
            }
            match rewrites.instead.remove(&index) {
                Some(pieces) => out.extend(pieces),
                None => out.push(change),
            }
            out.extend(rewrites.after.remove(&index).unwrap_or_default());
        }
        out
    }

    fn move_parts(
        &mut self,
        deleted: &[(usize, Part)],
        inserted: &[(usize, Part)],
        least_words: usize,
        next_id: &mut u32,
        rewrites: &mut Rewrites,
    ) {
        let (old, new) = (self.a, self.b);
        let pairs = {
            let keys = |parts: &[(usize, Part)]| -> Vec<u64> {
                parts.iter().map(|(_, part)| part.key).collect()
            };
            let roles = |parts: &[(usize, Part)]| -> Vec<Role> {
                let role = |part: &Part| match part.role {
                    Role::Heading { .. } => Role::Body,
                    role => role,
                };
                parts.iter().map(|(_, part)| role(part)).collect()
            };
            let (src_keys, tree_keys) = (keys(deleted), keys(inserted));
            let (src_roles, tree_roles) = (roles(deleted), roles(inserted));
            let all = |len: usize| (0..len as u32).collect::<Vec<_>>();
            let mut pairs = pair_gap(
                &Units {
                    keys: &src_keys,
                    roles: &src_roles,
                },
                &Units {
                    keys: &tree_keys,
                    roles: &tree_roles,
                },
                &all(deleted.len()),
                &all(inserted.len()),
                Positional::None,
                &mut |side, index, budget| match side {
                    Side::Source => deleted.at(index as usize).1.bag(old, budget).clone(),
                    Side::Tree => inserted.at(index as usize).1.bag(new, budget).clone(),
                },
                &self.rarity,
                self.budget,
            );
            let mut best: HashMap<u32, (u32, u32)> = HashMap::new();
            pairs.retain(|&(s, t, how)| {
                let a = deleted.at(s as usize).1.bag(old, self.budget);
                let b = inserted.at(t as usize).1.bag(new, self.budget);
                if a.tokens().len() < least_words {
                    return false;
                }
                let percent = if how == How::Edited {
                    self.rarity.percent(a, b, self.budget)
                } else {
                    101
                };
                let known = best.entry(s).or_insert((0, t));
                if percent >= MOVE_PERCENT && percent > known.0 {
                    *known = (percent, t);
                }
                percent >= MOVE_PERCENT
            });
            pairs.retain(|(s, t, _)| best.get(s).is_some_and(|(_, best)| best == t));
            pairs.sort_unstable_by_key(|&(s, t, _)| (t, s));
            pairs
        };
        let mut last: Option<(usize, usize, u32)> = None;
        for (s, t, how) in pairs {
            let ((from, a), (to, b)) = (deleted.at(s as usize), inserted.at(t as usize));
            if how == How::Edited {
                let edits = self.edits(a, b);
                let rewritten = |change: &Change| {
                    matches!(change.unit, Unit::Block | Unit::Heading)
                        && change.change_type == ChangeType::Replace
                };
                if edits.iter().any(rewritten) {
                    continue;
                }
                rewrites.after.insert(*to, edits);
            }
            let id = match last {
                Some((before, until, id)) if (before + 1, until + 1) == (*from, *to) => id,
                _ => {
                    *next_id += 1;
                    *next_id - 1
                }
            };
            last = Some((*from, *to, id));
            for (record, change_type) in [(from, ChangeType::MoveFrom), (to, ChangeType::MoveTo)] {
                let change = self.out.at_mut(*record);
                change.change_type = change_type;
                change.address_a = Some(a.address.clone());
                change.address_b = Some(b.address.clone());
                change.move_id = Some(id);
            }
        }
    }

    fn edits(&mut self, a: &Part, b: &Part) -> Vec<Change> {
        let records = std::mem::take(&mut self.out);
        match a.unit {
            Unit::Row | Unit::Column => {
                let change = Change {
                    address_a: Some(a.address.clone()),
                    address_b: Some(b.address.clone()),
                    old_text: Some(self.a.text(&a.members)),
                    new_text: Some(self.b.text(&b.members)),
                    ..Change::new(ChangeType::Replace, a.unit)
                };
                self.out.push(change);
            }
            Unit::Item => self.blocks(&a.members, &b.members),
            _ => {
                if let (&[a], &[b]) = (a.members.as_slice(), b.members.as_slice()) {
                    self.pair(a, b);
                }
            }
        }
        self.left = Leftovers::default();
        std::mem::replace(&mut self.out, records)
    }

    /// Finds runs of words that a leaf lost and a leaf got.
    fn move_texts(&mut self, hunks: &[TextHunk], next_id: &mut u32, rewrites: &mut Rewrites) {
        let mut old = Strip::default();
        let mut new = Strip::default();
        for (index, hunk) in hunks.iter().enumerate() {
            old.add(self.a, hunk.old, index, &hunk.ranges.a);
            new.add(self.b, hunk.new, index, &hunk.ranges.b);
        }
        self.budget.spend(old.words.len() + new.words.len());
        let mut grams: HashMap<u64, usize> = HashMap::new();
        for at in 0..old.words.len() {
            if let Some(gram) = old.gram(at) {
                grams.entry(gram).or_insert(at);
            }
        }
        let mut used = vec![false; old.words.len()];
        let mut moved: Vec<Moved> = Vec::new();
        let mut at = 0;
        while at < new.words.len() {
            let start = new.gram(at).and_then(|gram| grams.get(&gram).copied());
            let len = start.map_or(0, |from| {
                (0..)
                    .take_while(|&k| {
                        let (Some(a), Some(b)) = (old.words.get(from + k), new.words.get(at + k))
                        else {
                            return false;
                        };
                        !used.at(from + k)
                            && a.key == b.key
                            && a.hunk == old.words.at(from).hunk
                            && b.hunk == new.words.at(at).hunk
                    })
                    .count()
            });
            let chars: u32 = new
                .words
                .at(at..at + len)
                .iter()
                .map(|word| word.chars)
                .sum();
            match start {
                Some(from) if len >= TEXT_WORDS && chars >= TEXT_CHARS => {
                    used.at_mut(from..from + len).fill(true);
                    moved.push(Moved {
                        id: *next_id,
                        old: old.range(from, len),
                        new: new.range(at, len),
                    });
                    *next_id += 1;
                    at += len;
                }
                _ => at += 1,
            }
        }
        let mut touched: HashMap<usize, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (index, moved) in moved.iter().enumerate() {
            touched.entry(moved.old.0).or_default().0.push(index);
            touched.entry(moved.new.0).or_default().1.push(index);
        }
        let mut leaves = Leaves::default();
        for (index, hunk) in hunks.iter().enumerate() {
            let Some((from, to)) = touched.get_mut(&index) else {
                continue;
            };
            from.sort_unstable_by_key(|&index| moved.at(index).old.1.start);
            let mut pieces = Vec::new();
            let mut place = |own: &std::ops::Range<usize>, moves: &[usize], is_old: bool| {
                let tree = if is_old { self.a } else { self.b };
                let leaf = if is_old { hunk.old } else { hunk.new };
                let mut at = own.start;
                for &index in moves {
                    let moved = moved.at(index);
                    let range = if is_old { &moved.old.1 } else { &moved.new.1 };
                    pieces.extend(leaves.piece(tree, leaf, is_old, at..range.start));
                    let (old_hunk, new_hunk) = (hunks.at(moved.old.0), hunks.at(moved.new.0));
                    let mut change = Change::new(
                        if is_old {
                            ChangeType::MoveFrom
                        } else {
                            ChangeType::MoveTo
                        },
                        Unit::Text,
                    );
                    change.address_a = leaves.address(self.a, old_hunk.old, true, &moved.old.1);
                    change.address_b = leaves.address(self.b, new_hunk.new, false, &moved.new.1);
                    let text = Some(leaves.words(tree, leaf, is_old).text(range.clone()));
                    if is_old {
                        change.old_text = text;
                    } else {
                        change.new_text = text;
                    }
                    change.move_id = Some(moved.id);
                    pieces.push(change);
                    at = range.end;
                }
                pieces.extend(leaves.piece(tree, leaf, is_old, at..own.end));
            };
            place(&hunk.ranges.a, from, true);
            place(&hunk.ranges.b, to, false);
            rewrites.instead.insert(hunk.record, pieces);
        }
    }
}

struct Moved {
    id: u32,
    /// The hunk and the tokens of the old leaf.
    old: (usize, std::ops::Range<usize>),
    /// The hunk and the tokens of the new leaf.
    new: (usize, std::ops::Range<usize>),
}

struct Word {
    key: u64,
    hunk: usize,
    token: usize,
    chars: u32,
}

/// The words of all hunks of one side.
#[derive(Default)]
struct Strip {
    words: Vec<Word>,
    leaf: Option<(u32, Words)>,
}

impl Strip {
    fn add(&mut self, tree: &Tree<'_>, leaf: u32, hunk: usize, range: &std::ops::Range<usize>) {
        if self.leaf.as_ref().is_none_or(|(known, _)| *known != leaf) {
            self.leaf = Some((leaf, Words::of(tree.node(leaf))));
        }
        let Some((_, words)) = &self.leaf else {
            return;
        };
        let tokens = range.clone().filter(|&token| words.is_word(token));
        self.words.extend(tokens.map(|token| {
            let span = words.span(&(token..token + 1));
            Word {
                key: words.keys.copy_at(token),
                hunk,
                token,
                chars: span.end - span.start,
            }
        }));
    }

    fn gram(&self, at: usize) -> Option<u64> {
        let gram = self.words.get(at..at + TEXT_WORDS)?;
        let first = gram.first()?.hunk;
        let whole = gram.iter().all(|word| word.hunk == first);
        whole.then(|| gram.iter().fold(0, |hash, word| mix(hash ^ word.key)))
    }

    fn range(&self, at: usize, len: usize) -> (usize, std::ops::Range<usize>) {
        let (first, last) = (self.words.at(at), self.words.at(at + len - 1));
        (first.hunk, first.token..last.token + 1)
    }
}

/// The words of the leaves that hold a move.
#[derive(Default)]
struct Leaves {
    old: HashMap<u32, Words>,
    new: HashMap<u32, Words>,
}

impl Leaves {
    fn words(&mut self, tree: &Tree<'_>, leaf: u32, is_old: bool) -> &Words {
        let known = if is_old { &mut self.old } else { &mut self.new };
        known
            .entry(leaf)
            .or_insert_with(|| Words::of(tree.node(leaf)))
    }

    fn address(
        &mut self,
        tree: &Tree<'_>,
        leaf: u32,
        is_old: bool,
        range: &std::ops::Range<usize>,
    ) -> Option<Address> {
        let span = self.words(tree, leaf, is_old).span(range);
        Some(tree.address(leaf).with_span(span))
    }

    /// A deletion or an insertion of the words around a move.
    fn piece(
        &mut self,
        tree: &Tree<'_>,
        leaf: u32,
        is_old: bool,
        range: std::ops::Range<usize>,
    ) -> Option<Change> {
        if range.is_empty() {
            return None;
        }
        let address = self.address(tree, leaf, is_old, &range);
        let text = Some(self.words(tree, leaf, is_old).text(range));
        Some(if is_old {
            Change {
                address_a: address,
                old_text: text,
                ..Change::new(ChangeType::Delete, Unit::Text)
            }
        } else {
            Change {
                address_b: address,
                new_text: text,
                ..Change::new(ChangeType::Insert, Unit::Text)
            }
        })
    }
}
