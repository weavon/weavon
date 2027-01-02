//! A place counts tokens from the end of the input, so it stays valid while
//! the parser consumes tokens. The end of the input is place 0, the input
//! token at `index` is `tokens.len() - index`, and the tokens of `pending`
//! have the places above `tokens.len()`.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;

use super::*;
use weavon_ast::slicing::SliceExt as _;

/// The error message that sends a list that is not valid to the next rule.
pub const NO_LIST: &str = "Expected list items";

/// The state of the rules that read a construct again after it failed. A failed
/// table or list is an unknown environment, and a box with a block is no inline.
#[derive(Default)]
pub struct DivRule {
    /// The tables, the lists and the groups of boxes that failed, by their
    /// [`Parser::source_position`], so that nested ones do not read their
    /// content once for each rule.
    pub failed: ByIndex<()>,
    /// The environment that the parser reads next has this rule.
    pub is_next: bool,
    /// The caller drops the text of a parse error, so an error does not copy
    /// its source line.
    pub drops_error_text: bool,
}

/// A jump over input tokens after a chosen branch.
#[derive(Clone, Copy, Debug)]
pub struct Skip {
    pub to: usize,
    /// The value of [`Parser::bumps`] when the conditional was read.
    pub bumps: usize,
}

/// The number of changes so far that a conditional can depend on.
#[derive(Clone, Copy)]
pub struct ConditionalState {
    flag_changes: usize,
    changed_words: usize,
}

/// Values by the index of an input token, in the order of the indexes.
pub struct ByIndex<T>(Vec<(usize, T)>);

impl<T> Default for ByIndex<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> ByIndex<T> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn count_before(&self, index: usize) -> usize {
        if self.0.last().is_none_or(|&(at, _)| at < index) {
            return self.0.len();
        }
        self.0.partition_point(|&(at, _)| at < index)
    }

    pub fn insert(&mut self, index: usize, value: T) {
        let at = self.count_before(index);
        match self.0.get_mut(at) {
            Some(entry) if entry.0 == index => entry.1 = value,
            _ => self.0.insert(at, (index, value)),
        }
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.last_to(index)
            .filter(|(at, _)| *at == index)
            .map(|(_, value)| value)
    }

    /// The last value at `index` or before.
    pub fn last_to(&self, index: usize) -> Option<&(usize, T)> {
        let last = self.count_before(index + 1).checked_sub(1)?;
        self.0.get(last)
    }

    /// Removes the values from `index` on.
    pub fn split_off(&mut self, index: usize) -> Vec<(usize, T)> {
        self.0.split_off(self.count_before(index))
    }
}

/// The jumps, by the index of the first token that each one passes over.
#[derive(Default)]
pub struct Skips {
    jumps: ByIndex<Skip>,
    /// An index, and the index of the first jump from there on.
    last_lookup: Cell<Option<(usize, usize)>>,
}

impl Skips {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.jumps.is_empty()
    }

    fn insert(&mut self, from: usize, skip: Skip) {
        self.last_lookup.set(None);
        self.jumps.insert(from, skip);
    }

    /// The index of the first jump from `index` on, or `usize::MAX`.
    #[inline]
    pub fn next_from(&self, index: usize) -> usize {
        match self.last_lookup.get() {
            Some((from, next)) if from <= index && index <= next => next,
            _ => self.find_next(index),
        }
    }

    #[inline(never)]
    fn find_next(&self, index: usize) -> usize {
        let next = self.jumps.0.get(self.jumps.count_before(index));
        let next = next.map_or(usize::MAX, |&(from, _)| from);
        self.last_lookup.set(Some((index, next)));
        next
    }

    /// Gives each index its new value after a change of the tokens.
    pub fn move_indexes(&mut self, moved: impl Fn(usize) -> usize) {
        for (from, skip) in std::mem::take(self).jumps.0 {
            let to = moved(skip.to);
            self.insert(moved(from), Skip { to, ..skip });
        }
    }
}

/// The first `]` and the first `}` outside `{}` from a place on. A `{` that
/// no `}` closes is plain text.
#[derive(Clone, Copy, Default)]
pub struct Closes {
    /// The number of tokens that [`Ahead`] gives from the place on.
    pub live: u32,
    pub bracket: Option<NonZeroU32>,
    pub brace: Option<NonZeroU32>,
}

