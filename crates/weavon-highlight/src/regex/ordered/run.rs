use std::cell::RefCell;

use super::super::characters::is_word_char;
use super::super::match_set::{MAX_EXEC_DEPTH, MAX_EXEC_STACK, SIZE_LIMIT, stack_address};
use super::super::{Arrivals, DEADLINE_STEPS, Failed, Key, Limit, LineMemory, RegexMatch};
use super::{GENERAL_PASS, GROUPS, Node, Pred, Program};

mod fork;

type Slots = [Option<(u32, u32)>; GROUPS];

fn slot(start: usize, end: usize) -> Option<(u32, u32)> {
    Some((u32::try_from(start).ok()?, u32::try_from(end - start).ok()?))
}

/// The most tries of a call. The calls that need more share an allowance of
/// [`LONG_TRIES_PER_BYTE`] for each byte of the line, because a match of a
/// long text needs a try for each of its parts.
const MAX_TRIES: usize = 1 << 16;
const LONG_TRIES_PER_BYTE: usize = 16;

/// A step that reads the line memory takes longer than other steps, so the run
/// reads the clock more often.
const STEPS_PER_CHECK: usize = DEADLINE_STEPS / 8;

const LONG_RUN: usize = if cfg!(test) { 2 } else { 64 };
const LOOP_BLOCK: usize = LONG_RUN;

impl Program {
    pub(in super::super) fn run(
        &self,
        input: &str,
        max_steps: usize,
        memory: &mut LineMemory,
        base: usize,
    ) -> (Result<Option<RegexMatch>, Bail>, usize) {
        let allowance = LONG_TRIES_PER_BYTE * (base + input.len());
        let mut run = Run {
            input,
            base,
            after_lookback: input
                .char_indices()
                .nth(self.lookback)
                .map_or(usize::MAX, |(offset, _)| offset),
            reads: &self.reads,
            slots: [None; GROUPS],
            arrivals: Arrivals::default(),
            dropped: false,
            forked: false,
            tries: 0,
            max_tries: MAX_TRIES + allowance.saturating_sub(memory.long_tries),
            steps: 0,
            limit: Limit::with_interval(STEPS_PER_CHECK, max_steps, memory.deadline),
            depth: 0,
            stack_base: stack_address(),
            memory,
        };
        let found = run.node(&self.root, 0, &Cont::Done).map(|end| {
            end.map(|len| RegexMatch {
                len,
                captures: (0..)
                    .zip(run.slots)
                    .filter_map(|(group, slot)| {
                        let (start, len) = slot?;
                        Some((group, (start as usize, len as usize)))
                    })
                    .collect(),
            })
        });
        if run.tries > MAX_TRIES {
            run.memory.long_tries += run.tries;
        }
        (found, run.steps)
    }
}

/// The reason that the search gives no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Bail {
    /// The pattern or a part of it matches, but the set search can give a
    /// different match or none.
    Unsure,
    /// A limit stopped the search, or the search cannot follow the pattern.
    Stopped,
    /// A pass of the innermost loop can end in two states.
    Fork,
}

type Found = Result<Option<usize>, Bail>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    All,
    EachBlock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Pass,
    PassAt(usize),
    Stop,
}

enum Cont<'n, 'k> {
    Done,
    Seq {
        items: &'n [Node],
        next: &'k Cont<'n, 'k>,
    },
    Capture {
        group: usize,
        start: usize,
        next: &'k Cont<'n, 'k>,
    },
    Pass(&'k RefCell<Option<(usize, Slots)>>),
    /// Collects the ends of a loop pass for [`Run::fork`]. `place` differs for
    /// each loop, for each text that its rest reads, and after a stopped fork.
    Head {
        place: usize,
        ends: &'k RefCell<Vec<usize>>,
    },
}

impl Cont<'_, '_> {
    /// The number of the place where the pattern ends. `None` when more than
    /// the position and the texts of the groups in `reads` decides whether the
    /// rest of the pattern matches.
    fn place(&self, reads: &[usize]) -> Option<usize> {
        let mut k = self;
        loop {
            k = match k {
                Cont::Done => return Some(0),
                Cont::Head { place, .. } => return Some(*place),
                Cont::Pass(_) => return None,
                Cont::Capture { group, .. } if reads.contains(group) => return None,
                Cont::Seq { next, .. } | Cont::Capture { next, .. } => next,
            };
        }
    }

