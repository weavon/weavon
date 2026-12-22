//! Places in the rest of the input, the jumps over the branches that a
//! conditional does not choose, and the `]` and `}` that come next.
//!
//! A place counts tokens from the end of the input, so it stays valid while
//! the parser consumes tokens. The end of the input is place 0, the input
//! token at `index` is `tokens.len() - index`, and the tokens of `pending`
//! have the places above the first input token.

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
    /// Passes over the input tokens from `from` up to `to`.
    pub fn skip_input(&mut self, from: usize, to: usize) {
        let bumps = self.bumps;
        self.skips.insert(from, Skip { to, bumps });
        self.forget_closes_before(from);
    }

    /// Removes the jumps and the branches of the conditionals after the next
    /// token that the parser read after it consumed `bumps` tokens.
    pub fn forget_conditionals_since(&mut self, bumps: usize) {
        let later: Vec<usize> = self
            .skips
            .range(self.position..)
            .filter_map(|(&from, skip)| (skip.bumps > bumps).then_some(from))
            .collect();
        if !later.is_empty() {
            self.failed_delimiters.clear();
        }
        for from in later {
            self.skips.remove(&from);
            self.forget_closes_before(from);
        }
        self.branches.split_off(&(self.position + 1));
    }

    fn forget_closes_before(&mut self, index: usize) {
        let kept = self.tokens.len().saturating_sub(index);
        self.input_closes.get_mut().truncate(kept);
        self.pending_closes.get_mut().clear();
    }

    /// The position of the input token at `position` after the jumps.
    #[inline]
    pub fn live_position(&self, mut position: usize) -> usize {
        while let Some(skip) = self.skips.get(&position) {
            position = skip.to;
        }
        position
    }

    /// The place of the next token.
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

    /// The place of a token of the input or of `pending`.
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

    /// The place of the `}` that closes the `{` at `open`.
    pub fn group_close(&self, open: usize) -> Option<usize> {
        let closes = self.closes_at(self.place_after(open));
        closes.brace.map(|place| place.get() as usize)
    }

    /// Consumes the next token and all tokens up to the token at `last`.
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
            let closes = match (self.skips.get(&index), self.tokens.get(index)) {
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
