//! The set search takes the final state with the smallest path. For the
//! patterns of [`Program::new`], that state is the first final state of a
//! depth-first search that tries the choices in path order (see [`build`]).
//! When the search meets a case where the two can differ, it stops and the
//! caller runs the set search, so the result never differs from it.

use std::any::Any;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::compile::children;
use super::fast_compile::may_be_wide;
use super::{BOUNDARIES, CharPred, Direction, MAX_FIRST_DEPTH, ProgramCell, Regex};

mod run;

pub(super) use run::Bail;

const GROUPS: usize = 10;

const GENERAL_PASS: u64 = u64::MAX;

pub(super) fn program<'p>(cell: &'p ProgramCell, re: &Regex) -> Option<&'p Program> {
    let program = cell.0.get_or_init(|| {
        let program: Arc<dyn Any + Send + Sync> = Arc::new(Program::new(re)?);
        Some(program)
    });
    program.as_ref()?.downcast_ref()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chars {
    ascii: u128,
    wide: bool,
}

impl Chars {
    const NONE: Chars = Chars {
        ascii: 0,
        wide: false,
    };
    const ALL: Chars = Chars {
        ascii: u128::MAX,
        wide: true,
    };

    fn union(self, other: Chars) -> Chars {
        Chars {
            ascii: self.ascii | other.ascii,
            wide: self.wide || other.wide,
        }
    }

    fn disjoint(self, other: Chars) -> bool {
        self.ascii & other.ascii == 0 && !(self.wide && other.wide)
    }
}

#[derive(Debug)]
struct Pred {
    ascii: u128,
    other: Option<CharPred>,
}

impl Pred {
    fn new(re: &Regex) -> Option<Pred> {
        match re {
            Regex::MatchChar(p) => Some(Pred {
                ascii: p.ascii_bits(),
                other: Some(p.clone()),
            }),
            Regex::MatchAnyChar => Some(Pred {
                ascii: u128::MAX,
                other: None,
            }),
            _ => None,
        }
    }

    fn chars(&self) -> Chars {
        Chars {
            ascii: self.ascii,
            wide: match &self.other {
                None => true,
                // The only other characters with an ASCII lower case are
                // U+0130 and U+212A.
                Some(p @ CharPred::IsFold(0..128)) => p.matches('\u{130}') || p.matches('\u{212a}'),
                Some(p) => may_be_wide(p),
            },
        }
    }

    fn has(&self, byte: u8) -> bool {
        self.ascii >> (byte & 127) & 1 == 1
    }

    fn matches(&self, c: char) -> bool {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.has(b),
            _ => self.other.as_ref().is_none_or(|p| p.matches(c)),
        }
    }
}

#[derive(Debug)]
enum Node {
    Char(Pred),
    Seq(Box<[Node]>),
    Alt(Box<Alt>),
    Repeat {
        id: u64,
        pred: Pred,
        lazy: bool,
        empty: bool,
        last_end_only: bool,
        any_order: bool,
    },
    Loop {
        id: u64,
        remembers: bool,
        body: Box<Node>,
        lazy: bool,
        last_end_only: bool,
        first_pass_only: bool,
        any_order: bool,
        tests: Box<[u64; 129]>,
    },
    Capture(usize, Box<Node>),
    Captured(usize),
    Ahead {
        negative: bool,
        body: Box<Node>,
    },
    Behind {
        negative: bool,
        body: Box<[Box<[Node]>]>,
    },
    Atomic(Box<Node>),
    /// The place where the set search keeps only the first `SIZE_LIMIT` states.
    Prune(usize),
    /// The rest of the path finds whether a match exists, and not which one.
    Doubt,
    Begin,
    End,
    Boundary,
    Null,
}

#[derive(Debug)]
struct Alt {
    branches: Box<[Node]>,
    ascii: [u64; 128],
    wide: u64,
    empty: u64,
    /// The boundaries that each branch uses again.
    shared: Range<usize>,
}

impl Alt {
    fn new(branches: Vec<Node>, shared: Range<usize>) -> Option<Alt> {
        if branches.len() > 64 {
            return None;
        }
        let (mut ascii, mut wide, mut empty) = ([0; 128], 0, 0);
        for (i, branch) in branches.iter().enumerate() {
            let bit = 1 << i;
            let first = branch.first();
            if first.is_none() {
                empty |= bit;
            }
            let first = first.unwrap_or(Chars::ALL);
            for (b, mask) in ascii.iter_mut().enumerate() {
                if first.ascii >> b & 1 == 1 {
                    *mask |= bit;
                }
            }
            if first.wide {
                wide |= bit;
            }
        }
        Some(Alt {
            branches: branches.into_boxed_slice(),
            ascii,
            wide,
            empty,
            shared,
        })
    }

