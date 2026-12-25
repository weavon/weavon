use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use super::characters::{is_word_char, simple_lower};
use super::compile::mconcat;
use super::search::{Cont, ordered_search_applies, probe_applies};
use super::{CharPred, DEADLINE_STEPS, Direction, Limit, Regex, RegexMatch, Search, ordered};

/// Maximum recursion depth of the matcher, which recurses on the syntax tree
/// and on subroutine calls. A deeper recursion stops the call with no match.
pub(super) const MAX_EXEC_DEPTH: usize = 192;

/// Stack budget of one match call in bytes, a second bound after
/// [`MAX_EXEC_DEPTH`]. A match call stops with no match when its frames use
/// more stack than this, so that no pattern and no input can overflow a
/// 2 MiB thread stack, also in a debug build with larger frames.
pub(super) const MAX_EXEC_STACK: usize = 384 * 1024;

/// The matcher keeps only this many preferred matches at a time, as
/// skylighting does (its `sizeLimit`).
pub(super) const SIZE_LIMIT: usize = 2000;

/// The steps of the budget that one step of the set search costs after the
/// first [`LINE_SET_STEPS`] of a line. The set search allocates sets, so its
/// step takes the time of this many steps of the other matchers or more. A word
/// of a short line can need hundreds of steps for each byte, so the first steps
/// cost one.
const SET_STEP: usize = 16;
const LINE_SET_STEPS: usize = 1 << 20;

/// After this many steps, the caller reads the clock. So a search that stops at
/// the deadline is not a search without a match.
const LATE_STEPS: usize = DEADLINE_STEPS + 1;

const MAX_LOOP_STATES: usize = 1 << 16;
const MAX_PATH_CHOICES: usize = 1 << 18;

/// Finds a match within the work budget and returns the number of steps used.
#[cold]
#[inline(never)]
pub(crate) fn match_budgeted(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
    search: Search<'_>,
) -> (Option<RegexMatch>, usize) {
    if fails_at_first_char(re, input) {
        return (None, 1);
    }
    let mut steps = 0;
    if let Some(cell) = search.program
        && let Some(program) = ordered::program(cell, re)
        && !search.memory.stopped.contains(&program.number)
    {
        let (found, used) = program.run(input, search.max_steps, search.memory, search.base);
        steps = used.min(search.max_steps);
        match found {
            Ok(found) => return (found, steps),
            Err(ordered::Bail::Unsure) => {}
            Err(ordered::Bail::Stopped | ordered::Bail::Fork) => {
                search.memory.stopped.insert(program.number);
            }
        }
    }
    if search.memory.is_late() {
        return (None, steps.max(LATE_STEPS));
    }
    let left = search.max_steps - steps;
    let cheap = left.min(LINE_SET_STEPS.saturating_sub(search.memory.set_steps));
    let max_steps = cheap + (left - cheap) / SET_STEP;
    let memory = &mut *search.memory;
    let (found, stats) = run_match_stats(
        groups,
        re,
        input,
        Search {
            max_steps,
            memory,
            ..search
        },
    );
    let used = stats.steps.min(max_steps);
    search.memory.set_steps += used;
    let steps = steps + used + used.saturating_sub(cheap) * (SET_STEP - 1);
    if search.memory.is_late() {
        return (None, steps.max(LATE_STEPS));
    }
    (found, steps)
}

#[cfg(test)]
pub(crate) fn set_search(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
    max_steps: usize,
) -> (Option<RegexMatch>, usize) {
    let search = Search {
        max_steps,
        ordered: Some(false),
        probe: Some(false),
        program: None,
        memory: &mut super::LineMemory::default(),
        base: 0,
    };
    let (found, stats) = run_match_stats(groups, re, input, search);
    (found, stats.steps)
}

fn fails_at_first_char(re: &Regex, input: &str) -> bool {
    let mut first = re;
    while let Regex::MatchConcat(items) = first
        && let Some(item) = items.first()
    {
        first = item;
    }
    matches!(first, Regex::MatchChar(p) if !input.chars().next().is_some_and(|c| p.matches(c)))
}

pub(super) struct MatchStats {
    pub(super) steps: usize,
    #[cfg(test)]
    pub(super) peak_stack: usize,
}