    fn ends_a_pass(&self) -> bool {
        let mut k = self;
        loop {
            k = match k {
                Cont::Pass(_) => return true,
                Cont::Done | Cont::Head { .. } => return false,
                Cont::Seq { next, .. } | Cont::Capture { next, .. } => next,
            };
        }
    }
}

struct Run<'i> {
    input: &'i str,
    base: usize,
    memory: &'i mut LineMemory,
    after_lookback: usize,
    reads: &'i [usize],
    slots: Slots,
    arrivals: Arrivals,
    /// The set search possibly drops the state of the current path.
    dropped: bool,
    /// The search only looks for a state at each position (see [`Run::fork`]).
    forked: bool,
    tries: usize,
    max_tries: usize,
    steps: usize,
    limit: Limit,
    depth: usize,
    stack_base: usize,
}

impl Run<'_> {
    #[inline(always)]
    fn byte(&self, pos: usize) -> Option<&u8> {
        self.input.as_bytes().get(pos)
    }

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
        if self.limit.is_over(self.steps) {
            return Err(Bail::Stopped);
        }
        Ok(())
    }

    #[inline(always)]
    fn try_choice(&mut self) -> Result<(), Bail> {
        self.tries += 1;
        if self.tries > self.max_tries {
            return Err(Bail::Stopped);
        }
        Ok(())
    }

    /// False when the set search can drop the first of the states. The count
    /// can hold a state twice, so it is an upper limit.
    fn arrive(&mut self, boundary: usize, states: usize) -> bool {
        let Some(arrived) = self.arrivals.get_mut(boundary) else {
            return false;
        };
        let kept = usize::from(*arrived) < SIZE_LIMIT;
        *arrived = arrived.saturating_add(u16::try_from(states).unwrap_or(u16::MAX));
        kept
    }

    fn add_arrivals(&mut self, more: &Arrivals) {
        for (arrived, more) in self.arrivals.iter_mut().zip(more) {
            *arrived = arrived.saturating_add(*more);
        }
    }

    fn arrivals_since(&self, before: &Arrivals) -> Arrivals {
        let mut since = self.arrivals;
        for (arrived, before) in since.iter_mut().zip(before) {
            if *arrived < u16::MAX {
                *arrived = arrived.saturating_sub(*before);
            }
        }
        since
    }

    fn settled(&self, pos: usize) -> usize {
        pos.max(self.after_lookback.min(self.input.len()))
    }

    /// The set search runs `body` with sets of its own.
    fn alone(&mut self, body: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let arrivals = std::mem::take(&mut self.arrivals);
        let dropped = std::mem::take(&mut self.dropped);
        let found = self.node(body, pos, k);
        self.arrivals = arrivals;
        self.dropped = dropped;
        found
    }

    /// The number of ends to try, and the value of `dropped` to restore. With
    /// `any_order`, the set search can give the states in a different order, so
    /// it can drop each of them when there are too many.
    fn enter(&mut self, any_order: bool, ends: usize) -> (usize, bool) {
        let dropped = self.dropped;
        if !any_order && !self.forked {
            return (SIZE_LIMIT, dropped);
        }
        self.dropped |= ends >= SIZE_LIMIT;
        (usize::MAX, dropped)
    }

    fn finish(&self) -> Result<(), Bail> {
        if self.dropped {
            return Err(Bail::Unsure);
        }
        Ok(())
    }

    fn node(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        self.charge(1)?;
        if self.depth >= MAX_EXEC_DEPTH
            || self.stack_base.abs_diff(stack_address()) > MAX_EXEC_STACK
        {
            return Err(Bail::Stopped);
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
                    let found = match alt.branches.get(i) {
                        Some(Node::Null) => self.proceed(pos, k)?,
                        Some(Node::Seq(items)) => {
                            self.proceed(pos, &Cont::Seq { items, next: k })?
                        }
                        Some(branch) => self.node(branch, pos, k)?,
                        None => None,
                    };
                    if found.is_some() {
                        return Ok(found);
                    }
                    if let Some(shared) = self.arrivals.get_mut(alt.shared.clone()) {
                        shared.fill(0);
                    }
                }
                Ok(None)
            }
            Node::Repeat { lazy: true, .. } => self.lazy_repeat(node, pos, k),
            Node::Repeat { .. } => self.repeat(node, pos, k),
            Node::Loop {
                id,
                lazy,
                last_end_only,
                any_order,
                ..
            } => {
                if self.memory.stopped_forks > 0
                    && self.memory.known(Key::Fork { id: *id }).is_some()
                {
                    return self.fork(node, pos, k);
                }
                let (slots, arrivals, dropped) = (self.slots, self.arrivals, self.dropped);
                let in_order = !any_order && !self.forked;
                let found = if !lazy && (in_order || *last_end_only) {
                    self.greedy_loop(node, pos, k)
                } else {
                    self.lazy_loop(node, pos, k)
                };
                if found != Err(Bail::Fork) {
                    return found;
                }
                (self.slots, self.arrivals, self.dropped) = (slots, arrivals, dropped);
                self.fork(node, pos, k)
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
                self.charge(len / 32)?;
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
            Node::Prune(_) | Node::Doubt => {
                let items = std::slice::from_ref(node);
                self.proceed(pos, &Cont::Seq { items, next: k })
            }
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
            let passes = self.passes(body, pos, Ends::EachBlock, &mut |_, end| {
                last = Some(end);
                Ok(Next::Pass)
            });
            match passes {
                Err(Bail::Fork) => return Err(Bail::Stopped),
                passes => passes?,
            }
            last
        } else {
            self.alone(body, pos, &Cont::Done)?
        };
        Ok(found.or(optional.then_some(pos)))
    }

    fn greedy_loop(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Loop {
            id,
            remembers,
            last_end_only,
            ..
        } = node
        else {
            return Ok(None);
        };
        let (keep, wanted) = if *last_end_only {
            (1, Ends::EachBlock)
        } else {
            (SIZE_LIMIT, Ends::All)
        };
        let saved = self.slots;
        let arrived = self.arrivals;
        let mut last = None;
        let mut before = Vec::new();
        let mut blocks = Vec::new();
        let mut count = 0;
        let mut known = None;
        let mut block = (self.base + pos) / LOOP_BLOCK;
        self.passes(node, pos, wanted, &mut |run, end| {
            let line_end = run.base + end;
            if line_end / LOOP_BLOCK != block {
                block = line_end / LOOP_BLOCK;
                if *remembers && let Some(context) = run.context_of_failure(end, k) {
                    let pass = Key::Passes {
                        id: *id,
                        context,
                        at: line_end,
                    };
                    known = run.memory.known(pass);
                    if known.is_some() {
                        return Ok(Next::Stop);
                    }
                    blocks.push((pass, count));
                }
            }
            if let Some(end) = last.replace((end, run.slots))
                && !last_end_only
            {
                if before.len() == 2 * keep {
                    before.drain(..keep);
                }
                before.push(end);
            }
            count += 1;
            Ok(Next::Pass)
        })?;
        let known = known.map_or(0, |failed| {
            self.add_arrivals(&failed.arrivals);
            failed.first as usize
        });
        let furthest = last.map_or(pos, |(end, _)| end);
        let ends = last.into_iter().chain(before.into_iter().rev());
        for (end, slots) in ends.take(keep.saturating_sub(known)) {
            self.charge(1)?;
            self.try_choice()?;
            self.slots = slots;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
        }
        self.slots = saved;
        if *last_end_only
            && let Cont::Seq { items, .. } = k
            && let Some(Node::Prune(boundary)) = items.first()
        {
            self.arrive(*boundary, furthest - pos);
        }
        let arrivals = self.arrivals_since(&arrived);
        for (pass, earlier) in blocks {
            let ends = known + count - earlier;
            let failed = Failed {
                first: ends as u64,
                up_to: self.base + furthest,
                arrivals,
            };
            self.memory.learn(pass, failed);
        }
        Ok(None)
    }

    fn lazy_loop(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Loop {
            id,
            remembers,
            any_order,
            ..
        } = node
        else {
            return Ok(None);
        };
        let any_order = *any_order || self.forked;
        let saved = self.slots;
        let arrived = self.arrivals;
        let (keep, dropped) = self.enter(any_order, self.input.len() - pos);
        let mut found = None;
        let mut blocks = Vec::new();
        let mut count = 0;
        let mut up_to = pos;
        let mut block = (self.base + pos) / LOOP_BLOCK;
        self.passes(node, pos, Ends::All, &mut |run, end| {
            let line_end = run.base + end;
            if line_end / LOOP_BLOCK != block {
                block = line_end / LOOP_BLOCK;
                if *remembers && let Some(context) = run.context_of_failure(end, k) {
                    let pass = Key::Passes {
                        id: *id,
                        context,
                        at: line_end,
                    };
                    let known = run.memory.known(pass);
                    blocks.push((pass, count));
                    if let Some(failed) = known {
                        run.add_arrivals(&failed.arrivals);
                        count += failed.first as usize;
                        up_to = failed.up_to - run.base;
                        block = failed.up_to / LOOP_BLOCK;
                        return Ok(if count < keep && !any_order {
                            Next::PassAt(up_to)
                        } else {
                            Next::Stop
                        });
                    }
                }
            }
            run.try_choice()?;
            found = run.proceed(end, k)?;
            count += 1;
            up_to = end;
            Ok(if found.is_none() && count < keep {
                Next::Pass
            } else {
                Next::Stop
            })
        })?;
        self.dropped = dropped;
        if found.is_some() {
            return Ok(found);
        }
        self.slots = saved;
        let arrivals = self.arrivals_since(&arrived);
        for (pass, earlier) in blocks {
            let failed = Failed {
                first: (count - earlier) as u64,
                up_to: self.base + up_to,
                arrivals,
            };
            self.memory.learn(pass, failed);
        }
        Ok(None)
    }

    fn passes(
        &mut self,
        node: &Node,
        pos: usize,
        ends: Ends,
        each: &mut dyn FnMut(&mut Self, usize) -> Result<Next, Bail>,
    ) -> Result<(), Bail> {
        let Node::Loop {
            body,
            tests,
            first_pass_only,
            ..
        } = node
        else {
            return Ok(());
        };
        let (_, group) = body.without_capture();
        let guard = body.guarded().map_or(&[][..], |(guard, _)| guard);
        let mut pos = pos;
        let mut first = true;
        loop {
            let start = pos;
            let saved = self.slots;
            let mut last = pos;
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
                if ends == Ends::All
                    || (self.base + last) / LOOP_BLOCK != (self.base + pos) / LOOP_BLOCK
                {
                    break false;
                }
            };
            if pos > start {
                self.charge(pos - start)?;
                if let Some(group) = group.and_then(|g| self.slots.get_mut(g)) {
                    *group = Some(slot(last, pos).ok_or(Bail::Stopped)?);
                }
            } else if general {
                if *first_pass_only && !self.dropped {
                    match self.alone(body, pos, &Cont::Done)? {
                        Some(next_pos) if first || (next_pos, self.slots) != (pos, saved) => {
                            pos = next_pos;
                        }
                        _ => {
                            self.slots = saved;
                            return Ok(());
                        }
                    }
                } else {
                    let one = RefCell::new(None);
                    self.alone(body, pos, &Cont::Pass(&one))?;
                    match one.into_inner() {
                        Some(next) if first || next != (pos, self.slots) => {
                            (pos, self.slots) = next;
                        }
                        _ => return Ok(()),
                    }
                }
            } else {
                return Ok(());
            }
            first = false;
            match each(self, pos)? {
                Next::Pass => {}
                Next::PassAt(end) => pos = end,
                Next::Stop => return Ok(()),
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

    fn run_end(&mut self, repeat_id: u64, pred: &Pred, pos: usize) -> Result<usize, Bail> {
        let start = self.base + pos;
        let key = Key::Run { id: repeat_id };
        if let Some(run) = self.memory.known(key)
            && (run.first as usize..run.up_to).contains(&start)
        {
            return Ok(run.up_to - self.base);
        }
        let mut end = pos;
        while let Some(after) = self.step(pred, end) {
            end = after;
            self.charge(1)?;
        }
        if end - pos > LONG_RUN {
            let run = Failed {
                first: start as u64,
                up_to: self.base + end,
                ..Failed::default()
            };
            self.memory.learn(key, run);
        }
        Ok(end)
    }

    fn lazy_repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat {
            id,
            pred,
            empty,
            any_order,
            ..
        } = node
        else {
            return Ok(None);
        };
        let arrived = self.arrivals;
        let (keep, dropped) = self.enter(*any_order, self.input.len() - pos);
        if *empty && let Some(found) = self.proceed(pos, k)? {
            return Ok(Some(found));
        }
        let (mut from, mut end) = (self.base + self.settled(pos), pos);
        let mut count = 0;
        while count < keep
            && let Some(after) = self.step(pred, end)
        {
            end = after;
            count += 1;
            self.charge(1)?;
            self.try_choice()?;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
            if count == 1
                && !self.memory.is_empty()
                && let Some(context) = self.context_of_failure(end, k)
                && let Some(run) = self.memory.known(Key::Ends { id: *id, context })
            {
                let after = run.first as usize;
                if (after..run.up_to).contains(&(self.base + end)) {
                    from = from.min(after);
                    let skipped = self.input.get(end..run.up_to - self.base);
                    count += skipped.map_or(0, |text| text.chars().count());
                    end = run.up_to - self.base;
                    self.add_arrivals(&run.arrivals);
                }
            }
        }
        let to = self.base + end;
        if from + LONG_RUN <= to
            && let Some(context) = self.context_of_failure(end, k)
        {
            let failed = Failed {
                first: from as u64,
                up_to: to,
                arrivals: self.arrivals_since(&arrived),
            };
            self.memory.learn(Key::Ends { id: *id, context }, failed);
        }
        self.dropped = dropped;
        Ok(None)
    }

    fn repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat {
            id,
            pred,
            empty,
            any_order,
            ..
        } = node
        else {
            return Ok(None);
        };
        let last = self.run_end(*id, pred, pos)?;
        let settled = self.settled(pos);
        let long = last.saturating_sub(settled) > LONG_RUN;
        let context = long.then(|| self.context_of_failure(last, k)).flatten();
        let arrived = self.arrivals;
        let (mut left, dropped) = self.enter(*any_order, last - pos);
        let mut end = last;
        if let Some(context) = context
            && let Some(run) = self.memory.known(Key::Ends { id: *id, context })
            && self.base + last == run.up_to
        {
            end = settled.max((run.first as usize).saturating_sub(self.base));
            let skipped = self.input.get(end..last).unwrap_or("");
            left = match skipped.len() / 4 {
                _ if *any_order || self.forked => left,
                0..SIZE_LIMIT if end > pos || *empty => {
                    left.saturating_sub(skipped.chars().count())
                }
                _ => 0,
            };
            self.add_arrivals(&run.arrivals);
        }
        while end > pos && left > 0 {
            left -= 1;
            self.charge(1)?;
            self.try_choice()?;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
            let before = self.input.get(..end).and_then(|s| s.chars().next_back());
            end -= before.map_or(1, char::len_utf8);
        }
        if *empty
            && left > 0
            && let Some(found) = self.proceed(pos, k)?
        {
            return Ok(Some(found));
        }
        if let Some(context) = context {
            let failed = Failed {
                first: (self.base + settled) as u64,
                up_to: self.base + last,
                arrivals: self.arrivals_since(&arrived),
            };
            self.memory.learn(Key::Ends { id: *id, context }, failed);
        }
        self.dropped = dropped;
        Ok(None)
    }

    fn doubt(&mut self, pos: usize, k: &Cont<'_, '_>) -> Found {
        self.dropped = true;
        let found = self.proceed(pos, k)?;
        self.dropped = false;
        Ok(found)
    }

    fn exists(&mut self, node: &Node, pos: usize) -> Result<bool, Bail> {
        if let Node::Alt(alt) = node {
            return self.any_exists(&alt.branches, alt.candidates(self.byte(pos)), pos);
        }
        Ok(self.alone(node, pos, &Cont::Done)?.is_some())
    }

    fn proceed(&mut self, mut pos: usize, k: &Cont<'_, '_>) -> Found {
        match k {
            Cont::Done => {
                self.finish()?;
                Ok(Some(pos))
            }
            Cont::Seq { items, next } => {
                let mut items: &[Node] = items;
                let mut states = 1;
                while let Some((first, rest)) = items.split_first() {
                    match first {
                        Node::Char(pred) => match self.step(pred, pos) {
                            Some(after) => pos = after,
                            None => return Ok(None),
                        },
                        Node::Repeat {
                            id,
                            pred,
                            lazy: false,
                            empty,
                            last_end_only: true,
                            ..
                        } => {
                            let end = self.run_end(*id, pred, pos)?;
                            if end == pos && !empty {
                                return Ok(None);
                            }
                            states = states.max(end - pos);
                            pos = end;
                        }
                        Node::Prune(boundary) => {
                            let kept = self.arrive(*boundary, std::mem::replace(&mut states, 1));
                            if !kept && !self.dropped {
                                return self.doubt(pos, &Cont::Seq { items: rest, next });
                            }
                        }
                        Node::Doubt if !self.dropped => {
                            return self.doubt(pos, &Cont::Seq { items: rest, next });
                        }
                        Node::Doubt => {}
                        Node::Behind { negative, body } => {
                            if body.iter().any(|parts| self.behind(parts, pos)) == *negative {
                                return Ok(None);
                            }
                        }
                        Node::Alt(alt) => {
                            let candidates = alt.candidates(self.byte(pos));
                            let one = candidates.is_power_of_two();
                            match alt.branches.get(candidates.trailing_zeros() as usize) {
                                None => return Ok(None),
                                Some(Node::Null) if one => {}
                                Some(Node::Seq(branch)) if one && rest.is_empty() => {
                                    items = branch;
                                    continue;
                                }
                                _ => {
                                    return self.node(first, pos, &Cont::Seq { items: rest, next });
                                }
                            }
                        }
                        _ => return self.node(first, pos, &Cont::Seq { items: rest, next }),
                    }
                    items = rest;
                }
                self.proceed(pos, next)
            }
            Cont::Capture { group, start, next } => {
                let new = slot(*start, pos).ok_or(Bail::Stopped)?;
                let slot = self.slots.get_mut(*group).ok_or(Bail::Stopped)?;
                let old = slot.replace(new);
                let out = self.proceed(pos, next)?;
                if out.is_none()
                    && let Some(slot) = self.slots.get_mut(*group)
                {
                    *slot = old;
                }
                Ok(out)
            }
            Cont::Pass(one) => {
                if self.dropped {
                    return Err(Bail::Fork);
                }
                let state = (pos, self.slots);
                let mut one = one.borrow_mut();
                if one.is_some_and(|found| found != state) {
                    return Err(Bail::Fork);
                }
                *one = Some(state);
                Ok(None)
            }
            Cont::Head { ends, .. } => {
                ends.borrow_mut().push(pos);
                Ok(None)
            }
        }
    }
}
