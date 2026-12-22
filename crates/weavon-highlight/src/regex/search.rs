#[cfg(test)]
use std::cell::Cell;
use std::collections::HashSet;

use super::compile::children;
use super::match_set::{
    Abort, MAX_EXEC_DEPTH, MAX_EXEC_STACK, Match, Matcher, SIZE_LIMIT, dedup, single,
    stack_address, state_key,
};
use super::{CharPred, Direction, FirstChars, MAX_FIRST_DEPTH, Regex, first_chars};

/// The rest of the pattern after a node, for the ordered search.
pub(super) enum Cont<'r, 'k> {
    /// The end of the pattern: the state is the match.
    Done,
    /// The items of a sequence from `index` on, then `next`.
    Seq {
        items: &'r [Regex],
        index: usize,
        next: &'k Cont<'r, 'k>,
    },
    /// The end of an alternation, then `next`.
    AltEnd { node: usize, next: &'k Cont<'r, 'k> },
}

/// Whether the ordered search gives the match of the set search for `re`.
///
/// The set search computes all states of a node at once and takes the
/// first final state in path order. The ordered search follows one state at
/// a time in path order and stops at the first final state. Both agree
/// when no repetition outside a capture, an assertion or a possessive
/// group can receive more than one state: a repetition shares its seen
/// states between its entry states, which the ordered search cannot see.
/// The ordered search copies the other set effects: the size limit of a
/// sequence and the duplicate removal of an alternation.
pub(crate) fn ordered_search_applies(re: &Regex) -> bool {
    spine_output(re, true, 0).is_some()
}

/// The ordered search walks the spine: sequences, alternations and
/// repetitions outside captures, assertions and possessive groups. Returns
/// whether the node gives at most one state, or `None` when a repetition
/// can receive more than one state.
fn spine_output(re: &Regex, single_in: bool, depth: usize) -> Option<bool> {
    if depth > MAX_FIRST_DEPTH {
        return None;
    }
    match re {
        Regex::MatchConcat(items) => items
            .iter()
            .try_fold(single_in, |s, r| spine_output(r, s, depth + 1)),
        Regex::MatchAlt(a, b) => {
            let sa = spine_output(a, single_in, depth + 1)?;
            let sb = spine_output(b, single_in, depth + 1)?;
            Some(single_in && sa && sb && disjoint(a, b))
        }
        Regex::MatchSome(_) => single_in.then_some(false),
        Regex::Lazy(inner) => spine_output(inner, single_in, depth + 1),
        Regex::MatchCapture(_, r) => {
            Some(single_in && spine_output(r, true, depth + 1) == Some(true))
        }
        Regex::Subroutine(_) => Some(false),
        Regex::MatchAnyChar
        | Regex::MatchDynamic(_)
        | Regex::MatchChar(_)
        | Regex::MatchCaptured(..)
        | Regex::AssertWordBoundary
        | Regex::AssertBeginning
        | Regex::AssertEnd
        | Regex::AssertPositive(..)
        | Regex::AssertNegative(..)
        | Regex::Possessive(_)
        | Regex::MatchNull => Some(single_in),
    }
}

/// True when no character can start a match of both patterns, so that at
/// most one of them matches at an offset.
pub(super) fn disjoint(a: &Regex, b: &Regex) -> bool {
    let (Some(fa), Some(fb)) = (first_chars(a), first_chars(b)) else {
        return false;
    };
    let literals = |f: &FirstChars| -> Option<Vec<char>> {
        f.preds
            .iter()
            .map(|p| match p {
                CharPred::Is(x) => char::from_u32(*x),
                _ => None,
            })
            .collect()
    };
    let apart = |lits: Vec<char>, other: &FirstChars| lits.iter().all(|c| !other.allows(*c));
    literals(&fa).is_some_and(|l| apart(l, &fb)) || literals(&fb).is_some_and(|l| apart(l, &fa))
}

/// `Ok(None)` is no match; `Err` sends the call back to the set search.
pub(super) type Found = Result<Option<Match>, Abort>;

impl<'r> Matcher<'_> {
    /// The ordered search: the first final state of `re` and then `k`,
    /// from the single state `m`. Only for a pattern where
    /// [`ordered_search_applies`] holds.
    pub(super) fn search(&mut self, re: &'r Regex, m: Match, k: &Cont<'r, '_>) -> Found {
        self.steps = self.steps.saturating_add(1);
        let stack = self.stack_base.abs_diff(stack_address());
        #[cfg(test)]
        {
            self.peak_stack = self.peak_stack.max(stack);
        }
        if self.limit.is_over(self.steps) || self.depth >= MAX_EXEC_DEPTH || stack > MAX_EXEC_STACK
        {
            return Err(Abort);
        }
        self.depth += 1;
        let out = match re {
            Regex::MatchConcat(items) => self.proceed(
                m,
                &Cont::Seq {
                    items,
                    index: 0,
                    next: k,
                },
            ),
            Regex::MatchAlt(a, b) => self.search_alt(re, a, b, m, k),
            Regex::MatchSome(body) => self.search_repeat(body, false, m, k),
            Regex::Lazy(inner) => match inner.as_ref() {
                Regex::MatchSome(body) => self.search_repeat(body, true, m, k),
                other => self.search(other, m, k),
            },
            other => self.search_node(other, m, k),
        };
        self.depth -= 1;
        out
    }