    #[inline(always)]
    fn candidates(&self, byte: Option<&u8>) -> u64 {
        match byte {
            None => self.empty,
            Some(b) => self
                .ascii
                .get(usize::from(*b))
                .copied()
                .unwrap_or(self.wide),
        }
    }
}

impl Node {
    fn first(&self) -> Option<Chars> {
        let mut chars = Chars::NONE;
        (!self.starts(&mut chars)).then_some(chars)
    }

    fn starts(&self, chars: &mut Chars) -> bool {
        match self {
            Node::Char(pred) | Node::Repeat { pred, .. } => {
                *chars = chars.union(pred.chars());
                matches!(self, Node::Repeat { empty: true, .. })
            }
            Node::Seq(items) => items.iter().all(|item| item.starts(chars)),
            Node::Alt(alt) => {
                let mut empty = false;
                for branch in &alt.branches {
                    empty |= branch.starts(chars);
                }
                empty
            }
            Node::Loop { body, .. } | Node::Capture(_, body) | Node::Atomic(body) => {
                body.starts(chars)
            }
            Node::Captured(_) => {
                *chars = Chars::ALL;
                true
            }
            Node::Ahead { .. }
            | Node::Behind { .. }
            | Node::Prune(_)
            | Node::Doubt
            | Node::Begin
            | Node::End
            | Node::Boundary
            | Node::Null => true,
        }
    }

    fn without_capture(&self) -> (&Node, Option<usize>) {
        match self {
            Node::Capture(group, inner) => (inner, Some(*group)),
            body => (body, None),
        }
    }

    fn guarded(&self) -> Option<(&[Node], &Pred)> {
        let last = match self.without_capture().0 {
            Node::Alt(alt) => alt.branches.last()?,
            body => body,
        };
        let Node::Seq(items) = last else {
            return None;
        };
        let [
            Node::Ahead {
                negative: true,
                body,
            },
            Node::Char(pred),
        ] = &**items
        else {
            return None;
        };
        Some(match &**body {
            Node::Alt(alt) => (&*alt.branches, pred),
            body => (std::slice::from_ref(body), pred),
        })
    }

    fn one_char_passes(&self) -> Box<[u64; 129]> {
        let mut tests = Box::new([GENERAL_PASS; 129]);
        let (body, _) = self.without_capture();
        let guard = self.guarded();
        let guard_firsts: Option<Vec<Option<Chars>>> = guard
            .filter(|(g, _)| g.len() < 64)
            .map(|(g, _)| g.iter().map(Node::first).collect());
        for (byte, test) in (0..=128).zip(tests.iter_mut()) {
            let (branch, last) = match body {
                Node::Alt(alt) => {
                    let candidates = alt.candidates(Some(&byte));
                    if !candidates.is_power_of_two() {
                        continue;
                    }
                    let i = candidates.trailing_zeros() as usize;
                    (alt.branches.get(i), i + 1 == alt.branches.len())
                }
                body => (Some(body), true),
            };
            match (branch, guard) {
                (Some(Node::Char(pred)), _) if byte < 128 && pred.has(byte) => *test = 0,
                (Some(Node::Seq(_)), Some((_, pred)))
                    if last && (pred.other.is_none() || byte < 128 && pred.has(byte)) =>
                {
                    if let Some(firsts) = &guard_firsts {
                        *test = (0..64)
                            .zip(firsts)
                            .filter(|(_, first)| {
                                first.is_none_or(|f| {
                                    if byte < 128 {
                                        f.ascii >> byte & 1 == 1
                                    } else {
                                        f.wide
                                    }
                                })
                            })
                            .fold(0, |bits, (i, _)| bits | 1 << i);
                    }
                }
                _ => {}
            }
        }
        tests
    }

    fn set_last_end_only(&mut self, next: Chars) {
        match self {
            Node::Repeat {
                pred,
                last_end_only,
                ..
            } => *last_end_only = pred.chars().disjoint(next),
            Node::Loop {
                body,
                last_end_only,
                ..
            } => {
                *last_end_only = body.first().is_some_and(|first| first.disjoint(next));
            }
            Node::Alt(alt) => {
                if let [node @ Node::Loop { .. }, Node::Null] = &mut *alt.branches {
                    node.set_last_end_only(next);
                }
            }
            _ => {}
        }
    }

