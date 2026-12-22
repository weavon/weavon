//! The set search takes the final state with the smallest path. For the
//! patterns of [`Program::new`], that state is the first final state of a
//! depth-first search that tries the choices in path order (see [`build`]).
//! When the search meets a case where the two can differ, it stops and the
//! caller runs the set search, so the result never differs from it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::compile::children;
use super::fast::may_be_wide;
use super::{CharPred, Direction, MAX_FIRST_DEPTH, Regex};

mod run;

pub(super) use run::Bail;

const GROUPS: usize = 10;

const PROGRAM_SLOTS: usize = 256;

const GENERAL_PASS: u64 = u64::MAX;

/// The core crate owns `Compiled`, so the number of the program is an entry
/// of its groups.
const PROGRAM_KEY: usize = usize::MAX;

type Slot = Option<(usize, Rc<Program>)>;

thread_local! {
    static PROGRAMS: RefCell<[Slot; PROGRAM_SLOTS]> =
        const { RefCell::new([const { None }; PROGRAM_SLOTS]) };
}

pub(super) fn register(re: &Regex, groups: &mut HashMap<usize, Regex>) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if Program::new(re).is_some() {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        groups.insert(PROGRAM_KEY, Regex::MatchDynamic(number));
    }
}

pub(super) fn program(groups: &HashMap<usize, Regex>, re: &Regex) -> Option<Rc<Program>> {
    let Some((&PROGRAM_KEY, Regex::MatchDynamic(number))) = groups.iter().next() else {
        return None;
    };
    PROGRAMS.with_borrow_mut(|programs| {
        let slot = programs.get_mut(number % PROGRAM_SLOTS)?;
        if let Some((held, program)) = slot
            && held == number
        {
            return Some(program.clone());
        }
        let program = Rc::new(Program::new(re)?);
        *slot = Some((*number, program.clone()));
        Some(program)
    })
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

    #[inline(always)]
    fn has(&self, byte: u8) -> bool {
        self.ascii >> (byte & 127) & 1 == 1
    }

    #[inline(always)]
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
        id: usize,
        pred: Pred,
        lazy: bool,
        empty: bool,
        last_end_only: bool,
    },
    Loop {
        id: Option<usize>,
        body: Box<Node>,
        lazy: bool,
        last_end_only: bool,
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
}