    fn proceed(&mut self, m: Match, k: &Cont<'r, '_>) -> Found {
        match k {
            Cont::Done => Ok(Some(m)),
            Cont::Seq { items, index, next } => match items.get(*index) {
                None => self.proceed(m, next),
                Some(item) => {
                    if *index > 0 {
                        let n = self
                            .boundary_counts
                            .entry((items.as_ptr() as usize, *index))
                            .or_insert(0);
                        *n += 1;
                        if *n > SIZE_LIMIT {
                            return Ok(None);
                        }
                    }
                    let rest = Cont::Seq {
                        items,
                        index: index + 1,
                        next,
                    };
                    self.search(item, m, &rest)
                }
            },
            Cont::AltEnd { node, next } => {
                if self
                    .alt_seen
                    .entry(*node)
                    .or_default()
                    .insert(state_key(&m))
                {
                    self.proceed(m, next)
                } else {
                    Ok(None)
                }
            }
        }
    }

    #[inline(never)]
    fn search_alt(
        &mut self,
        re: &Regex,
        a: &'r Regex,
        b: &'r Regex,
        m: Match,
        k: &Cont<'r, '_>,
    ) -> Found {
        let end = Cont::AltEnd {
            node: std::ptr::from_ref(re) as usize,
            next: k,
        };
        let mut left = m.clone();
        left.path.push(false);
        if let Some(found) = self.search(a, left, &end)? {
            return Ok(Some(found));
        }
        let mut right = m;
        right.path.push(true);
        self.search(b, right, &end)
    }

