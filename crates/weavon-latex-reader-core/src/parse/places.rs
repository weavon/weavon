//! A place counts tokens from the end of the input, so it stays valid while
//! the parser consumes tokens. The end of the input is place 0, the input
//! token at `index` is `tokens.len() - index`, and the tokens of `pending`
//! have the places above `tokens.len()`.

use std::cell::Cell;
use std::num::NonZeroU32;

use super::*;
use weavon_ast::slicing::SliceExt as _;

/// A jump over input tokens after a chosen branch.
#[derive(Clone, Copy, Debug)]
pub struct Skip {
    pub to: usize,
    /// The value of [`Parser::bumps`] when the conditional was read.
    pub bumps: usize,
}

/// The jumps, by the index of the first token that each one passes over.
#[derive(Default)]
pub struct Skips {
    jumps: BTreeMap<usize, Skip>,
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

    fn remove(&mut self, from: usize) {
        self.last_lookup.set(None);
        self.jumps.remove(&from);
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
        let next = self.jumps.range(index..).next();
        let next = next.map_or(usize::MAX, |(&from, _)| from);
        self.last_lookup.set(Some((index, next)));
        next
    }

    /// Gives each index its new value after a change of the tokens.
    pub fn move_indexes(&mut self, moved: impl Fn(usize) -> usize) {
        for (from, skip) in std::mem::take(self).jumps {
            let to = moved(skip.to);
            self.insert(moved(from), Skip { to, ..skip });
        }
    }
}

/// The first `]` and the first `}` outside `{}` from a place on. A `{` that
/// no `}` closes is plain text.
#[derive(Clone, Copy, Default)]
pub struct Closes {
    /// The number of tokens from the place to the end, without the tokens
    /// of a skipped branch.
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

impl<'a, 'c> Parser<'a, 'c> {
    pub fn skip_input(&mut self, from: usize, to: usize) {
        let bumps = self.bumps;
        self.skips.insert(from, Skip { to, bumps });
        self.forget_closes_before(from);
    }

    /// Removes the conditionals that the parser read after [`Parser::bumps`]
    /// had the value `bumps`. The jump of an earlier conditional stays.
    pub fn forget_conditionals_since(&mut self, bumps: usize) {
        let later: Vec<usize> = self
            .skips
            .jumps
            .range(self.position..)
            .filter_map(|(&from, skip)| (skip.bumps > bumps).then_some(from))
            .collect();
        if !later.is_empty() {
            self.failed_delimiters.clear();
        }
        for from in later {
            self.skips.remove(from);
            self.forget_closes_before(from);
        }
        self.branches.split_off(&(self.position + 1));
    }

    fn forget_closes_before(&mut self, index: usize) {
        let kept = self.tokens.len().saturating_sub(index);
        self.input_closes.get_mut().truncate(kept);
        self.pending_closes.get_mut().clear();
    }

    /// The position after the jumps that start at `position`.
    #[inline]
    pub fn live_position(&self, mut position: usize) -> usize {
        while self.skips.next_from(position) == position
            && let Some(skip) = self.skips.jumps.get(&position)
        {
            position = skip.to;
        }
        position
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

    /// The place of `tok`, which must be a reference into `tokens` or
    /// `pending`, because its address gives the place.
    pub fn place_of(&self, tok: &Tok) -> Option<usize> {
        let index_in = |tokens: &[Tok]| {
            let bytes = std::ptr::from_ref(tok)
                .addr()
                .checked_sub(tokens.as_ptr().addr())?;
            Some(bytes / size_of::<Tok>()).filter(|&index| index < tokens.len())
        };
        let inputs = self.tokens.len();
        index_in(&self.pending)
            .map(|index| inputs + index + 1)
            .or_else(|| index_in(&self.tokens).map(|index| inputs - index))
    }

    pub fn group_close(&self, open: usize) -> Option<usize> {
        let closes = self.closes_at(self.place_after(open));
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
    pub fn closes_at(&self, place: usize) -> Closes {
        let inputs = self.tokens.len();
        let first_input = self.input_place(self.raw_position());
        let mut input = self.input_closes.borrow_mut();
        let wanted = if place > inputs { first_input } else { place };
        for at in input.len()..=wanted {
            self.scanned.set(self.scanned.get() + 1);
            let index = inputs - at;
            let closes = match (self.skips.jumps.get(&index), self.tokens.get(index)) {
                (Some(skip), _) => input.copy_at(inputs - skip.to),
                (None, Some(tok)) => Closes::new(tok, at, |place| input.copy_at(place - 1)),
                (None, None) => Closes::default(),
            };
            input.push(closes);
        }
        if place <= inputs {
            return input.copy_at(place);
        }
        let mut pending = self.pending_closes.borrow_mut();
        for index in pending.len()..place - inputs {
            self.scanned.set(self.scanned.get() + 1);
            let at = inputs + index + 1;
            let closes = Closes::new(self.pending.at(index), at, |place| {
                match place.checked_sub(inputs + 1) {
                    Some(0) => input.copy_at(first_input),
                    Some(above) => pending.copy_at(above - 1),
                    None => input.copy_at(place - 1),
                }
            });
            pending.push(closes);
        }
        pending.copy_at(place - inputs - 1)
    }
}
