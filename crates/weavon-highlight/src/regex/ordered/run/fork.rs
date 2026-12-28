//! The search of loops whose passes can end in more than one state, and the
//! contexts that keep what one search learns apart from other searches.

use std::cell::RefCell;
use std::hash::Hasher as _;

use super::super::super::{AddressHasher, BOUNDARIES, Failed, Key};
use super::super::Node;
use super::{Bail, Cont, Found, GROUPS, Run};

const MAX_CONTEXTS: usize = 1 << 12;
const MAX_CONTEXT_TEXT: usize = 64;
const MAX_CONTEXT_PROBES: u64 = 4;
/// The context when the rest of the pattern reads no group and ends with the
/// pattern.
const PLAIN_CONTEXT: usize = 0;

impl Run<'_> {
    /// The context of a failure at `pos`. `None` when the failure is possibly
    /// not one for a later start of the search, or when a limit is reached.
    pub(super) fn context_of_failure(&mut self, pos: usize, k: &Cont<'_, '_>) -> Option<usize> {
        if pos < self.after_lookback {
            return None;
        }
        self.context(k)
    }

    /// The number of the place where the rest of the pattern ends and of the
    /// group texts that it reads.
    fn context(&mut self, k: &Cont<'_, '_>) -> Option<usize> {
        let place = k.place(self.reads)?;
        if place == 0 && self.reads.is_empty() && !self.forked {
            return Some(PLAIN_CONTEXT);
        }
        // A fork tries each end, and the other searches only the first ones.
        let place = 2 * place + usize::from(self.forked);
        let mut texts = [None; GROUPS];
        let mut hash = AddressHasher::default();
        hash.write_usize(place);
        for (text, group) in texts.iter_mut().zip(self.reads) {
            if let Some((start, len)) = self.slots.get(*group)? {
                let start = *start as usize;
                let read = self.input.get(start..start + *len as usize)?;
                if read.len() > MAX_CONTEXT_TEXT {
                    return None;
                }
                hash.write(read.as_bytes());
                *text = Some(read);
            }
            hash.write_u32(u32::MAX);
        }
        let texts = texts.get(..self.reads.len())?;
        for probe in 0..MAX_CONTEXT_PROBES {
            let hash = hash.finish().wrapping_add(probe);
            let Some(known) = self.memory.known(Key::Context { hash }) else {
                return self.new_context(hash, place, texts);
            };
            let index = usize::try_from(known.first).ok()?;
            let (known_place, known) = self.memory.contexts.get(index)?;
            let same = known.iter().map(Option::as_deref).eq(texts.iter().copied());
            if same && *known_place == place {
                return Some(index + 1);
            }
        }
        None
    }

    fn new_context(&mut self, hash: u64, place: usize, texts: &[Option<&str>]) -> Option<usize> {
        let index = self.memory.contexts.len();
        let entry = Failed {
            first: index as u64,
            ..Failed::default()
        };
        if index >= MAX_CONTEXTS || !self.memory.learn(Key::Context { hash }, entry) {
            return None;
        }
        let texts = texts.iter().map(|text| text.map(Box::from)).collect();
        self.memory.contexts.push((place, texts));
        Some(index + 1)
    }

    /// Searches a loop whose passes can end in more than one state. It visits
    /// each position after a pass one time, so it finds only whether a match
    /// exists. The set search sees no state that this search does not see, so
    /// no match here is no match there.
    pub(super) fn fork(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Loop { id, body, .. } = node else {
            return Ok(None);
        };
        if k.ends_a_pass() {
            return Err(Bail::Fork);
        }
        if body.writes(self.reads) {
            return Err(Bail::Stopped);
        }
        let context = self.context(k).ok_or(Bail::Stopped)?;
        self.memory.stopped_forks = self.memory.stopped_forks.max(1);
        self.memory.learn(Key::Fork { id: *id }, Failed::default());
        let slots = self.slots;
        let forked = std::mem::replace(&mut self.forked, true);
        let mut heads = Vec::new();
        let head = |at: usize| Key::Heads {
            id: *id,
            context,
            block: at / 64,
        };
        let found = self.visit_heads(body, pos, k, context, &head, &mut heads);
        self.forked = forked;
        self.slots = slots;
        if found.is_err() {
            self.memory.stopped_forks += 1;
            for at in heads {
                self.mark(&head, at, false)?;
            }
        }
        // The search does not count the states that the set search has here.
        self.arrivals = [u16::MAX; BOUNDARIES];
        found.map(|()| None)
    }

    fn visit_heads(
        &mut self,
        body: &Node,
        pos: usize,
        k: &Cont<'_, '_>,
        context: usize,
        head: &dyn Fn(usize) -> Key,
        heads: &mut Vec<usize>,
    ) -> Result<(), Bail> {
        let slots = self.slots;
        let ends = RefCell::new(Vec::new());
        let pass = Cont::Head {
            place: 1 + context + (MAX_CONTEXTS + 1) * self.memory.stopped_forks,
            ends: &ends,
        };
        let mut work = vec![pos];
        // Before `after_lookback`, the rest can depend on the start of the search,
        // so the line memory does not keep these ends.
        let mut early = Vec::new();
        while let Some(start) = work.pop() {
            self.alone(body, start, &pass)?;
            for end in ends.take() {
                self.charge(1)?;
                if end < self.after_lookback {
                    self.charge(early.len() / 32)?;
                    if early.contains(&end) {
                        continue;
                    }
                    early.push(end);
                } else if self.mark(head, end, true)? {
                    heads.push(end);
                } else {
                    continue;
                }
                self.slots = slots;
                if self.proceed(end, k)?.is_some() {
                    return Err(Bail::Unsure);
                }
                work.push(end);
            }
            self.slots = slots;
        }
        Ok(())
    }

    /// Sets or clears the bit of a head. False when the bit already has the value.
    /// It stops the search when the memory is full, because the search can then
    /// not know which ends it visited.
    fn mark(&mut self, head: &dyn Fn(usize) -> Key, at: usize, value: bool) -> Result<bool, Bail> {
        let at = self.base + at;
        let key = head(at);
        let old = self.memory.known(key).unwrap_or_default();
        let bit = 1 << (at % 64);
        let first = if value {
            old.first | bit
        } else {
            old.first & !bit
        };
        if first == old.first {
            return Ok(false);
        }
        let new = Failed { first, ..old };
        self.memory
            .learn(key, new)
            .then_some(true)
            .ok_or(Bail::Stopped)
    }
}