pub(super) fn run_match_stats(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
    search: Search<'_>,
) -> (Option<RegexMatch>, MatchStats) {
    let Search {
        max_steps,
        ordered,
        probe,
        memory,
        base,
        ..
    } = search;
    let mut matcher = Matcher {
        input,
        groups,
        active: HashSet::new(),
        steps: 0,
        limit: Limit::with_interval(DEADLINE_STEPS / SET_STEP, max_steps, memory.deadline),
        depth: 0,
        keeps_first: true,
        stack_base: stack_address(),
        boundary_counts: HashMap::new(),
        alt_seen: HashMap::new(),
        dead_ends: &mut memory.probe,
        base,
        probe_log: Vec::new(),
        probe_bodies: HashMap::new(),
        #[cfg(test)]
        peak_stack: 0,
    };
    let start = Match {
        path: Path::root(),
        offset: 0,
        captures: Vec::new(),
    };
    let probe = probe.unwrap_or_else(|| probe_applies(re));
    let best = if probe && matcher.probe(Direction::Forward, re, &start) {
        None
    } else {
        let ordered = ordered.unwrap_or_else(|| ordered_search_applies(re));
        let ordered_result = if ordered {
            matcher.search(re, start.clone(), &Cont::Done).ok()
        } else {
            None
        };
        match ordered_result {
            Some(found) => found,
            None => {
                matcher.depth = 0;
                matcher.keeps_first = true;
                matcher
                    .exec(Direction::Forward, re, single(start))
                    .ok()
                    .and_then(|ms| ms.into_iter().next())
            }
        }
    };
    let stats = MatchStats {
        steps: matcher.steps,
        #[cfg(test)]
        peak_stack: matcher.peak_stack,
    };
    (best.map(to_result), stats)
}

fn to_result(best: Match) -> RegexMatch {
    RegexMatch {
        len: best.offset,
        captures: best
            .captures
            .into_iter()
            .map(|(k, (off, len))| (k, (off, usize::try_from(len).unwrap_or(0))))
            .collect(),
    }
}

/// A sequence of binary choices, compared as a bit string, with a proper
/// prefix before its extensions (Haskell `Path`).
///
/// A path is a node of a trie that all paths of one match call share. Equal
/// paths are the same node, because a push reuses an existing child. A clone
/// and a push are O(1); a comparison is O(log n) with skew-binary jump
/// pointers. A path with its own copy of the bits makes a loop over n
/// characters cost O(n²) time and memory.
#[derive(Clone)]
pub(super) struct Path(Rc<PathNode>);

struct PathNode {
    parent: Option<Rc<PathNode>>,
    /// An ancestor, for level-ancestor queries in O(log n) steps; `None`
    /// at the root.
    jump: Option<Rc<PathNode>>,
    depth: usize,
    bit: bool,
    /// The children for bit 0 and bit 1, if they exist.
    children: [Cell<Weak<PathNode>>; 2],
}

impl Drop for PathNode {
    /// Drops a long chain of unshared ancestors with a work list, not by
    /// recursion.
    fn drop(&mut self) {
        let mut work: Vec<Rc<PathNode>> = Vec::new();
        work.extend(self.parent.take());
        work.extend(self.jump.take());
        while let Some(rc) = work.pop() {
            if let Ok(mut node) = Rc::try_unwrap(rc) {
                work.extend(node.parent.take());
                work.extend(node.jump.take());
            }
        }
    }
}

impl PathNode {
    fn parent(&self) -> &PathNode {
        self.parent.as_deref().unwrap_or(self)
    }

    fn jump(&self) -> &PathNode {
        self.jump.as_deref().unwrap_or(self)
    }

    /// The ancestor at `depth` (at most the depth of `self`).
    fn ancestor(&self, depth: usize) -> &PathNode {
        let mut node = self;
        while node.depth > depth {
            let jump = node.jump();
            node = if jump.depth >= depth && jump.depth < node.depth {
                jump
            } else {
                node.parent()
            };
        }
        node
    }
}

impl Path {
    pub(super) fn root() -> Path {
        Path(Rc::new(PathNode {
            parent: None,
            jump: None,
            depth: 0,
            bit: false,
            children: Default::default(),
        }))
    }

    fn depth(&self) -> usize {
        self.0.depth
    }