impl Closes {
    fn new(tok: &Tok, place: usize, after: impl Fn(usize) -> Self) -> Self {
        let next = after(place);
        let at = NonZeroU32::new(place as u32);
        let closes = match tok.literal_kind() {
            Kind::Other(']') => Self {
                bracket: at,
                ..next
            },
            Kind::Close => Self { brace: at, ..next },
            Kind::Open => next.brace.map_or(next, |brace| after(brace.get() as usize)),
            _ => next,
        };
        Self {
            live: next.live + 1,
            ..closes
        }
    }
}

/// How a lookahead reads a conditional that the parser did not read yet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Conditionals {
    /// Only the chosen branch counts. Pandoc reads options this way.
    Evaluated,
    /// Each token counts. Pandoc reads the options of a macro and of a
    /// definition this way.
    Source,
}

#[derive(Default)]
struct ClosesTable {
    input: RefCell<Vec<Closes>>,
    pending: RefCell<Vec<Closes>>,
    first_flag: Cell<Option<usize>>,
    first_pending_word: Cell<Option<usize>>,
}

impl ClosesTable {
    fn len(&self) -> usize {
        self.input.borrow().len()
    }

    fn truncate_pending(&mut self, len: usize) {
        self.pending.get_mut().truncate(len);
        let first = self.first_pending_word.get();
        self.first_pending_word.set(first.filter(|&at| at < len));
    }

    fn truncate(&self, kept: usize) -> usize {
        self.pending.borrow_mut().clear();
        self.first_pending_word.set(None);
        let mut input = self.input.borrow_mut();
        let removed = input.len().saturating_sub(kept);
        input.truncate(kept);
        self.first_flag
            .set(self.first_flag.get().filter(|&first| first < kept));
        removed
    }
}

#[derive(Default)]
pub struct ClosesTables {
    evaluated: ClosesTable,
    source: ClosesTable,
}

impl ClosesTables {
    fn of(&self, conditionals: Conditionals) -> &ClosesTable {
        match conditionals {
            Conditionals::Evaluated => &self.evaluated,
            Conditionals::Source => &self.source,
        }
    }

    pub fn is_empty(&self, conditionals: Conditionals) -> bool {
        self.of(conditionals).input.borrow().is_empty()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn input_capacity(&self, conditionals: Conditionals) -> usize {
        self.of(conditionals).input.borrow().capacity()
    }

    /// Keeps the input places below `kept`, and removes the places of
    /// `pending`.
    pub fn truncate(&mut self, kept: usize) {
        self.evaluated.truncate(kept);
        self.source.truncate(kept);
    }

    #[inline]
    pub fn truncate_pending(&mut self, len: usize) {
        if !self.evaluated.pending.get_mut().is_empty() {
            self.evaluated.truncate_pending(len);
        }
        if !self.source.pending.get_mut().is_empty() {
            self.source.truncate_pending(len);
        }
    }

    /// True when a conditional word of `pending` is below the first `len` tokens
    /// of it. [`Parser::closes_at`] reads both branches of such a conditional.
    pub fn has_pending_word(&self, len: usize) -> bool {
        let first = self.evaluated.first_pending_word.get();
        first.is_some_and(|at| at < len)
    }

    /// Records that the evaluated closes of `place` depend on a flag.
    pub fn note_flag(&self, place: usize) {
        let first = &self.evaluated.first_flag;
        first.set(Some(first.get().map_or(place, |first| first.min(place))));
    }
}

/// The tokens from a place on, without macro expansion. Each one counts as
/// the work of a lookahead.
#[derive(Clone)]
pub struct Ahead<'p, 'a, 'c> {
    parser: &'p Parser<'a, 'c>,
    /// The place of the next token.
    pub place: usize,
}

impl<'p> Ahead<'p, '_, '_> {
    pub fn peek(&self) -> Option<&'p Tok> {
        self.parser.tok_at(self.place)
    }

    pub fn next_if(&mut self, test: impl FnOnce(&&'p Tok) -> bool) -> Option<&'p Tok> {
        if self.peek().is_some_and(|tok| test(&tok)) {
            return self.next();
        }
        None
    }
}

impl<'p> Iterator for Ahead<'p, '_, '_> {
    type Item = &'p Tok;

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn next(&mut self) -> Option<&'p Tok> {
        let tok = self.peek()?;
        if self.parser.count_scan() {
            self.place = 0;
            return None;
        }
        self.place = self.parser.place_after(self.place);
        Some(tok)
    }
}

