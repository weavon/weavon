use std::cell::RefCell;

use super::super::characters::is_word_char;
use super::super::match_set::{MAX_EXEC_DEPTH, MAX_EXEC_STACK, SIZE_LIMIT, stack_address};
use super::super::{
    Arrivals, FailedEnds, FailedRun, Limit, LineMemory, LongRun, LoopPass, RegexMatch,
};
use super::{GENERAL_PASS, GROUPS, Node, Pred, Program};

type Slots = [Option<(u32, u32)>; GROUPS];

fn slot(start: usize, end: usize) -> Option<(u32, u32)> {
    Some((u32::try_from(start).ok()?, u32::try_from(end - start).ok()?))
}

/// The most tries of a call. The calls that need more share an allowance of
/// [`LONG_TRIES_PER_BYTE`] for each byte of the line, because a match of a
/// long text needs a try for each of its parts.
const MAX_TRIES: usize = 1 << 16;
const LONG_TRIES_PER_BYTE: usize = 16;

const MAX_CONTEXTS: usize = 64;
const MAX_CONTEXT_TEXT: usize = 64;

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
            tries: 0,
            max_tries: MAX_TRIES + allowance.saturating_sub(memory.long_tries),
            steps: 0,
            limit: Limit::new(max_steps, memory.deadline),
            depth: 0,
            stack_base: stack_address(),
            memory,
        };
        let found = run.node(&self.root, 0, &Cont::Done).and_then(|end| {
            if end.is_some() && !self.exact {
                return Err(Bail::Unsure);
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
    /// A limit stopped the search, or a loop pass can end in two states.
    Stopped,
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
}

impl Cont<'_, '_> {
    /// True when only the position and the texts of the groups in `reads`
    /// decide whether the rest of the pattern matches.
    fn ends_the_pattern(&self, reads: &[usize]) -> bool {
        let mut k = self;
        loop {
            k = match k {
                Cont::Done => return true,
                Cont::Pass(_) => return false,
                Cont::Capture { group, .. } if reads.contains(group) => return false,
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
                *arrived -= before;
            }
        }
        since
    }

    /// The index in [`LineMemory::contexts`] of the group texts that the rest
    /// of the pattern reads. `None` when a failure at `pos` is possibly not
    /// one for a later start of the search, or when a limit is reached.
    fn context_of_failure(&mut self, pos: usize, k: &Cont<'_, '_>) -> Option<usize> {
        if pos < self.after_lookback || !k.ends_the_pattern(self.reads) {
            return None;
        }
        if self.reads.is_empty() {
            return Some(0);
        }
        let mut texts = [None; GROUPS];
        for (text, group) in texts.iter_mut().zip(self.reads) {
            if let Some((start, len)) = self.slots.get(*group)? {
                let start = *start as usize;
                let read = self.input.get(start..start + *len as usize)?;
                if read.len() > MAX_CONTEXT_TEXT {
                    return None;
                }
                *text = Some(read);
            }
        }
        let texts = texts.get(..self.reads.len())?;
        let contexts = &mut self.memory.contexts;
        let known = contexts
            .iter()
            .position(|known| known.iter().map(Option::as_deref).eq(texts.iter().copied()));
        if known.is_some() || contexts.len() >= MAX_CONTEXTS {
            return known;
        }
        contexts.push(texts.iter().map(|text| text.map(Box::from)).collect());
        Some(contexts.len() - 1)
    }

    fn settled(&self, pos: usize) -> usize {
        pos.max(self.after_lookback.min(self.input.len()))
    }

    fn failed_run(&mut self, repeat_id: usize, context: usize) -> &mut FailedRun {
        let runs = &mut self.memory.failed_runs;
        let i = runs
            .iter()
            .position(|run| run.repeat_id == repeat_id && run.context == context);
        let i = i.unwrap_or_else(|| {
            runs.push(FailedRun {
                repeat_id,
                context,
                ..FailedRun::default()
            });
            runs.len() - 1
        });
        &mut runs[i]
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
        if !any_order {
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
                }
                Ok(None)
            }
            Node::Repeat { lazy: true, .. } => self.lazy_repeat(node, pos, k),
            Node::Repeat { .. } => self.repeat(node, pos, k),
            Node::Loop { lazy: true, .. }
            | Node::Loop {
                any_order: true,
                last_end_only: false,
                ..
            } => self.lazy_loop(node, pos, k),
            Node::Loop { .. } => self.greedy_loop(node, pos, k),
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
            Node::Prune(_) => {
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
            self.passes(body, pos, Ends::EachBlock, &mut |_, end| {
                last = Some(end);
                Ok(Next::Pass)
            })?;
            last
        } else {
            self.alone(body, pos, &Cont::Done)?
        };
        Ok(found.or(optional.then_some(pos)))
    }

    fn greedy_loop(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Loop {
            id, last_end_only, ..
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
                if let Some(loop_id) = *id
                    && let Some(context) = run.context_of_failure(end, k)
                {
                    let pass = LoopPass {
                        loop_id,
                        context,
                        end: line_end,
                    };
                    known = run.memory.failed_loops.get(&pass).copied();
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
            failed.ends
        });
        let furthest = last.map_or(pos, |(end, _)| end);
        let ends = last.into_iter().chain(before.into_iter().rev());
        for (end, slots) in ends.take(keep.saturating_sub(known)) {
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
            let failed = FailedEnds {
                ends,
                up_to: self.base + furthest,
                arrivals,
            };
            self.memory.failed_loops.insert(pass, failed);
        }
        Ok(None)
    }

    fn lazy_loop(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Loop { id, any_order, .. } = node else {
            return Ok(None);
        };
        let saved = self.slots;
        let arrived = self.arrivals;
        let (keep, dropped) = self.enter(*any_order, self.input.len() - pos);
        let mut found = None;
        let mut blocks = Vec::new();
        let mut count = 0;
        let mut up_to = pos;
        let mut block = (self.base + pos) / LOOP_BLOCK;
        self.passes(node, pos, Ends::All, &mut |run, end| {
            let line_end = run.base + end;
            if line_end / LOOP_BLOCK != block {
                block = line_end / LOOP_BLOCK;
                if let Some(loop_id) = *id
                    && let Some(context) = run.context_of_failure(end, k)
                {
                    let pass = LoopPass {
                        loop_id,
                        context,
                        end: line_end,
                    };
                    let known = run.memory.failed_loops.get(&pass).copied();
                    blocks.push((pass, count));
                    if let Some(failed) = known {
                        run.add_arrivals(&failed.arrivals);
                        count += failed.ends;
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
            let failed = FailedEnds {
                ends: count - earlier,
                up_to: self.base + up_to,
                arrivals,
            };
            self.memory.failed_loops.insert(pass, failed);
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
        let Node::Loop { body, tests, .. } = node else {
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
                let one = RefCell::new(None);
                self.alone(body, pos, &Cont::Pass(&one))?;
                match one.into_inner() {
                    Some(next) if first || next != (pos, self.slots) => {
                        (pos, self.slots) = next;
                    }
                    _ => return Ok(()),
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

    fn run_end(&mut self, repeat_id: usize, pred: &Pred, pos: usize) -> Result<usize, Bail> {
        let start = self.base + pos;
        let runs = &self.memory.long_runs;
        let known = runs.iter().position(|run| run.repeat_id == repeat_id);
        if let Some(run) = known.and_then(|i| runs.get(i))
            && (run.start..run.end).contains(&start)
        {
            return Ok(run.end - self.base);
        }
        let mut end = pos;
        while let Some(after) = self.step(pred, end) {
            end = after;
            self.charge(1)?;
        }
        if end - pos > LONG_RUN {
            let runs = &mut self.memory.long_runs;
            if let Some(i) = known {
                runs.swap_remove(i);
            }
            runs.push(LongRun {
                repeat_id,
                start,
                end: self.base + end,
            });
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
                && !self.memory.failed_runs.is_empty()
                && let Some(context) = self.context_of_failure(end, k)
            {
                let run = *self.failed_run(*id, context);
                if (run.after..run.up_to).contains(&(self.base + end)) {
                    from = from.min(run.after);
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
            let arrivals = self.arrivals_since(&arrived);
            let run = self.failed_run(*id, context);
            (run.after, run.up_to, run.arrivals) = (from, to, arrivals);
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
        if let Some(context) = context {
            let run = *self.failed_run(*id, context);
            if self.base + last == run.up_to {
                end = settled.max(run.after.saturating_sub(self.base));
                let skipped = self.input.get(end..last).unwrap_or("");
                left = match skipped.len() / 4 {
                    _ if *any_order => left,
                    0..SIZE_LIMIT if end > pos || *empty => {
                        left.saturating_sub(skipped.chars().count())
                    }
                    _ => 0,
                };
                self.add_arrivals(&run.arrivals);
            }
        }
        while end > pos && left > 0 {
            left -= 1;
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
            let (after, up_to) = (self.base + settled, self.base + last);
            let arrivals = self.arrivals_since(&arrived);
            let run = self.failed_run(*id, context);
            (run.after, run.up_to, run.arrivals) = (after, up_to, arrivals);
        }
        self.dropped = dropped;
        Ok(None)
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
                                self.dropped = true;
                                let found = self.proceed(pos, &Cont::Seq { items: rest, next })?;
                                self.dropped = false;
                                return Ok(found);
                            }
                        }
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
                self.finish()?;
                let state = (pos, self.slots);
                let mut one = one.borrow_mut();
                if one.is_some_and(|found| found != state) {
                    return Err(Bail::Stopped);
                }
                *one = Some(state);
                Ok(None)
            }
        }
    }
}
