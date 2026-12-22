//! The depth-first search of a [`Program`].

use std::cell::RefCell;

use super::super::RegexMatch;
use super::super::characters::is_word_char;
use super::super::match_set::{MAX_EXEC_DEPTH, MAX_EXEC_STACK, stack_address};
use super::{GENERAL_PASS, GROUPS, Node, Pred, Program};

/// The offset and the length of each group.
type Slots = [Option<(u32, u32)>; GROUPS];

/// The offset and the length of a group, or `None` for a text that is too
/// long.
fn slot(start: usize, end: usize) -> Option<(u32, u32)> {
    Some((u32::try_from(start).ok()?, u32::try_from(end - start).ok()?))
}

/// The most choices that one search tries before it gives up. It is below
/// the size limit of the set search.
const MAX_TRIES: usize = 1000;

impl Program {
    /// Matches at byte 0 of `input`, with the work in steps. The result is
    /// `Err` when the search gives up.
    pub(in super::super) fn run(
        &self,
        input: &str,
        max_steps: usize,
    ) -> (Result<Option<RegexMatch>, Bail>, usize) {
        let mut run = Run {
            input,
            slots: [None; GROUPS],
            tries: 0,
            steps: 0,
            max_steps,
            depth: 0,
            stack_base: stack_address(),
            last_run: (0, 0, 0),
        };
        let found = run.node(&self.root, 0, &Cont::Done).and_then(|end| {
            if end.is_some() && !self.exact {
                return Err(Bail);
            }
            Ok(end.map(|len| RegexMatch {
                len,
                captures: (0..)
                    .zip(run.slots)
                    .filter_map(|(group, slot)| {
                        let (start, len) = slot?;
                        Some((group, (start as usize, len as usize)))
                    })
                    .collect(),
            }))
        });
        (found, run.steps)
    }
}

/// The search gave up, and the set search must give the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Bail;

type Found = Result<Option<usize>, Bail>;

/// The rest of the pattern after a node.
enum Cont<'n, 'k> {
    Done,
    /// The parts of a sequence, then `next`.
    Seq {
        items: &'n [Node],
        next: &'k Cont<'n, 'k>,
    },
    /// The end of capture `group` that started at `start`, then `next`.
    Capture {
        group: usize,
        start: usize,
        next: &'k Cont<'n, 'k>,
    },
    /// The end of one pass of a loop, which must have one state.
    Pass(&'k RefCell<Option<(usize, Slots)>>),
}

struct Run<'i> {
    input: &'i str,
    slots: Slots,
    tries: usize,
    steps: usize,
    max_steps: usize,
    depth: usize,
    stack_base: usize,
    /// The address of the test, the start and the end of the last run of
    /// [`Run::run_end`].
    last_run: (usize, usize, usize),
}