    pub(super) fn push(&mut self, bit: bool) {
        let slot = &self.0.children[usize::from(bit)];
        let cached = slot.take();
        if let Some(child) = cached.upgrade() {
            slot.set(cached);
            *self = Path(child);
            return;
        }
        // Skew-binary jumps: the jump depth depends only on the depth.
        let parent = &self.0;
        let pj = parent.jump.clone().unwrap_or_else(|| parent.clone());
        let pjj = pj.jump.clone().unwrap_or_else(|| pj.clone());
        let jump = if parent.depth - pj.depth == pj.depth - pjj.depth {
            pjj
        } else {
            parent.clone()
        };
        let child = Rc::new(PathNode {
            parent: Some(parent.clone()),
            jump: Some(jump),
            depth: parent.depth + 1,
            bit,
            children: Default::default(),
        });
        slot.set(Rc::downgrade(&child));
        *self = Path(child);
    }
}

impl std::fmt::Debug for Path {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Path(depth {})", self.depth())
    }
}

impl PartialEq for Path {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Path {}

impl Ord for Path {
    /// Lexicographic order of the bit strings, a prefix first: the first
    /// bits below the lowest common ancestor decide.
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b): (&PathNode, &PathNode) = (&self.0, &other.0);
        if std::ptr::eq(a, b) {
            return Ordering::Equal;
        }
        let depth = a.depth.min(b.depth);
        let mut x = a.ancestor(depth);
        let mut y = b.ancestor(depth);
        if std::ptr::eq(x, y) {
            return a.depth.cmp(&b.depth);
        }
        while !std::ptr::eq(x.parent(), y.parent()) {
            let (jx, jy) = (x.jump(), y.jump());
            if std::ptr::eq(jx, jy) || jx.depth >= x.depth {
                x = x.parent();
                y = y.parent();
            } else {
                x = jx;
                y = jy;
            }
        }
        x.bit.cmp(&y.bit)
    }
}

impl PartialOrd for Path {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Group number to (offset, length), sorted by group number. The length is
/// negative for a group captured backward. The derived order equals the
/// order of Haskell's `IntMap`.
pub(super) type CaptureList = Vec<(usize, (usize, isize))>;

/// A partial match. The derived order compares the path, then the offset,
/// then the captures, as the Haskell `Ord Match` instance does.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Match {
    pub(super) path: Path,
    pub(super) offset: usize,
    captures: CaptureList,
}

/// A set of matches in the order of `Match`: a sorted vector without
/// duplicates. Most sets have one or two elements, where a vector needs
/// fewer allocations than a tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MatchSet(Vec<Match>);

impl MatchSet {
    fn new() -> MatchSet {
        MatchSet(Vec::new())
    }

    fn from_vec(mut items: Vec<Match>) -> MatchSet {
        weavon_ast::SortCold::sort_cold(items.as_mut_slice());
        items.dedup();
        MatchSet(items)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn iter(&self) -> std::slice::Iter<'_, Match> {
        self.0.iter()
    }

    fn insert(&mut self, m: Match) {
        if self.0.last().is_none_or(|last| *last < m) {
            self.0.push(m);
        } else if let Err(i) = self.0.binary_search(&m) {
            self.0.insert(i, m);
        }
    }
}

impl Extend<Match> for MatchSet {
    fn extend<I: IntoIterator<Item = Match>>(&mut self, iter: I) {
        let mut items = std::mem::take(&mut self.0);
        let before = items.len();
        items.extend(iter);
        if items.len() > before {
            *self = MatchSet::from_vec(items);
        } else {
            self.0 = items;
        }
    }
}

impl FromIterator<Match> for MatchSet {
    fn from_iter<I: IntoIterator<Item = Match>>(iter: I) -> MatchSet {
        MatchSet::from_vec(iter.into_iter().collect())
    }
}

