use std::cell::RefCell;

use super::super::characters::is_word_char;
use super::super::match_set::{MAX_EXEC_DEPTH, MAX_EXEC_STACK, SIZE_LIMIT, stack_address};
use super::super::{Limit, LineMemory, LongRun, LoopPass, RegexMatch};
use super::{GENERAL_PASS, GROUPS, Node, Pred, Program};

type Slots = [Option<(u32, u32)>; GROUPS];

fn slot(start: usize, end: usize) -> Option<(u32, u32)> {
    Some((u32::try_from(start).ok()?, u32::try_from(end - start).ok()?))
}

const MAX_TRIES: usize = 1 << 16;
const _: () = assert!(MAX_TRIES > SIZE_LIMIT);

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
        let mut run = Run {
            input,
            base,
            after_lookback: self
                .lookback
                .and_then(|n| input.char_indices().nth(n))
                .map_or(usize::MAX, |(offset, _)| offset),
            slots: [None; GROUPS],
            tries: 0,
            steps: 0,
            limit: Limit::new(max_steps, memory.deadline),
            depth: 0,
            stack_base: stack_address(),
            memory,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Bail;

type Found = Result<Option<usize>, Bail>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    All,
    EachBlock,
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
    fn ends_the_pattern(&self) -> bool {
        let mut k = self;
        loop {
            k = match k {
                Cont::Done => return true,
                Cont::Pass(_) => return false,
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
    slots: Slots,
    tries: usize,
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

    fn set_search_keeps_state(&self) -> Result<(), Bail> {
        if self.tries >= SIZE_LIMIT {
            return Err(Bail);
        }
        Ok(())
    }

    fn fails_for_later_starts(&self, pos: usize, k: &Cont<'_, '_>) -> bool {
        pos >= self.after_lookback && k.ends_the_pattern()
    }

    fn settled(&self, pos: usize) -> usize {
        pos.max(self.after_lookback.min(self.input.len()))
    }

    fn long_run(&mut self, id: usize) -> &mut LongRun {
        let runs = &mut self.memory.long_runs;
        let i = runs.iter().position(|run| run.repeat_id == id);
        let i = i.unwrap_or_else(|| {
            runs.push(LongRun {
                repeat_id: id,
                ..LongRun::default()
            });
            runs.len() - 1
        });
        &mut runs[i]
    }

    /// The set search runs `body` with sets of its own, so `body` has tries of
    /// its own.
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
            Node::Loop { lazy: true, .. } => self.lazy_loop(node, pos, k),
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
                Ok(false)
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
            return Err(Bail);
        };
        let (keep, wanted) = if *last_end_only {
            (1, Ends::EachBlock)
        } else {
            (SIZE_LIMIT, Ends::All)
        };
        let saved = self.slots;
        let mut last = None;
        let mut before = Vec::new();
        let mut blocks = Vec::new();
        let mut count = 0;
        let mut known = 0;
        let mut block = (self.base + pos) / LOOP_BLOCK;
        self.passes(node, pos, wanted, &mut |run, end| {
            let line_end = run.base + end;
            if line_end / LOOP_BLOCK != block {
                block = line_end / LOOP_BLOCK;
                if let Some(loop_id) = *id
                    && run.fails_for_later_starts(end, k)
                {
                    let pass = LoopPass {
                        loop_id,
                        end: line_end,
                    };
                    if let Some(ends) = run.memory.failed_loops.get(&pass) {
                        known = *ends;
                        return Ok(true);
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
            Ok(false)
        })?;
        self.tries += known.min(SIZE_LIMIT);
        let ends = last.into_iter().chain(before.into_iter().rev());
        for (end, slots) in ends.take(keep.saturating_sub(known)) {
            self.try_choice()?;
            self.slots = slots;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
        }
        self.slots = saved;
        for (pass, earlier) in blocks {
            self.memory
                .failed_loops
                .insert(pass, known + count - earlier);
        }
        Ok(None)
    }

    fn lazy_loop(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let saved = self.slots;
        let mut found = None;
        let mut left = SIZE_LIMIT;
        self.passes(node, pos, Ends::All, &mut |run, end| {
            run.try_choice()?;
            found = run.proceed(end, k)?;
            left -= 1;
            Ok(found.is_some() || left == 0)
        })?;
        if found.is_none() {
            self.slots = saved;
        }
        Ok(found)
    }

    fn passes(
        &mut self,
        node: &Node,
        pos: usize,
        ends: Ends,
        each: &mut dyn FnMut(&mut Self, usize) -> Result<bool, Bail>,
    ) -> Result<(), Bail> {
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
                    *group = Some(slot(last, pos).ok_or(Bail)?);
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
            if each(self, pos)? {
                return Ok(());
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

    fn run_end(&mut self, id: usize, pred: &Pred, pos: usize) -> Result<usize, Bail> {
        let at = self.base + pos;
        let mut runs = self.memory.long_runs.iter();
        if let Some(run) = runs.find(|run| run.repeat_id == id)
            && (run.start..run.end).contains(&at)
        {
            return Ok(run.end - self.base);
        }
        let mut end = pos;
        while let Some(after) = self.step(pred, end) {
            end = after;
        }
        self.charge(end - pos)?;
        if end - pos > LONG_RUN {
            *self.long_run(id) = LongRun {
                repeat_id: id,
                start: at,
                end: self.base + end,
                ..LongRun::default()
            };
        }
        Ok(end)
    }

    fn lazy_repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat {
            id, pred, empty, ..
        } = node
        else {
            return Err(Bail);
        };
        if *empty && let Some(found) = self.proceed(pos, k)? {
            return Ok(Some(found));
        }
        let (mut from, mut end) = (self.base + self.settled(pos), pos);
        let mut count = 0;
        while count < SIZE_LIMIT
            && let Some(after) = self.step(pred, end)
        {
            end = after;
            count += 1;
            self.charge(1)?;
            self.try_choice()?;
            if let Some(found) = self.proceed(end, k)? {
                return Ok(Some(found));
            }
            if count == LONG_RUN && self.fails_for_later_starts(end, k) {
                let run = *self.long_run(*id);
                if (run.fails_after..run.fails_up_to).contains(&(self.base + end)) {
                    from = from.min(run.fails_after);
                    let skipped = self.input.get(end..run.fails_up_to - self.base);
                    let skipped = skipped.map_or(0, |text| text.chars().count());
                    count += skipped;
                    self.tries += skipped;
                    end = run.fails_up_to - self.base;
                }
            }
        }
        let to = self.base + end;
        if from + LONG_RUN <= to && self.fails_for_later_starts(end, k) {
            let run = self.long_run(*id);
            (run.fails_after, run.fails_up_to) = (from, to);
        }
        Ok(None)
    }

    fn repeat(&mut self, node: &Node, pos: usize, k: &Cont<'_, '_>) -> Found {
        let Node::Repeat {
            id, pred, empty, ..
        } = node
        else {
            return Err(Bail);
        };
        let last = self.run_end(*id, pred, pos)?;
        let settled = self.settled(pos);
        let long = last.saturating_sub(settled) > LONG_RUN && k.ends_the_pattern();
        let mut end = last;
        let mut left = SIZE_LIMIT;
        if long {
            let run = *self.long_run(*id);
            if self.base + last == run.fails_up_to {
                end = settled.max(run.fails_after.saturating_sub(self.base));
                let skipped = self.input.get(end..last).unwrap_or("");
                let skipped = match skipped.len() / 4 {
                    0..SIZE_LIMIT if end > pos || *empty => skipped.chars().count(),
                    _ => SIZE_LIMIT,
                };
                self.tries += skipped;
                left = left.saturating_sub(skipped);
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
        if long {
            let (from, to) = (self.base + settled, self.base + last);
            let run = self.long_run(*id);
            (run.fails_after, run.fails_up_to) = (from, to);
        }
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
                self.set_search_keeps_state()?;
                Ok(Some(pos))
            }
            Cont::Seq { items, next } => {
                let mut items: &[Node] = items;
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
                        } => {
                            let end = self.run_end(*id, pred, pos)?;
                            if end == pos && !empty {
                                return Ok(None);
                            }
                            pos = end;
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
                self.set_search_keeps_state()?;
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