impl Run<'_> {
    #[inline(always)]
    fn byte(&self, pos: usize) -> Option<&u8> {
        self.input.as_bytes().get(pos)
    }

    /// The offset after the character at `pos` when it passes `pred`.
    #[inline(always)]
    fn step(&self, pred: &Pred, pos: usize) -> Option<usize> {
        let byte = *self.byte(pos)?;
        if byte < 128 {
            return pred.has(byte).then_some(pos + 1);
        }
        let c = self.input.get(pos..)?.chars().next()?;
        pred.matches(c).then(|| pos + c.len_utf8())
    }

    fn step_back(&self, pred: &Pred, pos: usize) -> Option<usize> {
        let c = self.input.get(..pos)?.chars().next_back()?;
        pred.matches(c).then(|| pos - c.len_utf8())
    }

    #[inline(always)]
    fn charge(&mut self, steps: usize) -> Result<(), Bail> {
        self.steps = self.steps.saturating_add(steps);
        if self.steps > self.max_steps {
            return Err(Bail);
        }
        Ok(())
    }

    #[inline(always)]
    fn try_choice(&mut self) -> Result<(), Bail> {
        self.tries += 1;
        if self.tries > MAX_TRIES {
            return Err(Bail);
        }
        Ok(())
    }

    /// The first match of `body` alone. The set search runs such a body
    /// with sets of its own, so it has tries of its own.
    fn alone(&mut self, body: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let tries = std::mem::take(&mut self.tries);
        let found = self.node(body, pos, k);
        self.tries = tries;
        found
    }

    fn node(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        self.charge(1)?;
        if self.depth >= MAX_EXEC_DEPTH
            || self.stack_base.abs_diff(stack_address()) > MAX_EXEC_STACK
        {
            return Err(Bail);
        }
        self.depth += 1;
        let out = self.node_inner(node, pos, k);
        self.depth -= 1;
        out
    }

    fn node_inner(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        match node {
            Node::Char(pred) => match self.step(pred, pos) {
                Some(after) => self.proceed(after, k),
                None => Ok(None),
            },
            Node::Seq(items) => self.proceed(pos, &Cont::Seq { items, next: k }),
            Node::Alt(alt) => {
                let mut candidates = alt.candidates(self.byte(pos));
                while candidates != 0 {
                    let i = candidates.trailing_zeros() as usize;
                    candidates &= candidates - 1;
                    self.try_choice()?;
                    if let Some(branch) = alt.branches.get(i)
                        && let Some(end) = self.node(branch, pos, k)?
                    {
                        return Ok(Some(end));
                    }
                }
                Ok(None)
            }
            Node::Repeat { lazy: true, .. } => self.lazy_repeat(node, pos, k),
            Node::Repeat { .. } => self.repeat(node, pos, k),
            Node::Loop { lazy, .. } => {
                let saved = self.slots;
                let mut ends = Vec::new();
                let found = self.passes(node, pos, true, &mut |run, end| {
                    if *lazy {
                        run.try_choice()?;
                        return run.proceed(end, k);
                    }
                    ends.push((end, run.slots));
                    Ok(None)
                })?;
                if found.is_some() {
                    return Ok(found);
                }
                for (end, slots) in ends.into_iter().rev() {
                    self.try_choice()?;
                    self.slots = slots;
                    if let Some(found) = self.proceed(end, k)? {
                        return Ok(Some(found));
                    }
                }
                self.slots = saved;
                Ok(None)
            }
            Node::Capture(group, body) => {
                let next = Cont::Capture {
                    group: *group,
                    start: pos,
                    next: k,
                };
                self.node(body, pos, &next)
            }
            Node::Captured(group) => {
                let Some((start, len)) = self.slots.get(*group).copied().flatten() else {
                    return Ok(None);
                };
                let (start, len) = (start as usize, len as usize);
                let text = self.input.as_bytes().get(start..start + len);
                if text == self.input.as_bytes().get(pos..pos + len) {
                    self.proceed(pos + len, k)
                } else {
                    Ok(None)
                }
            }
            Node::Ahead { negative, body } => {
                let saved = self.slots;
                if *negative {
                    let found = self.exists(body, pos)?;
                    self.slots = saved;
                    return if found {
                        Ok(None)
                    } else {
                        self.proceed(pos, k)
                    };
                }
                if self.alone(body, pos, &Cont::Done)?.is_none() {
                    self.slots = saved;
                    return Ok(None);
                }
                self.proceed_or_restore(pos, k, saved)
            }
            Node::Behind { negative, body } => {
                let found = body.iter().any(|parts| self.behind(parts, pos));
                if found == *negative {
                    return Ok(None);
                }
                self.proceed(pos, k)
            }
            Node::Atomic(body) => {
                let saved = self.slots;
                match self.atomic(body, pos)? {
                    Some(end) => self.proceed_or_restore(end, k, saved),
                    None => {
                        self.slots = saved;
                        Ok(None)
                    }
                }
            }
            Node::Begin if pos == 0 => self.proceed(pos, k),
            Node::End if pos == self.input.len() => self.proceed(pos, k),
            Node::Boundary if self.at_word_boundary(pos) => self.proceed(pos, k),
            Node::Null => self.proceed(pos, k),
            Node::Begin | Node::End | Node::Boundary => Ok(None),
        }
    }

    fn proceed_or_restore(&mut self, pos: usize, k: &Cont<'_, '_>, saved: Slots) -> Found {
        let out = self.proceed(pos, k)?;
        if out.is_none() {
            self.slots = saved;
        }
        Ok(out)
    }

    /// The preferred match of the body of an atomic group. For a greedy
    /// loop it is the end of the last pass, without a list of the passes.
    fn atomic(&mut self, body: &Node, pos: usize) -> Found {
        let (body, optional) = match body {
            Node::Alt(alt) => match &*alt.branches {
                [node, Node::Null] => (node, true),
                _ => (body, false),
            },
            _ => (body, false),
        };
        let found = if matches!(body, Node::Loop { lazy: false, .. }) {
            let mut last = None;
            self.passes(body, pos, false, &mut |_, end| {
                last = Some(end);
                Ok(None)
            })?;
            last
        } else {
            self.alone(body, pos, &Cont::Done)?
        };
        Ok(found.or(optional.then_some(pos)))
    }

    /// Runs the passes of a [`Node::Loop`] until a pass has no match or no new
    /// state. Calls `each` with the end of each pass, or, without `all`, at
    /// least with the end of the last pass.
    fn passes(
        &mut self,
        node: &Node,
        pos: usize,
        all: bool,
        each: &mut dyn FnMut(&mut Self, usize) -> Found,
    ) -> Found {
        let Node::Loop { body, tests, .. } = node else {
            return Err(Bail);
        };
        let (_, group) = body.without_capture();
        let guard = body.guarded().map_or(&[][..], |(guard, _)| guard);
        let mut pos = pos;
        let mut first = true;
        loop {
            let start = pos;
            let saved = self.slots;
            let mut last = pos;
            // The state after a run of passes of one character is the state
            // after the last pass.
            let general = loop {
                let Some(&byte) = self.byte(pos) else {
                    break true;
                };
                let test = tests[usize::from(byte.min(128))];
                if test == GENERAL_PASS {
                    break true;
                }
                if test != 0 && self.any_exists(guard, test, pos)? {
                    self.slots = saved;
                    break false;
                }
                last = pos;
                pos += self.char_len(pos, byte);
                if all {
                    break false;
                }
            };
            if pos > start {
                self.charge(pos - start)?;
                if let Some(group) = group.and_then(|g| self.slots.get_mut(g)) {
                    *group = Some(slot(last, pos).ok_or(Bail)?);
                }
            } else if general {
                let one = RefCell::new(None);
                self.alone(body, pos, &Cont::Pass(&one))?;
                match one.into_inner() {
                    // A pass that changes nothing gives a state only when it
                    // is the first pass.
                    Some(next) if first || next != (pos, self.slots) => {
                        (pos, self.slots) = next;
                    }
                    _ => return Ok(None),
                }
            } else {
                return Ok(None);
            }
            first = false;
            if let Some(found) = each(self, pos)? {
                return Ok(Some(found));
            }
        }
    }

    fn char_len(&self, pos: usize, byte: u8) -> usize {
        if byte < 128 {
            return 1;
        }
        let next = self.input.get(pos..).and_then(|s| s.chars().next());
        next.map_or(1, char::len_utf8)
    }

    /// Whether one of the `nodes` with a bit in `mask` has a match at `pos`.
    #[inline(always)]
    fn any_exists(&mut self, nodes: &[Node], mut mask: u64, pos: usize) -> Result<bool, Bail> {
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if let Some(node) = nodes.get(i)
                && self.exists(node, pos)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the text before `pos` matches the parts of one alternative
    /// of a look-behind assertion.
    fn behind(&self, parts: &[Node], mut pos: usize) -> bool {
        parts.iter().rev().all(|part| match part {
            Node::Char(pred) => self.step_back(pred, pos).is_some_and(|before| {
                pos = before;
                true
            }),
            Node::Begin => pos == 0,
            Node::End => pos == self.input.len(),
            Node::Boundary => self.at_word_boundary(pos),
            _ => false,
        })
    }

    /// At byte 0 and at the end of the input there is always a boundary,
    /// as in the set search.
    fn at_word_boundary(&self, pos: usize) -> bool {
        let prev = self.input.get(..pos).and_then(|s| s.chars().next_back());
        let next = self.input.get(pos..).and_then(|s| s.chars().next());
        match (prev, next) {
            (Some(p), Some(n)) => is_word_char(p) != is_word_char(n),
            _ => true,
        }
    }

    /// The end of the longest run of characters of the test at `pos`.
    #[inline(always)]
    fn run_end(&mut self, pred: &Pred, pos: usize) -> Result<usize, Bail> {
        let id = std::ptr::from_ref(pred) as usize;
        let (last_id, start, end) = self.last_run;
        if id == last_id && start <= pos && pos < end {
            return Ok(end);
        }
        let mut end = pos;
        while let Some(after) = self.step(pred, end) {
            end = after;
        }
        self.last_run = (id, pos, end);
        self.charge(end - pos)?;
        Ok(end)
    }

    fn lazy_repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat { pred, empty, .. } = node else {
            return Err(Bail);
        };
        if *empty && let Some(found) = self.proceed(pos, k)? {
            return Ok(Some(found));
        }
        let mut end = pos;
        while let Some(after) = self.step(pred, end) {
            end = after;
            self.charge(1)?;
            self.try_choice()?;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The longest run first, then one character less each time.
    fn repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat {
            pred, empty, whole, ..
        } = node
        else {
            return Err(Bail);
        };
        let mut end = self.run_end(pred, pos)?;
        while end > pos {
            self.try_choice()?;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
            if *whole {
                return Ok(None);
            }
            let before = self.input.get(..end).and_then(|s| s.chars().next_back());
            end -= before.map_or(1, char::len_utf8);
        }
        if *empty {
            self.proceed(pos, k)
        } else {
            Ok(None)
        }
    }

    /// Whether `node` has a match at `pos`. This is the test of a negative
    /// look-ahead, which does not need the parts after the node.
    fn exists(&mut self, node: &Node, pos: usize) -> Result<bool, Bail> {
        match node {
            Node::Alt(alt) => self.any_exists(&alt.branches, alt.candidates(self.byte(pos)), pos),
            Node::Seq(items) => {
                self.charge(1)?;
                let mut pos = pos;
                let mut items = &**items;
                while let Some((first, rest)) = items.split_first() {
                    match first {
                        Node::Char(pred) => match self.step(pred, pos) {
                            Some(after) => pos = after,
                            None => return Ok(false),
                        },
                        Node::Repeat {
                            pred,
                            lazy: false,
                            empty,
                            whole: true,
                        } => {
                            let end = self.run_end(pred, pos)?;
                            if end == pos && !empty {
                                return Ok(false);
                            }
                            pos = end;
                        }
                        Node::Behind { negative, body } => {
                            if body.iter().any(|parts| self.behind(parts, pos)) == *negative {
                                return Ok(false);
                            }
                        }
                        _ => {
                            let rest = Cont::Seq {
                                items: rest,
                                next: &Cont::Done,
                            };
                            return Ok(self.alone(first, pos, &rest)?.is_some());
                        }
                    }
                    items = rest;
                }
                Ok(true)
            }
            _ => Ok(self.alone(node, pos, &Cont::Done)?.is_some()),
        }
    }

    fn proceed(&mut self, mut pos: usize, k: &Cont<'_, '_>) -> Found {
        match k {
            Cont::Done => Ok(Some(pos)),
            Cont::Seq { items, next } => {
                let mut items = *items;
                while let Some((first, rest)) = items.split_first() {
                    match first {
                        Node::Char(pred) => match self.step(pred, pos) {
                            Some(after) => pos = after,
                            None => return Ok(None),
                        },
                        _ => return self.node(first, pos, &Cont::Seq { items: rest, next }),
                    }
                    items = rest;
                }
                self.proceed(pos, next)
            }
            Cont::Capture { group, start, next } => {
                let new = slot(*start, pos).ok_or(Bail)?;
                let old = self.slots.get_mut(*group).ok_or(Bail)?.replace(new);
                let out = self.proceed(pos, next)?;
                if out.is_none()
                    && let Some(slot) = self.slots.get_mut(*group)
                {
                    *slot = old;
                }
                Ok(out)
            }
            Cont::Pass(one) => {
                let state = (pos, self.slots);
                let mut one = one.borrow_mut();
                if one.is_some_and(|found| found != state) {
                    return Err(Bail);
                }
                *one = Some(state);
                Ok(None)
            }
        }
    }
}