impl IntoIterator for MatchSet {
    type Item = Match;
    type IntoIter = std::vec::IntoIter<Match>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// The work budget or the depth bound was exhausted.
pub(super) struct Abort;

pub(super) type Exec = Result<MatchSet, Abort>;

pub(super) fn single(m: Match) -> MatchSet {
    MatchSet(vec![m])
}

pub(super) fn state_key(m: &Match) -> (usize, CaptureList) {
    (m.offset, m.captures.clone())
}

fn set_capture(captures: &mut CaptureList, group: usize, value: (usize, isize)) {
    match captures.binary_search_by_key(&group, |(k, _)| *k) {
        Ok(i) => {
            if let Some(slot) = captures.get_mut(i) {
                slot.1 = value;
            }
        }
        Err(i) => captures.insert(i, (group, value)),
    }
}

fn get_capture(captures: &CaptureList, group: usize) -> Option<(usize, isize)> {
    captures
        .binary_search_by_key(&group, |(k, _)| *k)
        .ok()
        .and_then(|i| captures.get(i))
        .map(|(_, v)| *v)
}

/// Appends a choice to the path of every match. The new set must be built
/// again, because appending a bit does not keep the order.
fn add_choice(ms: &MatchSet, bit: bool) -> MatchSet {
    ms.iter()
        .map(|m| {
            let mut m = m.clone();
            m.path.push(bit);
            m
        })
        .collect()
}

fn add_choice_owned(ms: MatchSet, bit: bool) -> MatchSet {
    ms.into_iter()
        .map(|mut m| {
            m.path.push(bit);
            m
        })
        .collect()
}

/// Drops each match whose state equals the state of a preferred match.
pub(super) fn dedup(ms: MatchSet) -> MatchSet {
    if ms.len() < 2 {
        return ms;
    }
    let mut seen = HashSet::new();
    ms.into_iter()
        .filter(|m| seen.insert(state_key(m)))
        .collect()
}

/// Keeps the first [`SIZE_LIMIT`] of the states of a loop. The states of a loop
/// with one state for each pass are already in order or in reverse order.
fn keep_first(states: &mut Vec<Match>) {
    if states.is_sorted_by(|a, b| a > b) {
        states.drain(..states.len() - SIZE_LIMIT);
        return;
    }
    weavon_ast::SortCold::sort_cold(states.as_mut_slice());
    states.truncate(SIZE_LIMIT);
}

fn prune(ms: MatchSet) -> MatchSet {
    if ms.len() > SIZE_LIMIT {
        ms.into_iter().take(SIZE_LIMIT).collect()
    } else {
        ms
    }
}

fn map_offsets(ms: MatchSet, mut f: impl FnMut(&Match) -> Option<usize>) -> MatchSet {
    ms.into_iter()
        .filter_map(|mut m| {
            m.offset = f(&m)?;
            Some(m)
        })
        .collect()
}

fn ci_prefix_len(capture: &str, rest: &str) -> Option<usize> {
    let mut rest_chars = rest.chars();
    let mut len = 0;
    for c in capture.chars() {
        let d = rest_chars.next()?;
        if simple_lower(d) != simple_lower(c) {
            return None;
        }
        len += d.len_utf8();
    }
    Some(len)
}

fn ci_suffix_offset(capture: &str, input: &str, mut offset: usize) -> Option<usize> {
    for c in capture.chars().rev() {
        let d = input.get(..offset)?.chars().next_back()?;
        if simple_lower(d) != simple_lower(c) {
            return None;
        }
        offset -= d.len_utf8();
    }
    Some(offset)
}

/// `%N` without substitution: the literal text `%N`.
fn dynamic_literal(n: usize) -> Regex {
    let parts = std::iter::once('%')
        .chain(n.to_string().chars())
        .map(|c| Regex::MatchChar(CharPred::is(c)))
        .collect();
    mconcat(parts)
}

pub(super) struct Matcher<'a> {
    pub(super) input: &'a str,
    groups: &'a HashMap<usize, Regex>,
    /// The subroutine calls (group, offset) in progress; a call cannot
    /// enter itself again without progress.
    active: HashSet<(usize, usize)>,
    pub(super) steps: usize,
    pub(super) limit: Limit,
    pub(super) depth: usize,
    /// The caller of the node keeps only the first [`SIZE_LIMIT`] states.
    keeps_first: bool,
    /// The stack address at the start of the match call.
    pub(super) stack_base: usize,
    /// For the ordered search: the states that reached each item of a
    /// sequence after the first one, by (item list address, index).
    pub(super) boundary_counts: HashMap<(usize, usize), usize>,
    /// For the ordered search: the states that left each alternation, by
    /// the address of the node.
    pub(super) alt_seen: HashMap<usize, HashSet<(usize, CaptureList)>>,
    /// The memory of the probe (see [`super::LineMemory`]).
    pub(super) dead_ends: &'a mut HashSet<(usize, usize)>,
    /// The offset of the input in its line, for the keys of `dead_ends`.
    pub(super) base: usize,
    /// The dead ends that the probe in progress added.
    pub(super) probe_log: Vec<(usize, usize)>,
    /// Whether the probe applies to the body of an assertion, by address.
    pub(super) probe_bodies: HashMap<usize, bool>,
    /// The largest stack distance from `stack_base` seen so far.
    #[cfg(test)]
    pub(super) peak_stack: usize,
}