    /// The most characters before a position that the rest of the pattern can
    /// read. Adds each group that a back-reference reads to `reads`.
    fn lookback(&self, reads: &mut Vec<usize>) -> usize {
        let mut widest =
            |nodes: &[Node]| nodes.iter().fold(0, |most, n| most.max(n.lookback(reads)));
        match self {
            Node::Captured(group) => {
                reads.push(*group);
                0
            }
            Node::Begin | Node::Boundary => 1,
            Node::Behind { body, .. } => {
                1 + body.iter().map(|parts| parts.len()).max().unwrap_or(0)
            }
            Node::Seq(items) => widest(items),
            Node::Alt(alt) => widest(&alt.branches),
            Node::Loop { body, .. }
            | Node::Capture(_, body)
            | Node::Ahead { body, .. }
            | Node::Atomic(body) => body.lookback(reads),
            Node::Char(_)
            | Node::Repeat { .. }
            | Node::Prune(_)
            | Node::Doubt
            | Node::End
            | Node::Null => 0,
        }
    }

    fn writes(&self, reads: &[usize]) -> bool {
        match self {
            Node::Capture(group, body) => reads.contains(group) || body.writes(reads),
            Node::Seq(items) => items.iter().any(|item| item.writes(reads)),
            Node::Alt(alt) => alt.branches.iter().any(|branch| branch.writes(reads)),
            Node::Loop { body, .. } | Node::Ahead { body, .. } | Node::Atomic(body) => {
                body.writes(reads)
            }
            _ => false,
        }
    }

    fn mark_first_pass_only(&mut self, reads: &[usize], at_end: bool) {
        match self {
            Node::Seq(items) => {
                if items.iter().any(|item| matches!(item, Node::Doubt)) {
                    return;
                }
                let last = items
                    .iter()
                    .rposition(|item| !matches!(item, Node::Prune(_)));
                for (i, item) in items.iter_mut().enumerate() {
                    item.mark_first_pass_only(reads, at_end && Some(i) == last);
                }
            }
            Node::Alt(alt) => {
                for branch in &mut alt.branches {
                    branch.mark_first_pass_only(reads, at_end);
                }
            }
            Node::Capture(_, body) => body.mark_first_pass_only(reads, at_end),
            Node::Loop {
                body,
                lazy: false,
                last_end_only,
                first_pass_only,
                any_order: false,
                ..
            } if (at_end || *last_end_only)
                && !body.writes(reads)
                && is_disjoint_greedy_body(body) =>
            {
                *first_pass_only = true;
            }
            _ => {}
        }
    }
}

fn unwrap_wrappers(mut node: &Node) -> &Node {
    loop {
        match node {
            Node::Capture(_, inner) => node = inner,
            Node::Seq(items) => {
                let mut non_prune = items.iter().filter(|n| !matches!(n, Node::Prune(_)));
                match (non_prune.next(), non_prune.next()) {
                    (Some(only), None) => node = only,
                    _ => return node,
                }
            }
            _ => return node,
        }
    }
}

fn is_single_end(node: &Node) -> bool {
    match unwrap_wrappers(node) {
        Node::Char(_)
        | Node::Begin
        | Node::End
        | Node::Boundary
        | Node::Ahead { .. }
        | Node::Behind { .. }
        | Node::Atomic(_)
        | Node::Null
        | Node::Prune(_) => true,
        Node::Seq(items) => items.iter().all(is_single_end),
        Node::Alt(alt) => {
            let mut seen = Chars::NONE;
            alt.branches.iter().all(|branch| {
                is_single_end(branch)
                    && branch.first().is_some_and(|first| {
                        let apart = first.disjoint(seen);
                        seen = seen.union(first);
                        apart
                    })
            })
        }
        _ => false,
    }
}

fn is_disjoint_char_or_ahead(pred: &Pred, tail: &Node) -> bool {
    let Node::Alt(alt) = unwrap_wrappers(tail) else {
        return false;
    };
    let [first, second] = &*alt.branches else {
        return false;
    };
    let (q, r) = match (unwrap_wrappers(first), unwrap_wrappers(second)) {
        (
            Node::Char(q),
            Node::Ahead {
                negative: false,
                body,
            },
        )
        | (
            Node::Ahead {
                negative: false,
                body,
            },
            Node::Char(q),
        ) => match unwrap_wrappers(body) {
            Node::Char(r) => (q, r),
            _ => return false,
        },
        _ => return false,
    };
    pred.chars().disjoint(q.chars()) && q.chars().disjoint(r.chars())
}