impl Alt {
    fn new(branches: Vec<Node>) -> Option<Alt> {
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
                (Some(Node::Seq(_)), Some((guard, pred)))
                    if last && (pred.other.is_none() || byte < 128 && pred.has(byte)) =>
                {
                    *test = (0..64)
                        .zip(guard)
                        .filter(|(_, node)| node.can_start(byte))
                        .fold(0, |bits, (i, _)| bits | 1 << i);
                    if guard.len() >= 64 {
                        *test = GENERAL_PASS;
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

    fn lookback(&self) -> Option<usize> {
        let widest = |nodes: &[Node]| {
            nodes
                .iter()
                .try_fold(0, |widest, node| Some(widest.max(node.lookback()?)))
        };
        match self {
            Node::Captured(_) => None,
            Node::Begin | Node::Boundary => Some(1),
            Node::Behind { body, .. } => {
                Some(1 + body.iter().map(|parts| parts.len()).max().unwrap_or(0))
            }
            Node::Seq(items) => widest(items),
            Node::Alt(alt) => widest(&alt.branches),
            Node::Loop { body, .. }
            | Node::Capture(_, body)
            | Node::Ahead { body, .. }
            | Node::Atomic(body) => body.lookback(),
            Node::Char(_) | Node::Repeat { .. } | Node::End | Node::Null => Some(0),
        }
    }

    fn can_start(&self, byte: u8) -> bool {
        self.first().is_none_or(|first| {
            if byte < 128 {
                first.ascii >> byte & 1 == 1
            } else {
                first.wide
            }
        })
    }
}

#[derive(Debug)]
pub(super) struct Program {
    root: Node,
    exact: bool,
    lookback: Option<usize>,
}

impl Program {
    pub(super) fn new(re: &Regex) -> Option<Program> {
        [(ONE, true), (Kind::Exists, false)]
            .into_iter()
            .find_map(|(input, exact)| {
                let (root, _) = build(re, input, 0)?;
                Some(Program {
                    lookback: root.lookback(),
                    root,
                    exact,
                })
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Exists,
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

impl Kind {
    fn of_group(self) -> Kind {
        match self {
            ONE | Kind::Exists => self,
            _ => Kind::Many,
        }
    }
}

/// `None` when the depth-first search can differ from the set search.
///
/// A repetition must receive [`Kind::Mono`] states. When two of its entry
/// states reach the same state, the set search keeps the one that got there
/// in fewer passes, which is the one with the larger entry offset. With
/// offsets that never grow in path order, that is also the preferred one.
/// Equal states have the same futures, so the dropped one changes nothing.
fn build(re: &Regex, input: Kind, depth: usize) -> Option<(Node, Kind)> {
    if depth > MAX_FIRST_DEPTH {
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
                Kind::Many | Kind::Exists => input,
            };
            (Node::Char(pred), out)
        }
        Regex::MatchConcat(items) => {
            let mut parts = Vec::with_capacity(items.len());
            let mut kind = input;
            for item in items {
                let (node, out) = build(item, kind, depth)?;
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
        Regex::MatchAlt(..) => build_alt(re, input, depth)?,
        Regex::MatchSome(body) => build_repeat(body, false, false, input, depth)?,
        Regex::Lazy(inner) => match inner.as_ref() {
            Regex::MatchSome(body) => build_repeat(body, true, false, input, depth)?,
            _ => return None,
        },
        Regex::MatchCapture(group, body) => {
            if *group >= GROUPS {
                return None;
            }
            let inner = input.of_group();
            let (node, out) = build(body, inner, depth)?;
            let out = if input == ONE { out } else { inner };
            (Node::Capture(*group, Box::new(node)), out)
        }
        Regex::MatchCaptured(group, true) if *group < GROUPS => {
            (Node::Captured(*group), input.of_group())
        }
        Regex::Possessive(body) => {
            let (node, _) = build(body, ONE, depth)?;
            (Node::Atomic(Box::new(node)), input.of_group())
        }
        Regex::AssertPositive(Direction::Forward, body) => (ahead(false, body, depth)?, input),
        Regex::AssertNegative(Direction::Forward, body) => (ahead(true, body, depth)?, input),
        Regex::AssertPositive(Direction::Backward, body) => (behind(false, body)?, input),
        Regex::AssertNegative(Direction::Backward, body) => (behind(true, body)?, input),
        Regex::AssertBeginning => (Node::Begin, input),
        Regex::AssertEnd => (Node::End, input),
        Regex::AssertWordBoundary => (Node::Boundary, input),
        Regex::MatchNull => (Node::Null, input),
        Regex::MatchCaptured(..) | Regex::MatchDynamic(_) | Regex::Subroutine(_) => return None,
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

fn build_alt(re: &Regex, input: Kind, depth: usize) -> Option<(Node, Kind)> {
    let mut alts = Vec::new();
    alternatives(re, &mut alts, 0)?;
    let firsts: Vec<Option<Chars>> = alts
        .iter()
        .map(|alt| build(alt, ONE, depth).and_then(|(node, _)| node.first()))
        .collect();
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
        return build_repeat(body, false, true, input, depth);
    }
    if let [Regex::MatchNull, Regex::Lazy(inner)] = alts.as_slice()
        && let Regex::MatchSome(body) = inner.as_ref()
        && Pred::new(body).is_some()
    {
        return build_repeat(body, true, true, input, depth);
    }
    if let ([x, Regex::MatchNull], Kind::Mono(f), [Some(d), _]) =
        (alts.as_slice(), input, firsts.as_slice())
        && d.disjoint(f)
    {
        let (node, out) = build(x, ONE, depth)?;
        let out = match out {
            Kind::Mono(fx) => Kind::Mono(fx.union(*d).union(f)),
            out => out,
        };
        return Some((Node::Alt(Box::new(Alt::new(vec![node, Node::Null])?)), out));
    }
    let mut out = Some(Chars::NONE);
    let mut nodes = Vec::with_capacity(alts.len());
    for alt in alts {
        let (node, kind) = build(alt, input, depth)?;
        nodes.push(node);
        out = match (out, kind) {
            (Some(all), Kind::Mono(f)) => Some(all.union(f)),
            _ => None,
        };
    }
    let node = Node::Alt(Box::new(Alt::new(nodes)?));
    if input == Kind::Exists {
        return Some((node, input));
    }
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
    let out = match out {
        Some(chars) if input == ONE && apart => Kind::Mono(chars),
        _ => Kind::Many,
    };
    Some((node, out))
}

fn build_repeat(
    body: &Regex,
    lazy: bool,
    empty: bool,
    input: Kind,
    depth: usize,
) -> Option<(Node, Kind)> {
    if let Some(pred) = Pred::new(body) {
        let c = pred.chars();
        let out = match input {
            // An entry state but the first is before a character of `f`,
            // which the body does not match, so it gives no state.
            Kind::Mono(f) if !lazy && c.disjoint(f) => Kind::Mono(c.union(f)),
            ONE => Kind::Lazy(c),
            Kind::Mono(_) => Kind::Many,
            Kind::Exists => input,
            Kind::Many | Kind::Lazy(_) => return None,
        };
        let node = Node::Repeat {
            id: next_id(),
            pred,
            lazy,
            empty,
            last_end_only: false,
        };
        return Some((node, out));
    }
    if !matches!(input, ONE | Kind::Exists) {
        return None;
    }
    let (body, _) = build(body, ONE, depth)?;
    let node = Node::Loop {
        id: body.first().map(|_| next_id()),
        tests: body.one_char_passes(),
        body: Box::new(body),
        lazy,
        last_end_only: false,
    };
    let out = if input == ONE { Kind::Many } else { input };
    Some((node, out))
}

fn next_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn ahead(negative: bool, body: &Regex, depth: usize) -> Option<Node> {
    let input = if negative || !has_capture(body) {
        Kind::Exists
    } else {
        ONE
    };
    let (body, _) = build(body, input, depth)?;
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