/// An address in the current stack frame. The distance between two such
/// addresses is the stack that the frames between them use.
#[inline(always)]
pub(super) fn stack_address() -> usize {
    let marker = 0u8;
    std::ptr::addr_of!(marker) as usize
}

impl Matcher<'_> {
    /// Charges the work budget, checks the depth and stack bounds, and
    /// runs one node. The arms only call helpers, which keeps the stack
    /// frame of this recursive function small.
    pub(super) fn exec(&mut self, dir: Direction, re: &Regex, ms: MatchSet) -> Exec {
        self.steps = self.steps.saturating_add(ms.len() + 1);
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
            Regex::MatchNull => Ok(ms),
            Regex::Lazy(inner) => match inner.as_ref() {
                Regex::MatchSome(r) => self.some_loop(dir, r, true, ms),
                other => self.exec(dir, other, ms),
            },
            Regex::Possessive(r) => self.possessive(dir, r, ms),
            Regex::MatchDynamic(n) => self.exec(dir, &dynamic_literal(*n), ms),
            Regex::AssertPositive(d, r) => self.positive(*d, r, ms),
            Regex::AssertNegative(d, r) => self.negative(*d, r, ms),
            Regex::MatchConcat(items) => self.concat(dir, items, ms),
            Regex::MatchAlt(..) => self.alt(dir, re, ms),
            Regex::MatchSome(r) => self.some_loop(dir, r, false, ms),
            Regex::MatchCapture(i, r) => self.capture(dir, *i, r, ms),
            Regex::Subroutine(i) => self.subroutine(dir, *i, ms),
            Regex::AssertEnd
            | Regex::AssertBeginning
            | Regex::AssertWordBoundary
            | Regex::MatchAnyChar
            | Regex::MatchChar(_)
            | Regex::MatchCaptured(..) => Ok(self.leaf(dir, re, ms)),
        };
        self.depth -= 1;
        out
    }

    /// [`Matcher::exec`] of `MatchChar` or `MatchAnyChar` forward on the
    /// single state `m`, without the sets: the same budget, the same bounds
    /// and the same result.
    pub(super) fn exec_char_forward(
        &mut self,
        re: &Regex,
        mut m: Match,
    ) -> Result<Option<Match>, Abort> {
        self.steps = self.steps.saturating_add(2);
        let stack = self.stack_base.abs_diff(stack_address());
        #[cfg(test)]
        {
            self.peak_stack = self.peak_stack.max(stack);
        }
        if self.limit.is_over(self.steps) || self.depth >= MAX_EXEC_DEPTH || stack > MAX_EXEC_STACK
        {
            return Err(Abort);
        }
        let offset = match re {
            Regex::MatchChar(p) => self.step_char(Direction::Forward, m.offset, |c| p.matches(c)),
            _ => self.step_char(Direction::Forward, m.offset, |_| true),
        };
        Ok(offset.map(|offset| {
            m.offset = offset;
            m
        }))
    }

    /// Keep the stack frame of the recursive `exec` small.
    #[inline(never)]
    fn leaf(&self, dir: Direction, re: &Regex, ms: MatchSet) -> MatchSet {
        match re {
            Regex::AssertEnd => {
                let len = self.input.len();
                ms.into_iter().filter(|m| m.offset == len).collect()
            }
            Regex::AssertBeginning => ms.into_iter().filter(|m| m.offset == 0).collect(),
            Regex::AssertWordBoundary => ms
                .into_iter()
                .filter(|m| self.at_word_boundary(m.offset))
                .collect(),
            Regex::MatchAnyChar => map_offsets(ms, |m| self.step_char(dir, m.offset, |_| true)),
            Regex::MatchChar(p) => {
                map_offsets(ms, |m| self.step_char(dir, m.offset, |c| p.matches(c)))
            }
            Regex::MatchCaptured(n, cs) => map_offsets(ms, |m| self.captured(dir, *n, *cs, m)),
            _ => ms,
        }
    }

    /// The offset after one character that satisfies `f`, in direction
    /// `dir`.
    pub(super) fn step_char(
        &self,
        dir: Direction,
        offset: usize,
        f: impl Fn(char) -> bool,
    ) -> Option<usize> {
        match dir {
            Direction::Forward => {
                let c = self.input.get(offset..)?.chars().next()?;
                f(c).then(|| offset + c.len_utf8())
            }
            Direction::Backward => {
                let c = self.input.get(..offset)?.chars().next_back()?;
                f(c).then(|| offset - c.len_utf8())
            }
        }
    }

    /// At byte 0 and at the end of the input there is always a boundary,
    /// as in skylighting.
    fn at_word_boundary(&self, offset: usize) -> bool {
        let prev = self.input.get(..offset).and_then(|s| s.chars().next_back());
        let next = self.input.get(offset..).and_then(|s| s.chars().next());
        match (prev, next) {
            (Some(p), Some(n)) => is_word_char(p) != is_word_char(n),
            _ => true,
        }
    }

    fn first(&mut self, dir: Direction, r: &Regex, m: Match) -> Result<Option<Match>, Abort> {
        let states = self.exec_for(true, dir, r, single(m))?;
        Ok(states.into_iter().next())
    }

    fn exec_for(&mut self, keeps_first: bool, dir: Direction, r: &Regex, ms: MatchSet) -> Exec {
        let before = std::mem::replace(&mut self.keeps_first, keeps_first);
        let out = self.exec(dir, r, ms);
        self.keeps_first = before;
        out
    }

    fn possessive(&mut self, dir: Direction, r: &Regex, ms: MatchSet) -> Exec {
        let mut out = MatchSet::new();
        for m in ms {
            // Haskell keeps the path of the entry. The entries of one call
            // reach this node at the same point of the pattern, so no path
            // is a zero-padded prefix of another, and the path of `first`
            // would give the same order.
            let path = m.path.clone();
            if let Some(first) = self.first(dir, r, m)? {
                out.insert(Match { path, ..first });
            }
        }
        Ok(out)
    }

    /// Assertions are atomic: only the captures of the preferred match of
    /// the assertion are kept.
    fn positive(&mut self, dir: Direction, r: &Regex, ms: MatchSet) -> Exec {
        let mut out = MatchSet::new();
        for m in ms {
            if self.cannot_match(dir, r, &m) {
                continue;
            }
            if let Some(first) = self.first(dir, r, m.clone())? {
                out.insert(Match {
                    captures: first.captures,
                    ..m
                });
            }
        }
        Ok(out)
    }

    fn negative(&mut self, dir: Direction, r: &Regex, ms: MatchSet) -> Exec {
        let mut out = MatchSet::new();
        for m in ms {
            if self.cannot_match(dir, r, &m) || self.first(dir, r, m.clone())?.is_none() {
                out.insert(m);
            }
        }
        Ok(out)
    }

    /// Forward, the set is pruned between the parts and an empty set stops
    /// the sequence. Backward, the parts run from the last to the first.
    fn concat(&mut self, dir: Direction, items: &[Regex], ms: MatchSet) -> Exec {
        let mut ms = ms;
        match dir {
            Direction::Forward => {
                for (i, r) in items.iter().enumerate() {
                    if i > 0 {
                        if ms.is_empty() {
                            return Ok(ms);
                        }
                        ms = prune(ms);
                    }
                    let keeps_first = i + 1 < items.len() || self.keeps_first;
                    ms = self.exec_for(keeps_first, dir, r, ms)?;
                }
            }
            Direction::Backward => {
                for r in items.iter().rev() {
                    ms = self.exec_for(false, dir, r, ms)?;
                }
            }
        }
        Ok(ms)
    }

    /// Runs the right spine of nested alternatives in a loop. Because
    /// `dedup (a ∪ dedup (b ∪ c)) = dedup (a ∪ b ∪ c)`, one `dedup` at the
    /// end gives the result of the nested Haskell calls.
    fn alt(&mut self, dir: Direction, re: &Regex, ms: MatchSet) -> Exec {
        let mut acc = MatchSet::new();
        let mut node = re;
        let mut ms = ms;
        loop {
            match node {
                Regex::MatchAlt(left, right) => {
                    acc.extend(self.exec(dir, left, add_choice(&ms, false))?);
                    ms = add_choice_owned(ms, true);
                    node = right;
                }
                last => {
                    acc.extend(self.exec(dir, last, ms)?);
                    return Ok(dedup(acc));
                }
            }
        }
    }

    /// One or more repetitions. A greedy loop appends 0 to continue and 1 to
    /// stop; a lazy loop the reverse.
    fn some_loop(&mut self, dir: Direction, r: &Regex, lazy: bool, ms: MatchSet) -> Exec {
        let (cont, stop) = (lazy, !lazy);
        let mut ms = dedup(self.exec_for(false, dir, r, ms)?);
        let mut seen: HashSet<(usize, CaptureList)> = ms.iter().map(state_key).collect();
        // The paths of different iterations have different lengths, so the
        // results are distinct: collect them first and sort them once.
        let mut out: Vec<Match> = Vec::new();
        let mut next_sweep = 2 * SIZE_LIMIT;
        while !ms.is_empty() {
            let next = dedup(prune(self.exec_for(true, dir, r, add_choice(&ms, cont))?));
            // A state seen before has no new futures; this also ends a loop
            // whose body matches the empty string. The states of `next` are
            // unique, so one insert both tests and records each state.
            let new: MatchSet = next
                .into_iter()
                .filter(|m| seen.insert(state_key(m)))
                .collect();
            out.extend(ms.into_iter().map(|mut m| {
                m.path.push(stop);
                m
            }));
            ms = new;
            if self.keeps_first && out.len() >= 2 * SIZE_LIMIT {
                keep_first(&mut out);
            }
            if seen.len() > next_sweep {
                Self::forget_passed_states(dir, &ms, &mut seen);
                next_sweep = 2 * seen.len().max(SIZE_LIMIT);
            }
            let deepest = ms.iter().map(|m| m.path.depth()).max();
            if out.len().max(seen.len()) > MAX_LOOP_STATES || deepest > Some(MAX_PATH_CHOICES) {
                return Err(Abort);
            }
        }
        Ok(out.into_iter().collect())
    }

    /// A later pass never goes back, so it reaches no state behind all states
    /// of `ms`.
    fn forget_passed_states(
        dir: Direction,
        ms: &MatchSet,
        seen: &mut HashSet<(usize, CaptureList)>,
    ) {
        let offsets = ms.iter().map(|m| m.offset);
        match dir {
            Direction::Forward => {
                let least = offsets.min().unwrap_or(0);
                seen.retain(|(offset, _)| *offset >= least);
            }
            Direction::Backward => {
                let most = offsets.max().unwrap_or(0);
                seen.retain(|(offset, _)| *offset <= most);
            }
        }
    }

    fn capture(&mut self, dir: Direction, group: usize, r: &Regex, ms: MatchSet) -> Exec {
        let mut out = MatchSet::new();
        for m in ms {
            let start = m.offset;
            for mut end in self.exec(dir, r, single(m))? {
                let len = end.offset as isize - start as isize;
                set_capture(&mut end.captures, group, (start, len));
                out.insert(end);
            }
        }
        Ok(out)
    }

    fn captured(&self, dir: Direction, group: usize, cs: bool, m: &Match) -> Option<usize> {
        let (off, len) = get_capture(&m.captures, group)?;
        let text = match usize::try_from(len) {
            Ok(len) if len > 0 => {
                let tail = self.input.get(off..)?;
                tail.get(..len.min(tail.len()))?
            }
            _ => "",
        };
        match dir {
            Direction::Forward => {
                let rest = self.input.get(m.offset..)?;
                if cs {
                    rest.starts_with(text).then(|| m.offset + text.len())
                } else {
                    ci_prefix_len(text, rest).map(|n| m.offset + n)
                }
            }
            Direction::Backward => {
                if cs {
                    let before = self.input.get(..m.offset)?;
                    before.ends_with(text).then(|| m.offset - text.len())
                } else {
                    ci_suffix_offset(text, self.input, m.offset)
                }
            }
        }
    }

    fn subroutine(&mut self, dir: Direction, group: usize, ms: MatchSet) -> Exec {
        let groups = self.groups;
        let Some(body) = groups.get(&group) else {
            // A call of a group that does not exist is ignored.
            return Ok(ms);
        };
        let mut acc = MatchSet::new();
        for m in ms {
            let key = (group, m.offset);
            if !self.active.insert(key) {
                continue;
            }
            let result = self.exec(dir, body, single(m));
            self.active.remove(&key);
            acc.extend(result?);
        }
        Ok(dedup(acc))
    }
}