    /// A node that the set search runs on the single state `m`.
    #[inline(never)]
    fn search_node(&mut self, re: &'r Regex, m: Match, k: &Cont<'r, '_>) -> Found {
        if one_char(re) {
            return match self.exec_char_forward(re, m)? {
                Some(state) => self.proceed(state, k),
                None => Ok(None),
            };
        }
        for state in self.exec(Direction::Forward, re, single(m))? {
            if let Some(found) = self.proceed(state, k)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// One step of a repetition: the state after the body, or `Err` when
    /// the body gives more than one state.
    fn body_step(&mut self, body: &Regex, m: Match) -> Result<Option<Match>, Abort> {
        if one_char(body) {
            return self.exec_char_forward(body, m);
        }
        let mut out = dedup(self.exec(Direction::Forward, body, single(m))?).into_iter();
        let first = out.next();
        if out.next().is_some() {
            return Err(Abort);
        }
        Ok(first)
    }

    /// A repetition with one entry state, as `some_loop` computes it: the
    /// chain of states after 1, 2, ... iterations, each with the stop bit.
    /// A lazy loop prefers fewer iterations, a greedy loop more.
    #[inline(never)]
    fn search_repeat(&mut self, body: &Regex, lazy: bool, m: Match, k: &Cont<'r, '_>) -> Found {
        let (cont, stop) = (lazy, !lazy);
        let Some(first) = self.body_step(body, m)? else {
            return Ok(None);
        };
        // A body of one character always moves the offset, so no state of
        // the chain repeats.
        let progress = one_char(body);
        let mut seen = HashSet::new();
        if !progress {
            seen.insert(state_key(&first));
        }
        if lazy {
            let mut current = first;
            loop {
                let mut out = current.clone();
                out.path.push(stop);
                if let Some(found) = self.proceed(out, k)? {
                    return Ok(Some(found));
                }
                current.path.push(cont);
                match self.body_step(body, current)? {
                    Some(next) if progress || seen.insert(state_key(&next)) => current = next,
                    _ => return Ok(None),
                }
            }
        }
        let mut chain = vec![first];
        while let Some(last) = chain.last() {
            let mut next = last.clone();
            next.path.push(cont);
            match self.body_step(body, next)? {
                Some(n) if progress || seen.insert(state_key(&n)) => chain.push(n),
                _ => break,
            }
        }
        for mut out in chain.into_iter().rev() {
            out.path.push(stop);
            if let Some(found) = self.proceed(out, k)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

/// True for a node that consumes exactly one character.
fn one_char(re: &Regex) -> bool {
    matches!(re, Regex::MatchChar(_) | Regex::MatchAnyChar)
}

/// The rest of the body of an assertion after a node, for the probe.
enum Rest<'r, 'k> {
    /// The end of the body.
    End,
    /// The items of a sequence from `index` on, then `next`.
    Seq {
        items: &'r [Regex],
        index: usize,
        next: &'k Rest<'r, 'k>,
    },
    /// The end of a pass of a repetition of `body` that started at
    /// `entry`, then `next`.
    Pass {
        body: &'r Regex,
        entry: usize,
        next: &'k Rest<'r, 'k>,
    },
}

/// Whether the probe can prove that a pattern, or the body of an assertion,
/// has no match.
///
/// The probe follows each way through the pattern and looks only at
/// offsets. It ignores the paths, the captures, the size limit and the
/// duplicate removal of the set search. It lets `^`, `\b`, each
/// look-behind and each negative look-ahead pass, so that its answer for
/// an offset of the line does not change with the start of the call. A
/// positive look-ahead passes when the probe can match its body. Each
/// state of the set search is thus a state of the probe: when the probe
/// reaches no end, the set search gives the empty set. The reverse does
/// not hold, so a pattern that the probe can match goes to the ordered
/// search or the set search.
///
/// A back-reference, a subroutine call and `%N` consume text that the
/// offsets alone do not give, so the probe does not apply to them.
pub(crate) fn probe_applies(re: &Regex) -> bool {
    probe_applies_at(re, 0)
}

fn probe_applies_at(re: &Regex, depth: usize) -> bool {
    if depth > MAX_FIRST_DEPTH {
        return false;
    }
    let mut node = re;
    while let Regex::MatchAlt(a, b) = node {
        if !probe_applies_at(a, depth + 1) {
            return false;
        }
        node = b;
    }
    match node {
        Regex::MatchCaptured(..) | Regex::Subroutine(_) | Regex::MatchDynamic(_) => false,
        Regex::AssertPositive(..) | Regex::AssertNegative(..) => true,
        other => children(other)
            .iter()
            .all(|r| probe_applies_at(r, depth + 1)),
    }
}

#[cfg(test)]
thread_local! {
    /// When set, the set search checks each "no match" of the probe:
    /// (answers checked, answers that the set search contradicts).
    static PROBE_CHECK: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// Runs `f` with the check of the probe on, and returns its result with
/// the number of probe answers that the set search checked and the number
/// that it contradicted.
#[cfg(test)]
pub(crate) fn with_probe_check<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    let before = PROBE_CHECK.replace(Some((0, 0)));
    let out = f();
    let (checked, wrong) = PROBE_CHECK.replace(before).unwrap_or((0, 0));
    if let Some((outer_checked, outer_wrong)) = before {
        PROBE_CHECK.set(Some((outer_checked + checked, outer_wrong + wrong)));
    }
    (out, checked, wrong)
}

impl Matcher<'_> {
    /// True when the probe proves that the assertion body `body` has no
    /// match from the state `m` (see [`probe_applies`]).
    pub(super) fn cannot_match(&mut self, dir: Direction, body: &Regex, m: &Match) -> bool {
        dir == Direction::Forward && self.probe_applies_to(body) && self.probe(dir, body, m)
    }

    /// [`probe_applies`] for the body of an assertion, computed one time
    /// for each call.
    fn probe_applies_to(&mut self, body: &Regex) -> bool {
        let id = std::ptr::from_ref(body) as usize;
        match self.probe_bodies.get(&id) {
            Some(applies) => *applies,
            None => {
                let applies = probe_applies(body);
                self.probe_bodies.insert(id, applies);
                applies
            }
        }
    }

    /// Forgets the dead ends that the probe added after the log had
    /// `mark` entries. A dead end is certain only when the probe that
    /// found it fails: a pass that consumed nothing was not followed
    /// again, because the pass in progress follows the same states.
    fn forget_from(&mut self, mark: usize) {
        for key in self.probe_log.drain(mark..) {
            self.dead_ends.remove(&key);
        }
    }

    /// True when the probe proves that `re` has no match from the state
    /// `m`. Only for a pattern where [`probe_applies`] holds. The memory
    /// of dead ends keeps a scan of the same text from each start position
    /// linear.
    pub(super) fn probe(&mut self, dir: Direction, re: &Regex, m: &Match) -> bool {
        self.probe_log.clear();
        let depth = self.depth;
        let dead = matches!(self.reach(re, m.offset, &Rest::End), Ok(false));
        self.depth = depth;
        if !dead {
            self.forget_from(0);
        }
        #[cfg(test)]
        if dead && let Some((checked, wrong)) = PROBE_CHECK.get() {
            let steps = self.steps;
            let found = self.exec(dir, re, single(m.clone()));
            self.steps = steps;
            self.depth = depth;
            if let Ok(ms) = found {
                PROBE_CHECK.set(Some((checked + 1, wrong + usize::from(!ms.is_empty()))));
            }
        }
        let _ = dir;
        dead
    }

    /// Whether a state at `offset` can pass `re` and then `k`. `Err` when
    /// the budget, the depth bound or the stack bound stops the probe.
    fn reach<'r>(&mut self, re: &'r Regex, offset: usize, k: &Rest<'r, '_>) -> Result<bool, Abort> {
        self.steps = self.steps.saturating_add(1);
        let stack = self.stack_base.abs_diff(stack_address());
        #[cfg(test)]
        {
            self.peak_stack = self.peak_stack.max(stack);
        }
        if self.limit.is_over(self.steps) || self.depth >= MAX_EXEC_DEPTH || stack > MAX_EXEC_STACK
        {
            return Err(Abort);
        }
        self.depth += 1;
        let out = self.reach_node(re, offset, k);
        self.depth -= 1;
        out
    }

    fn reach_node<'r>(
        &mut self,
        re: &'r Regex,
        offset: usize,
        k: &Rest<'r, '_>,
    ) -> Result<bool, Abort> {
        let after_char =
            |this: &Self, f: &dyn Fn(char) -> bool| this.step_char(Direction::Forward, offset, f);
        let next = match re {
            Regex::AssertPositive(Direction::Forward, body) if self.probe_applies_to(body) => {
                let mark = self.probe_log.len();
                if !self.reach(body, offset, &Rest::End)? {
                    return Ok(false);
                }
                self.forget_from(mark);
                Some(offset)
            }
            Regex::MatchNull
            | Regex::AssertBeginning
            | Regex::AssertWordBoundary
            | Regex::AssertPositive(..)
            | Regex::AssertNegative(..) => Some(offset),
            Regex::MatchAnyChar => after_char(self, &|_| true),
            Regex::MatchChar(p) => after_char(self, &|c| p.matches(c)),
            Regex::AssertEnd => (offset == self.input.len()).then_some(offset),
            Regex::MatchConcat(items) => {
                let rest = Rest::Seq {
                    items,
                    index: 0,
                    next: k,
                };
                return self.resume(offset, &rest);
            }
            Regex::MatchAlt(..) => {
                let mut node = re;
                while let Regex::MatchAlt(a, b) = node {
                    if self.reach(a, offset, k)? {
                        return Ok(true);
                    }
                    node = b;
                }
                return self.reach(node, offset, k);
            }
            Regex::MatchSome(body) => return self.reach_repeat(body, offset, k),
            Regex::Lazy(inner) => {
                return match inner.as_ref() {
                    Regex::MatchSome(body) => self.reach_repeat(body, offset, k),
                    other => self.reach(other, offset, k),
                };
            }
            Regex::MatchCapture(_, r) | Regex::Possessive(r) => return self.reach(r, offset, k),
            Regex::MatchCaptured(..) | Regex::Subroutine(_) | Regex::MatchDynamic(_) => {
                return Err(Abort);
            }
        };
        match next {
            Some(offset) => self.resume(offset, k),
            None => Ok(false),
        }
    }

    fn resume<'r>(&mut self, offset: usize, k: &Rest<'r, '_>) -> Result<bool, Abort> {
        match k {
            Rest::End => Ok(true),
            Rest::Seq { items, index, next } => match items.get(*index) {
                None => self.resume(offset, next),
                Some(item) => {
                    let rest = Rest::Seq {
                        items,
                        index: index + 1,
                        next,
                    };
                    self.reach(item, offset, &rest)
                }
            },
            Rest::Pass { body, entry, next } => {
                let key = (
                    std::ptr::from_ref::<Regex>(body) as usize,
                    self.base + offset,
                );
                if self.dead_ends.contains(&key) {
                    return Ok(false);
                }
                if self.resume(offset, next)? {
                    return Ok(true);
                }
                // A pass that consumed nothing leads to the states of the
                // pass in progress again.
                if offset != *entry {
                    let again = Rest::Pass {
                        body,
                        entry: offset,
                        next,
                    };
                    if self.reach(body, offset, &again)? {
                        return Ok(true);
                    }
                }
                self.dead_ends.insert(key);
                self.probe_log.push(key);
                Ok(false)
            }
        }
    }

    fn reach_repeat<'r>(
        &mut self,
        body: &'r Regex,
        offset: usize,
        k: &Rest<'r, '_>,
    ) -> Result<bool, Abort> {
        let test: &dyn Fn(char) -> bool = match body {
            Regex::MatchChar(p) => &|c| p.matches(c),
            Regex::MatchAnyChar => &|_| true,
            _ => {
                let pass = Rest::Pass {
                    body,
                    entry: offset,
                    next: k,
                };
                return self.reach(body, offset, &pass);
            }
        };
        // A repetition of one character test runs in a loop, so that a
        // long run of characters does not use the stack. The shortest pass
        // comes first, so that a match near the start ends the scan. The
        // run stops at a dead end: no longer pass has a match from there.
        let id = std::ptr::from_ref(body) as usize;
        let mut end = offset;
        while let Some(next) = self.step_char(Direction::Forward, end, test) {
            if self.dead_ends.contains(&(id, self.base + next)) {
                break;
            }
            end = next;
            self.steps = self.steps.saturating_add(1);
            if self.limit.is_over(self.steps) {
                return Err(Abort);
            }
            if self.resume(end, k)? {
                return Ok(true);
            }
        }
        let passed = self.input.get(offset..end).unwrap_or("");
        for (at, c) in passed.char_indices() {
            let key = (id, self.base + offset + at + c.len_utf8());
            self.dead_ends.insert(key);
            self.probe_log.push(key);
        }
        Ok(false)
    }
}