impl<'a, 'c> Parser<'a, 'c> {
    /// The tokens from the next one on.
    pub fn ahead(&self) -> Ahead<'_, 'a, 'c> {
        Ahead {
            parser: self,
            place: self.next_place(),
        }
    }

    /// The tokens after the next `skip` tokens.
    pub fn ahead_from(&self, skip: usize) -> Ahead<'_, 'a, 'c> {
        let mut ahead = self.ahead();
        ahead.by_ref().take(skip).for_each(drop);
        ahead
    }

    pub fn skip_input(&mut self, from: usize, to: usize) {
        let bumps = self.bumps;
        self.skips.insert(from, Skip { to, bumps });
        self.mark_branch_end(to);
        self.forget_closes_before(from);
    }

    pub fn mark_branch_end(&mut self, next: usize) {
        if let Some(tok) = self.tokens.get_mut(next) {
            tok.follows_branch = true;
        }
    }

    /// Removes the conditionals that the parser read after [`Parser::bumps`]
    /// had the value `bumps`. The jump of an earlier conditional stays.
    pub fn forget_conditionals_since(&mut self, bumps: usize) {
        self.skips.last_lookup.set(None);
        for (from, skip) in self.skips.jumps.split_off(self.position) {
            if skip.bumps > bumps {
                self.failed_delimiters.clear();
                self.forget_closes_before(from);
            } else {
                self.skips.jumps.0.push((from, skip));
            }
        }
        self.branches.split_off(self.position + 1);
    }

    fn forget_closes_before(&mut self, index: usize) {
        let kept = self.tokens.len().saturating_sub(index);
        self.closes.truncate(kept);
    }

    pub fn conditional_state(&self) -> ConditionalState {
        ConditionalState {
            flag_changes: self.flag_changes,
            changed_words: self.changed_words.len(),
        }
    }

    pub fn define_flag(&mut self, name: Text, value: bool, global: bool) {
        if !self.flags.contains_key(&name) {
            self.changed_words.push(flag_word(&name));
        }
        self.flags.define(name, value, self.group_level, global);
        self.flag_changes += 1;
        self.forget_flag_closes();
    }

    pub fn restore_flags(&mut self, flags: Scoped<bool>, before: ConditionalState) {
        self.flags = flags;
        self.revert_conditionals(before);
    }

    pub fn revert_conditionals(&mut self, before: ConditionalState) {
        self.changed_words
            .extend_from_within(before.changed_words..);
        self.forget_flags_since(before);
    }

    pub fn forget_flags_since(&mut self, before: ConditionalState) {
        if self.flag_changes != before.flag_changes {
            self.forget_flag_closes();
        }
    }

    #[inline]
    pub fn read_changed_words(&self) {
        if let Some(marks) = self.conditionals.get()
            && marks.borrow().changes_read != self.changed_words.len()
        {
            (self.cold.read_changed_words)(self);
        }
    }

    /// Removes the closes that depend on the input tokens up to `last`, unless
    /// this work is over its budget.
    pub fn forget_evaluated_closes(&self, last: usize) {
        let kept = self.tokens.len().saturating_sub(last);
        let removed = self.closes.evaluated.len().saturating_sub(kept);
        if self.may_do_flag_work(removed) {
            self.closes.evaluated.truncate(kept);
        }
    }

    pub fn may_do_flag_work(&self, work: usize) -> bool {
        let tokens = self.input_tokens + self.expanded;
        let done = self.flag_work.get() + work;
        if done > FLAG_WORK_PER_TOKEN * tokens + BASE_RESCANS {
            return false;
        }
        self.flag_work.set(done);
        true
    }

    fn forget_flag_closes(&mut self) {
        if let Some(first) = self.closes.evaluated.first_flag.get() {
            let removed = self.closes.evaluated.truncate(first);
            self.rescans.set(self.rescans.get() + removed);
        }
    }

    /// The position after the jumps that start at `position`.
    #[inline]
    pub fn live_position(&self, mut position: usize) -> usize {
        while self.skips.next_from(position) == position
            && let Some(skip) = self.skips.jumps.get(position)
        {
            position = skip.to;
        }
        position
    }

    /// The `\else` and the `\fi` of the conditional that starts at the token
    /// `index`.
    pub fn branches_of(
        &self,
        marks: &ConditionalMarks,
        index: usize,
    ) -> Option<(Option<CondMark>, CondMark)> {
        if !marks.starts_at(index) {
            return None;
        }
        self.branches_after(marks, index + 1, 1)
    }

    pub fn branches_after(
        &self,
        marks: &ConditionalMarks,
        mut at: usize,
        mut open: usize,
    ) -> Option<(Option<CondMark>, CondMark)> {
        let mut divides = None;
        while at < self.tokens.len() {
            if let Some((_, skip)) = self.skips.jumps.last_to(at)
                && skip.to > at
            {
                at = skip.to;
                continue;
            }
            let jump = self.skips.next_from(at);
            let (else_mark, end) = marks.branches_in(at..jump, open);
            divides = divides.or(else_mark);
            match end {
                BranchEnd::Found(end) => return Some((divides, end)),
                BranchEnd::StillOpen(left) => (at, open) = (jump, left),
            }
        }
        None
    }

    pub fn next_place(&self) -> usize {
        match self.pending.len() {
            0 => self.input_place(self.raw_position()),
            pending => self.tokens.len() + pending,
        }
    }

    fn input_place(&self, index: usize) -> usize {
        self.tokens.len().saturating_sub(index)
    }

    pub fn tok_at(&self, place: usize) -> Option<&Tok> {
        match place.checked_sub(self.tokens.len()) {
            Some(above @ 1..) => self.pending.get(above - 1),
            _ => self.tokens.get(self.tokens.len() - place),
        }
    }

    pub fn place_after(&self, place: usize) -> usize {
        let inputs = self.tokens.len();
        match place.checked_sub(inputs) {
            Some(1) => self.input_place(self.raw_position()),
            Some(2..) => place - 1,
            _ => self.input_place(self.live_position(inputs - place + 1)),
        }
    }

    pub fn group_close(&self, open: usize) -> Option<usize> {
        let closes = self.closes_at(self.place_after(open), Conditionals::Evaluated);
        closes.brace.map(|place| place.get() as usize)
    }

    /// Moves to the token after `last`. It does not count or record the tokens
    /// that it passes.
    pub fn pass_over(&mut self, last: usize) {
        let after = self.place_after(last);
        let inputs = self.tokens.len();
        let pending = after.saturating_sub(inputs);
        self.pending.truncate(pending);
        self.truncate_pending_tables(pending);
        while self
            .pending_origins
            .pop_if(|(floor, _)| pending <= *floor)
            .is_some()
        {}
        if last <= inputs {
            self.position = inputs - after;
        }
    }

    /// The closes from `place` on, from a table that grows from the end of
    /// the input as far as the lookups need it.
    pub fn closes_at(&self, place: usize, conditionals: Conditionals) -> Closes {
        if conditionals == Conditionals::Evaluated {
            self.read_changed_words();
        }
        let table = self.closes.of(conditionals);
        let inputs = self.tokens.len();
        let first_input = self.input_place(self.raw_position());
        let mut input = table.input.borrow_mut();
        let wanted = if place > inputs { first_input } else { place };
        let needed = wanted + 1;
        if input.capacity() < needed {
            if self.late.get() || wanted >= DEADLINE_STEPS && self.is_late() {
                return Closes::default();
            }
            let target = if wanted >= DEADLINE_STEPS {
                inputs + 1
            } else {
                needed
            };
            let additional = target - input.len();
            input.reserve_exact(additional);
        }
        while input.len() <= wanted {
            if self.skips.is_empty() {
                if input.is_empty() {
                    if self.count_scan() {
                        return Closes::default();
                    }
                    input.push(Closes::default());
                    continue;
                }
                let start = input.len();
                let stop = needed.min(start + DEADLINE_STEPS);
                let mut prev = input.copy_at(start - 1);
                let mut at = start;
                let mut hit_cond = false;
                let tokens = &self.tokens;
                while at < stop {
                    let tok = tokens.copy_at(inputs - at);
                    if conditionals == Conditionals::Evaluated
                        && tok.tag() == KindTag::Word
                        && self.conditional_word(&tok).is_some()
                    {
                        hit_cond = true;
                        break;
                    }
                    let next = match tok.literal_tag() {
                        KindTag::Other if tok.raw_payload() == u32::from(b']') => Closes {
                            live: prev.live + 1,
                            bracket: NonZeroU32::new(at as u32),
                            brace: prev.brace,
                        },
                        KindTag::Close => Closes {
                            live: prev.live + 1,
                            bracket: prev.bracket,
                            brace: NonZeroU32::new(at as u32),
                        },
                        KindTag::Open => {
                            let after = prev
                                .brace
                                .map_or(prev, |brace| input.copy_at(brace.get() as usize - 1));
                            Closes {
                                live: prev.live + 1,
                                ..after
                            }
                        }
                        _ => Closes {
                            live: prev.live + 1,
                            ..prev
                        },
                    };
                    prev = next;
                    input.push(next);
                    at += 1;
                }
                let done = at - start;
                if done > 0 {
                    let prev_scanned = self.scanned.get();
                    let now_scanned = prev_scanned + done;
                    self.scanned.set(now_scanned);
                    if (prev_scanned + 1) / DEADLINE_STEPS != (now_scanned + 1) / DEADLINE_STEPS
                        && self.is_late()
                    {
                        return Closes::default();
                    }
                }
                if !hit_cond {
                    continue;
                }
            }
            let at = input.len();
            if self.count_scan() {
                return Closes::default();
            }
            let index = inputs - at;
            let mut next = None;
            if conditionals == Conditionals::Evaluated
                && let Some(tok) = self.tokens.get(index)
                && self.conditional_word(tok).is_some()
                && self.skips.jumps.get(index).is_none()
            {
                // The evaluation can borrow this table.
                drop(input);
                next = (self.cold.after_conditional_word)(self, index);
                if self.late.get() || (at & 255 == 255 && self.is_late()) {
                    return Closes::default();
                }
                input = table.input.borrow_mut();
            }
            let closes = match (self.skips.jumps.get(index), self.tokens.get(index), next) {
                (Some(skip), ..) => input.copy_at(inputs - skip.to),
                (None, Some(_), Some(next)) => Closes {
                    live: input.copy_at(at - 1).live + 1,
                    ..input.copy_at(inputs - next)
                },
                (None, Some(tok), None) => Closes::new(tok, at, |place| input.copy_at(place - 1)),
                (None, None, _) => Closes::default(),
            };
            input.push(closes);
        }
        if place <= inputs {
            return input.copy_at(place);
        }
        let mut pending = table.pending.borrow_mut();
        let needed_pending = place - inputs;
        if pending.capacity() < needed_pending {
            if self.late.get() || needed_pending >= DEADLINE_STEPS && self.is_late() {
                return Closes::default();
            }
            let additional = needed_pending - pending.len();
            pending.reserve_exact(additional);
        }
        for index in pending.len()..needed_pending {
            if self.count_scan() {
                return Closes::default();
            }
            let at = inputs + index + 1;
            let tok = self.pending.at(index);
            if table.first_pending_word.get().is_none() && self.conditional_word(tok).is_some() {
                table.first_pending_word.set(Some(index));
            }
            let closes = Closes::new(tok, at, |place| match place.checked_sub(inputs + 1) {
                Some(0) => input.copy_at(first_input),
                Some(above) => pending.copy_at(above - 1),
                None => input.copy_at(place - 1),
            });
            pending.push(closes);
        }
        pending.copy_at(place - inputs - 1)
    }

    /// The index of the token that Pandoc reads after `tok`, a word of a
    /// conditional at `index` of the input. `None` for each other token and for
    /// a conditional that Pandoc does not evaluate. `None` also when a `\verb`
    /// token divides or ends the conditional, or when [`Parser::may_rescan`]
    /// stops the evaluation.
    pub fn after_conditional_word(&self, index: usize, tok: &Tok) -> Option<usize> {
        self.conditional_word(tok)?;
        (self.cold.after_conditional_word)(self, index)
    }
}