fn is_first_end_dominant(branch: &Node) -> bool {
    if is_single_end(branch) {
        return true;
    }
    match unwrap_wrappers(branch) {
        Node::Repeat {
            lazy: false,
            empty: false,
            ..
        } => true,
        Node::Seq(items) => {
            let parts: Vec<&Node> = items
                .iter()
                .filter(|n| !matches!(n, Node::Prune(_)))
                .collect();
            match parts.as_slice() {
                [
                    Node::Repeat {
                        pred,
                        lazy: false,
                        empty: false,
                        ..
                    },
                    tail,
                ] => is_disjoint_char_or_ahead(pred, tail),
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_disjoint_greedy_body(body: &Node) -> bool {
    let inner = unwrap_wrappers(body);
    let branches = match inner {
        Node::Alt(alt) => &*alt.branches,
        other => std::slice::from_ref(other),
    };
    let mut seen = Chars::NONE;
    branches.iter().all(|branch| {
        is_first_end_dominant(branch)
            && branch.first().is_some_and(|first| {
                let apart = first.disjoint(seen);
                seen = seen.union(first);
                apart
            })
    })
}

#[derive(Debug)]
pub(super) struct Program {
    /// No other program of the process has this number.
    pub(super) number: u64,
    root: Node,
    lookback: usize,
    reads: Vec<usize>,
}

impl Program {
    pub(super) fn new(re: &Regex) -> Option<Program> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut plan = Plan {
            number,
            nodes: 0,
            boundaries: 0,
        };
        let (mut root, _) = build_or_doubt(re, 0, &mut plan)?;
        let mut reads = Vec::new();
        let lookback = root.lookback(&mut reads);
        root.mark_first_pass_only(&reads, true);
        Some(Program {
            number,
            lookback,
            root,
            reads,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// States in any order.
    Exists {
        one: bool,
    },
    Many,
    /// The character at the offset of each state but the last is in the
    /// set, as after a lazy repetition of one state.
    Lazy(Chars),
    /// The offsets of the states never grow in path order, and the
    /// character at the offset of each state but the first is in the set.
    /// With the empty set, there is at most one state.
    Mono(Chars),
}

const ONE: Kind = Kind::Mono(Chars::NONE);
const EXISTS: Kind = Kind::Exists { one: true };

impl Kind {
    fn is_one(self) -> bool {
        matches!(self, ONE | EXISTS)
    }

    fn many(self) -> Kind {
        match self {
            Kind::Exists { .. } => Kind::Exists { one: false },
            _ => Kind::Many,
        }
    }

    fn of_group(self) -> Kind {
        if self.is_one() { self } else { self.many() }
    }
}

/// The most nodes of one plan. An alternation or an assertion can build its
/// body two times, so the nodes of nested ones can double at each level.
const MAX_PLAN_NODES: u64 = 1 << 14;

struct Plan {
    /// The number of the program. No other program of the process has it.
    number: u64,
    nodes: u64,
    boundaries: usize,
}

impl Plan {
    fn id(&self) -> u64 {
        self.number * MAX_PLAN_NODES + self.nodes
    }
}

/// `None` when the depth-first search can differ from the set search.
///
/// A repetition must receive [`Kind::Mono`] states. When two of its entry
/// states reach the same state, the set search keeps the one that got there
/// in fewer passes, which is the one with the larger entry offset. With
/// offsets that never grow in path order, that is also the preferred one.
/// Equal states have the same futures, so the dropped one changes nothing.
fn build(re: &Regex, input: Kind, depth: usize, plan: &mut Plan) -> Option<(Node, Kind)> {
    plan.nodes += 1;
    if depth > MAX_FIRST_DEPTH || plan.nodes >= MAX_PLAN_NODES {
        return None;
    }
    let depth = depth + 1;
    Some(match re {
        Regex::MatchChar(_) | Regex::MatchAnyChar => {
            let pred = Pred::new(re)?;
            let out = match input {
                Kind::Mono(f) | Kind::Lazy(f) if pred.chars().disjoint(f) => ONE,
                Kind::Mono(_) => Kind::Mono(Chars::ALL),
                Kind::Lazy(_) => Kind::Many,
                Kind::Many | Kind::Exists { .. } => input,
            };
            (Node::Char(pred), out)
        }
        Regex::MatchConcat(items) => {
            let mut parts = Vec::with_capacity(items.len());
            let mut kind = input;
            for (i, item) in items.iter().enumerate() {
                if i > 0 && !kind.is_one() && !matches!(parts.last(), Some(Node::Prune(_))) {
                    parts.push(Node::Prune(plan.boundaries));
                    plan.boundaries = (plan.boundaries + 1).min(BOUNDARIES - 1);
                }
                let (node, out) = build(item, kind, depth, plan)?;
                kind = out;
                match node {
                    Node::Null => {}
                    Node::Seq(inner) => parts.extend(inner.into_vec()),
                    node => parts.push(node),
                }
            }
            for i in 1..parts.len() {
                let (before, after) = parts.split_at_mut(i);
                let mut next = Chars::NONE;
                if let Some(node) = before.last_mut()
                    && !after.iter().all(|node| node.starts(&mut next))
                {
                    node.set_last_end_only(next);
                }
            }
            let node = match parts.len() {
                0 => Node::Null,
                1 => parts.pop()?,
                _ => Node::Seq(parts.into_boxed_slice()),
            };
            (node, kind)
        }
        Regex::MatchAlt(..) => build_alt(re, input, depth, plan)?,
        Regex::MatchSome(body) => build_repeat(body, false, false, input, depth, plan)?,
        Regex::Lazy(inner) => match inner.as_ref() {
            Regex::MatchSome(body) => build_repeat(body, true, false, input, depth, plan)?,
            _ => return None,
        },
        Regex::MatchCapture(group, body) => {
            if *group >= GROUPS {
                return None;
            }
            let inner = input.of_group();
            let (node, out) = build(body, inner, depth, plan)?;
            let out = if input.is_one() { out } else { inner };
            (Node::Capture(*group, Box::new(node)), out)
        }
        Regex::MatchCaptured(group, true) if *group < GROUPS => {
            (Node::Captured(*group), input.of_group())
        }
        Regex::Possessive(body) => {
            let (node, _) = build(body, ONE, depth, plan)?;
            (Node::Atomic(Box::new(node)), input.of_group())
        }
        Regex::AssertPositive(Direction::Forward, body) => {
            (ahead(false, body, depth, plan)?, input)
        }
        Regex::AssertNegative(Direction::Forward, body) => (ahead(true, body, depth, plan)?, input),
        Regex::AssertPositive(Direction::Backward, body) => (behind(false, body)?, input),
        Regex::AssertNegative(Direction::Backward, body) => (behind(true, body)?, input),
        Regex::AssertBeginning => (Node::Begin, input),
        Regex::AssertEnd => (Node::End, input),
        Regex::AssertWordBoundary => (Node::Boundary, input),
        Regex::MatchNull => (Node::Null, input),
        Regex::MatchCaptured(..) | Regex::MatchDynamic(_) | Regex::Subroutine(_) => return None,
    })
}

/// Builds a node for one state. When the depth-first search can differ from the
/// set search, the node only finds whether a match exists.
fn build_or_doubt(re: &Regex, depth: usize, plan: &mut Plan) -> Option<(Node, Kind)> {
    let boundaries = plan.boundaries;
    build(re, ONE, depth, plan).or_else(|| {
        plan.boundaries = boundaries;
        let (node, _) = build(re, EXISTS, depth, plan)?;
        let mut parts = vec![Node::Doubt];
        match node {
            Node::Seq(items) => parts.extend(items.into_vec()),
            node => parts.push(node),
        }
        Some((Node::Seq(parts.into_boxed_slice()), Kind::Many))
    })
}

fn alternatives<'r>(re: &'r Regex, out: &mut Vec<&'r Regex>, depth: usize) -> Option<()> {
    if depth > MAX_FIRST_DEPTH {
        return None;
    }
    let mut node = re;
    while let Regex::MatchAlt(a, b) = node {
        alternatives(a, out, depth + 1)?;
        node = b;
    }
    out.push(node);
    Some(())
}

/// One state enters one alternative after the other, so each of them can count
/// its states with the same boundaries.
fn build_each(
    alts: &[&Regex],
    input: Kind,
    depth: usize,
    plan: &mut Plan,
) -> Option<Vec<(Node, Kind)>> {
    let start = plan.boundaries;
    let mut end = start;
    let built = alts
        .iter()
        .map(|alt| {
            if input.is_one() {
                plan.boundaries = start;
            }
            let built = match input {
                ONE => build_or_doubt(alt, depth, plan),
                input => build(alt, input, depth, plan),
            };
            end = end.max(plan.boundaries);
            built
        })
        .collect();
    plan.boundaries = end;
    built
}

fn build_alt(re: &Regex, input: Kind, depth: usize, plan: &mut Plan) -> Option<(Node, Kind)> {
    let mut alts = Vec::new();
    alternatives(re, &mut alts, 0)?;
    let boundaries = plan.boundaries;
    let mut built = match input {
        Kind::Many | Kind::Exists { one: false } => Vec::new(),
        Kind::Mono(_) | Kind::Lazy(_) => build_each(&alts, ONE, depth, plan)?,
        Kind::Exists { one: true } => build_each(&alts, input, depth, plan)?,
    };
    let firsts: Vec<Option<Chars>> = built.iter().map(|(node, _)| node.first()).collect();
    // When no alternative can start with the characters of the set, only the
    // other state enters an alternative.
    let input = match input {
        Kind::Mono(f) | Kind::Lazy(f)
            if firsts.iter().all(|a| a.is_some_and(|a| a.disjoint(f))) =>
        {
            ONE
        }
        input => input,
    };
    if let [Regex::MatchSome(body), Regex::MatchNull] = alts.as_slice()
        && Pred::new(body).is_some()
    {
        return build_repeat(body, false, true, input, depth, plan);
    }
    if let [Regex::MatchNull, Regex::Lazy(inner)] = alts.as_slice()
        && let Regex::MatchSome(body) = inner.as_ref()
        && Pred::new(body).is_some()
    {
        return build_repeat(body, true, true, input, depth, plan);
    }
    if let ([_, Regex::MatchNull], Kind::Mono(f), [Some(d), _]) =
        (alts.as_slice(), input, firsts.as_slice())
        && d.disjoint(f)
    {
        built.truncate(1);
        let (node, out) = built.pop()?;
        let out = match out {
            Kind::Mono(fx) => Kind::Mono(fx.union(*d).union(f)),
            out => out,
        };
        let alt = Alt::new(vec![node, Node::Null], 0..0)?;
        return Some((Node::Alt(Box::new(alt)), out));
    }
    if !input.is_one() {
        plan.boundaries = boundaries;
        built = build_each(&alts, input, depth, plan)?;
    }
    let out = built
        .iter()
        .try_fold(input, |out, (_, kind)| match (out, *kind) {
            (Kind::Mono(all), Kind::Mono(f)) => Some(Kind::Mono(all.union(f))),
            (EXISTS, EXISTS) => Some(out),
            _ => None,
        });
    let nodes = built.into_iter().map(|(node, _)| node).collect();
    let shared = if input.is_one() {
        boundaries..plan.boundaries
    } else {
        0..0
    };
    let node = Node::Alt(Box::new(Alt::new(nodes, shared)?));
    // With one state and first characters that exclude each other, at most
    // one alternative gives states.
    let mut all = Chars::NONE;
    let apart = firsts.iter().all(|first| {
        first.is_some_and(|first| {
            let apart = first.disjoint(all);
            all = all.union(first);
            apart
        })
    });
    let out = out.filter(|_| apart && input.is_one());
    Some((node, out.unwrap_or(input.many())))
}

fn build_repeat(
    body: &Regex,
    lazy: bool,
    empty: bool,
    input: Kind,
    depth: usize,
    plan: &mut Plan,
) -> Option<(Node, Kind)> {
    let any_order = input == input.many();
    if let Some(pred) = Pred::new(body) {
        let c = pred.chars();
        let out = match input {
            // An entry state but the first is before a character of `f`,
            // which the body does not match, so it gives no state.
            Kind::Mono(f) if !lazy && c.disjoint(f) => Kind::Mono(c.union(f)),
            ONE => Kind::Lazy(c),
            Kind::Mono(_) => Kind::Many,
            Kind::Exists { .. } => input.many(),
            Kind::Many | Kind::Lazy(_) => return None,
        };
        let node = Node::Repeat {
            id: plan.id(),
            pred,
            lazy,
            empty,
            last_end_only: false,
            any_order,
        };
        return Some((node, out));
    }
    if !matches!(input, ONE | Kind::Exists { .. }) {
        return None;
    }
    // The memory of a lazy loop holds no captures of its passes.
    let forgets = lazy && !any_order && has_capture(body);
    let id = plan.id();
    let (body, ends) = build(body, ONE, depth, plan)?;
    let first = body.first();
    // With one end for each pass, a later pass ends at a later offset, and each
    // end but the furthest is before a pass.
    let out = match input {
        ONE if ends.is_one() && lazy => Kind::Lazy(first.unwrap_or(Chars::ALL)),
        ONE if ends.is_one() => Kind::Mono(first.unwrap_or(Chars::ALL)),
        input => input.many(),
    };
    let node = Node::Loop {
        id,
        remembers: first.is_some() && !forgets,
        tests: body.one_char_passes(),
        body: Box::new(body),
        lazy,
        last_end_only: false,
        first_pass_only: false,
        any_order,
    };
    Some((node, out))
}

fn ahead(negative: bool, body: &Regex, depth: usize, plan: &mut Plan) -> Option<Node> {
    let boundaries = plan.boundaries;
    let (body, _) = build(body, ONE, depth, plan).or_else(|| {
        plan.boundaries = boundaries;
        let exists_only = negative || !has_capture(body);
        exists_only.then(|| build(body, EXISTS, depth, plan))?
    })?;
    Some(Node::Ahead {
        negative,
        body: Box::new(body),
    })
}

fn has_capture(re: &Regex) -> bool {
    match re {
        Regex::MatchCapture(..) => true,
        Regex::MatchAlt(a, b) => has_capture(a) || has_capture(b),
        _ => children(re).iter().any(has_capture),
    }
}

fn behind(negative: bool, body: &Regex) -> Option<Node> {
    fn parts(re: &Regex, out: &mut Vec<Node>, depth: usize) -> Option<()> {
        if depth > MAX_FIRST_DEPTH {
            return None;
        }
        match re {
            Regex::MatchConcat(items) => {
                for item in items {
                    parts(item, out, depth + 1)?;
                }
            }
            Regex::MatchChar(_) | Regex::MatchAnyChar => out.push(Node::Char(Pred::new(re)?)),
            Regex::AssertBeginning => out.push(Node::Begin),
            Regex::AssertEnd => out.push(Node::End),
            Regex::AssertWordBoundary => out.push(Node::Boundary),
            Regex::MatchNull => {}
            _ => return None,
        }
        Some(())
    }
    let mut alts = Vec::new();
    alternatives(body, &mut alts, 0)?;
    let body = alts
        .into_iter()
        .map(|alt| {
            let mut out = Vec::new();
            parts(alt, &mut out, 0)?;
            Some(out.into_boxed_slice())
        })
        .collect::<Option<_>>()?;
    Some(Node::Behind { negative, body })
}

#[cfg(test)]
mod first_pass_tests {
    use super::*;
    use crate::regex::compile_expression;

    #[test]
    fn zsh_normal_text_option_uses_first_pass_only() {
        let pat = "([^[ \t<>|&;()${}'\"`\\\\]+|(?:}+(?:[^*?#^~[ \t<>|&;()${}'\"`\\\\]|(?=[}$'\"`\\\\]))))+";
        let re = compile_expression(pat, true, false).unwrap();
        let prog = Program::new(&re).expect("program builds");
        assert!(
            matches!(
                unwrap_wrappers(&prog.root),
                Node::Loop {
                    first_pass_only: true,
                    ..
                }
            ),
            "expected first_pass_only loop, got:\n{:#?}",
            prog.root
        );

        let ambiguous = compile_expression("(?:a+b?|bccc|c)+", true, false).unwrap();
        let amb_prog = Program::new(&ambiguous).expect("ambiguous builds");
        assert!(matches!(
            unwrap_wrappers(&amb_prog.root),
            Node::Loop {
                first_pass_only: false,
                ..
            }
        ));
        let (found, _) = amb_prog.run(
            "aaabccc",
            100_000,
            &mut super::super::LineMemory::default(),
            0,
        );
        assert!(found.is_err());
        let (set_found, _) = super::super::set_search(
            &std::collections::HashMap::new(),
            &ambiguous,
            "aaabccc",
            100_000,
        );
        assert_eq!(set_found.map(|m| m.len), Some(6));
    }
}
