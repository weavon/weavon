//! A backtracking matcher for a subset of patterns, with the result of the
//! set search and without its allocations.
//!
//! The set search takes the final state with the smallest path. For the
//! patterns of [`Fast::new`], that state is the first final state of a
//! depth-first search that tries the choices in path order:
//!
//! - each repetition has a body of one character, and the offsets of its
//!   entry states never grow in path order (see `check`);
//! - no back-reference, subroutine call, `%N` or look-behind occurs.
//!
//! The duplicate removal of the set search only drops a state whose state
//! (offset and captures) a preferred state has, and equal states have the
//! same futures. The size limit of the set search keeps the preferred
//! states; the matcher stops with [`Bail`] before it tries more states than
//! that limit can drop. On [`Bail`] the caller runs another matcher that
//! follows the set search, so the result never differs from it.

use super::characters::CharPred;
use super::{Direction, Limit, Regex};

mod backtrack;
mod direct;

use backtrack::{Cont, Run};
use direct::{Direct, DirectCaptureAlt2};

/// The largest capture group number plus one.
pub const GROUPS: usize = 10;

/// The captures of a match by group number: (byte offset, byte length).
pub type Slots = [Option<(usize, usize)>; GROUPS];

/// The most choices that one call tries before it gives up. It is below the
/// size limit of the set search (2000).
#[cfg(any(test, feature = "test-hooks"))]
pub const MAX_TRIES: usize = 1000;
#[cfg(not(any(test, feature = "test-hooks")))]
const MAX_TRIES: usize = 1000;

/// The deepest recursion of one call before it gives up.
const MAX_DEPTH: usize = 256;

/// The deepest pattern tree that [`Fast::new`] accepts.
const MAX_TREE_DEPTH: usize = 64;

/// The call gave up; carries the steps already spent and whether the step
/// budget itself was exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bail {
    pub steps: usize,
    pub budget_exhausted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BailReason {
    Limit,
    Budget,
}

/// One character test with a bitmap for the ASCII characters.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pred {
    ascii: u128,
    /// `None` for `.`, which accepts each character.
    other: Option<CharPred>,
}

impl Pred {
    fn new(pred: Option<&CharPred>) -> Pred {
        let ascii = match pred {
            None => u128::MAX,
            Some(p) => p.ascii_bits(),
        };
        Pred {
            ascii,
            other: pred.cloned(),
        }
    }

    #[inline(always)]
    fn matches(&self, c: char) -> bool {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii >> b & 1 == 1,
            _ => self.other.as_ref().is_none_or(|p| p.matches(c)),
        }
    }

    #[cold]
    #[inline(never)]
    fn match_non_ascii(&self, input: &str, pos: usize) -> Option<usize> {
        let c = input.get(pos..)?.chars().next()?;
        self.matches(c).then_some(pos + c.len_utf8())
    }

    #[inline(never)]
    fn run_end(
        &self,
        input: &str,
        mut pos: usize,
        steps: &mut usize,
        limit: &mut Limit,
    ) -> Result<usize, BailReason> {
        let bytes = input.as_bytes();
        let mut left = limit.steps_to_check(*steps);
        let mut count = 0;
        while let Some(&b) = bytes.get(pos) {
            let after = if b < 128 {
                if self.ascii >> b & 1 == 0 {
                    break;
                }
                pos + 1
            } else {
                match self.match_non_ascii(input, pos) {
                    Some(next) => next,
                    None => break,
                }
            };
            if left == count {
                *steps += count;
                if limit.is_over(*steps + 1) {
                    return Err(BailReason::Budget);
                }
                (left, count) = (limit.steps_to_check(*steps), 0);
            }
            count += 1;
            pos = after;
        }
        *steps += count;
        Ok(pos)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Char(Pred),
    /// A literal sequence of exact ASCII bytes, collapsed from adjacent `Char` nodes.
    Lit(Box<[u8]>),
    Seq(Box<[Node]>),
    /// The alternatives in order of preference.
    Alt(Box<[Node]>),
    /// One or more characters of the test.
    Repeat {
        pred: Pred,
        lazy: bool,
    },
    Capture(usize, Box<Node>),
    Ahead {
        negative: bool,
        body: Box<Node>,
    },
    Atomic(Box<Node>),
    Begin,
    End,
    Boundary,
    Null,
}

/// A pattern in the form of the backtracking matcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fast {
    root: Node,
    direct: Option<Direct>,
    direct_capture: Option<DirectCaptureAlt2>,
    /// True when the pattern has a capture group.
    captures: bool,
}

impl Fast {
    /// The matcher for `re`, or `None` when the depth-first search can give
    /// a different result from the set search.
    #[cold]
    #[inline(never)]
    pub fn new(re: &Regex) -> Option<Fast> {
        check(re, ONE, 0)?;
        let mut captures = false;
        let root = build(re, &mut captures)?;
        let direct = (!captures).then(|| Direct::from_node(&root)).flatten();
        let direct_capture = captures
            .then(|| DirectCaptureAlt2::from_node(&root))
            .flatten();
        Some(Fast {
            root,
            direct,
            direct_capture,
            captures,
        })
    }

    #[inline(always)]
    pub fn has_captures(&self) -> bool {
        self.captures
    }

    #[inline(always)]
    pub fn is_direct(&self) -> bool {
        self.direct.is_some()
    }

    #[inline(always)]
    pub fn run_direct_no_captures(
        &self,
        input: &str,
        limit: Limit,
    ) -> Option<Result<(Option<usize>, usize), Bail>> {
        self.direct.as_ref().map(|d| d.run(input, limit))
    }

    /// Matches at byte 0 of `input` when `self.captures` is false, avoiding
    /// capture slot initialization and conversion.
    #[inline]
    pub fn run_no_captures(
        &self,
        input: &str,
        limit: Limit,
    ) -> Result<(Option<usize>, usize), Bail> {
        if let Some(direct) = &self.direct {
            return direct.run(input, limit);
        }
        let mut run = Run {
            input,
            slots: [None; GROUPS],
            tries: 0,
            steps: 0,
            limit,
            depth: 0,
        };
        match run.node(&self.root, 0, &Cont::Done) {
            Ok(found) => Ok((found, run.steps)),
            Err(reason) => Err(Bail {
                steps: run.steps,
                budget_exhausted: matches!(reason, BailReason::Budget),
            }),
        }
    }

    /// Matches at byte 0 of `input`. Returns the length of the match and the
    /// work in steps, and writes the captures to `slots`.
    pub fn run(
        &self,
        input: &str,
        slots: &mut Slots,
        limit: Limit,
    ) -> Result<(Option<usize>, usize), Bail> {
        if let Some(direct) = &self.direct {
            return direct.run(input, limit);
        }
        if let Some(dc) = &self.direct_capture {
            return dc.run(input, slots, limit.max_steps);
        }
        let mut run = Run {
            input,
            slots: [None; GROUPS],
            tries: 0,
            steps: 0,
            limit,
            depth: 0,
        };
        match run.node(&self.root, 0, &Cont::Done) {
            Ok(found) => {
                if found.is_some() && self.captures {
                    *slots = run.slots;
                }
                Ok((found, run.steps))
            }
            Err(reason) => Err(Bail {
                steps: run.steps,
                budget_exhausted: matches!(reason, BailReason::Budget),
            }),
        }
    }
}

/// A set of characters for the analysis of [`check`]: the ASCII characters
/// as a bitmap, and whether the set can hold other characters.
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

    fn of(pred: &Pred) -> Chars {
        Chars {
            ascii: pred.ascii,
            wide: pred.other.as_ref().is_none_or(may_be_wide),
        }
    }

    /// The characters that can start a match of `re`; `None` when `re`
    /// can match the empty string or its first characters are not known.
    fn first(re: &Regex) -> Option<Chars> {
        let mut acc = Chars::NONE;
        Self::first_into(re, &mut acc, 0).then_some(acc)
    }

    fn first_into(re: &Regex, out: &mut Chars, depth: usize) -> bool {
        if depth > super::MAX_FIRST_DEPTH {
            return false;
        }
        match re {
            Regex::MatchChar(p) => {
                out.ascii |= p.ascii_bits();
                out.wide |= may_be_wide(p);
                true
            }
            Regex::MatchAlt(a, b) => {
                Self::first_into(a, out, depth + 1) && Self::first_into(b, out, depth + 1)
            }
            Regex::MatchSome(r)
            | Regex::Lazy(r)
            | Regex::Possessive(r)
            | Regex::MatchCapture(_, r) => Self::first_into(r, out, depth + 1),
            Regex::MatchConcat(items) => {
                for item in items {
                    match item {
                        Regex::AssertBeginning
                        | Regex::AssertEnd
                        | Regex::AssertWordBoundary
                        | Regex::AssertPositive(..)
                        | Regex::AssertNegative(..) => continue,
                        other => return Self::first_into(other, out, depth + 1),
                    }
                }
                false
            }
            _ => false,
        }
    }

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

/// False when `pred` matches ASCII characters only.
pub fn may_be_wide(pred: &CharPred) -> bool {
    use super::characters::CharClass;
    match pred {
        CharPred::Is(x) => *x >= 128,
        CharPred::Range(_, hi) => *hi >= 128,
        CharPred::AnyOf(cs) => cs.iter().any(|c| *c >= 128),
        CharPred::Class(CharClass::Digit | CharClass::HexDigit | CharClass::Ascii) => false,
        CharPred::Set { items, fold: false } => items.iter().any(may_be_wide),
        // A case-insensitive test can match a character that is not ASCII
        // and maps to an ASCII one.
        CharPred::IsFold(_) | CharPred::Class(_) | CharPred::Not(_) | CharPred::Set { .. } => true,
    }
}

/// The states that a node receives or gives, in path order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Any states.
    Many,
    /// The offsets of the states never grow in path order, and the
    /// character at the offset of each state but the first is in the set.
    /// With the empty set, there is at most one state.
    Mono(Chars),
}

const ONE: Kind = Kind::Mono(Chars::NONE);

/// Whether the depth-first search gives the result of the set search, as
/// in the module comment, for `re` with the states `input`. Returns the
/// states that `re` gives.
///
/// A repetition must receive [`Kind::Mono`] states. When two of its entry
/// states reach the same state, the set search keeps the one that got
/// there in fewer passes, which is the one with the larger entry offset:
/// with offsets that never grow in path order, that is also the preferred
/// one. Equal states have the same futures, so the dropped one changes
/// nothing.
#[cold]
#[inline(never)]
fn check(re: &Regex, input: Kind, depth: usize) -> Option<Kind> {
    if depth > MAX_TREE_DEPTH {
        return None;
    }
    let depth = depth + 1;
    match re {
        Regex::MatchConcat(items) => items.iter().try_fold(input, |k, r| check(r, k, depth)),
        Regex::MatchAlt(..) => {
            let mut node = re;
            let mut alts = Vec::new();
            while let Regex::MatchAlt(a, b) = node {
                alts.push(a.as_ref());
                node = b;
            }
            alts.push(node);
            // An optional part `X?` whose first character cannot be at a
            // state but the first: only the first state enters `X`, and the
            // states of `X` come before the states that skip it.
            if let ([x, Regex::MatchNull], Kind::Mono(f)) = (alts.as_slice(), input)
                && let Some(d) = Chars::first(x)
                && d.disjoint(f)
            {
                return Some(match check(x, ONE, depth)? {
                    Kind::Mono(fx) => Kind::Mono(fx.union(d).union(f)),
                    Kind::Many => Kind::Many,
                });
            }
            let mut out = Chars::NONE;
            let mut mono = true;
            for alt in &alts {
                match check(alt, input, depth)? {
                    Kind::Mono(f) => out = out.union(f),
                    Kind::Many => mono = false,
                }
            }
            // With one state and first characters that exclude each other,
            // at most one alternative gives states.
            let mut seen = Chars::NONE;
            let disjoint = input == ONE
                && mono
                && alts.iter().all(|a| {
                    Chars::first(a).is_some_and(|f| {
                        let apart = f.disjoint(seen);
                        seen = seen.union(f);
                        apart
                    })
                });
            Some(if disjoint {
                Kind::Mono(out)
            } else {
                Kind::Many
            })
        }
        Regex::MatchSome(body) => {
            let Kind::Mono(f) = input else {
                return None;
            };
            let c = Chars::of(&one_char(body)?);
            // An entry state but the first is before a character of `f`,
            // which the body does not match, so it gives no state.
            Some(if c.disjoint(f) {
                Kind::Mono(c.union(f))
            } else {
                Kind::Many
            })
        }
        Regex::Lazy(inner) => match inner.as_ref() {
            Regex::MatchSome(_) => {
                check(inner, input, depth)?;
                Some(Kind::Many)
            }
            _ => None,
        },
        Regex::MatchCapture(group, r) => {
            if *group >= GROUPS {
                return None;
            }
            if input == ONE {
                check(r, ONE, depth)
            } else {
                check(r, Kind::Many, depth)?;
                Some(Kind::Many)
            }
        }
        Regex::AssertPositive(Direction::Forward, r)
        | Regex::AssertNegative(Direction::Forward, r) => {
            check(r, ONE, depth)?;
            Some(input)
        }
        Regex::Possessive(r) => {
            check(r, ONE, depth)?;
            Some(if input == ONE { ONE } else { Kind::Many })
        }
        Regex::MatchChar(_) | Regex::MatchAnyChar => Some(match input {
            Kind::Mono(f) if Chars::of(&one_char(re)?).disjoint(f) => ONE,
            Kind::Mono(_) => Kind::Mono(Chars::ALL),
            Kind::Many => Kind::Many,
        }),
        Regex::MatchNull
        | Regex::AssertBeginning
        | Regex::AssertEnd
        | Regex::AssertWordBoundary => Some(input),
        Regex::AssertPositive(Direction::Backward, _)
        | Regex::AssertNegative(Direction::Backward, _)
        | Regex::MatchDynamic(_)
        | Regex::MatchCaptured(..)
        | Regex::Subroutine(_) => None,
    }
}

/// The test of a node that consumes exactly one character.
fn one_char(re: &Regex) -> Option<Pred> {
    match re {
        Regex::MatchChar(p) => Some(Pred::new(Some(p))),
        Regex::MatchAnyChar => Some(Pred::new(None)),
        _ => None,
    }
}

fn exact_ascii_byte(pred: &Pred) -> Option<u8> {
    if pred.ascii.count_ones() != 1 {
        return None;
    }
    let other = pred.other.as_ref()?;
    if may_be_wide(other) {
        return None;
    }
    Some(pred.ascii.trailing_zeros() as u8)
}

#[cold]
#[inline(never)]
fn build(re: &Regex, captures: &mut bool) -> Option<Node> {
    Some(match re {
        Regex::MatchChar(_) | Regex::MatchAnyChar => Node::Char(one_char(re)?),
        Regex::MatchConcat(items) => {
            // The parts in one list: a nested sequence or a null part adds
            // nothing to the search. Adjacent exact ASCII characters collapse
            // into one `Node::Lit` slice check.
            let mut raw_parts = Vec::with_capacity(items.len());
            for item in items {
                match build(item, captures)? {
                    Node::Null => {}
                    Node::Seq(inner) => raw_parts.extend(inner.into_vec()),
                    other => raw_parts.push(other),
                }
            }
            let mut parts: Vec<Node> = Vec::with_capacity(raw_parts.len());
            let mut lit_buf: Vec<u8> = Vec::new();
            let flush_lit = |parts: &mut Vec<Node>, lit_buf: &mut Vec<u8>| {
                if lit_buf.len() >= 2 {
                    parts.push(Node::Lit(std::mem::take(lit_buf).into_boxed_slice()));
                } else if let Some(b) = lit_buf.pop() {
                    parts.push(Node::Char(Pred {
                        ascii: 1u128 << b,
                        other: Some(CharPred::Is(u32::from(b))),
                    }));
                }
            };
            for part in raw_parts {
                match &part {
                    Node::Char(pred) if exact_ascii_byte(pred).is_some() => {
                        if let Some(b) = exact_ascii_byte(pred) {
                            lit_buf.push(b);
                        }
                    }
                    Node::Lit(bytes) => lit_buf.extend_from_slice(bytes),
                    _ => {
                        flush_lit(&mut parts, &mut lit_buf);
                        parts.push(part);
                    }
                }
            }
            flush_lit(&mut parts, &mut lit_buf);
            match parts.len() {
                0 => Node::Null,
                1 => parts.pop()?,
                _ => Node::Seq(parts.into_boxed_slice()),
            }
        }
        Regex::MatchAlt(..) => {
            let mut node = re;
            let mut alts = Vec::new();
            while let Regex::MatchAlt(a, b) = node {
                alts.push(build(a, captures)?);
                node = b;
            }
            alts.push(build(node, captures)?);
            Node::Alt(alts.into_boxed_slice())
        }
        Regex::MatchSome(body) => Node::Repeat {
            pred: one_char(body)?,
            lazy: false,
        },
        Regex::Lazy(inner) => match inner.as_ref() {
            Regex::MatchSome(body) => Node::Repeat {
                pred: one_char(body)?,
                lazy: true,
            },
            _ => return None,
        },
        Regex::MatchCapture(group, r) => {
            *captures = true;
            Node::Capture(*group, Box::new(build(r, captures)?))
        }
        Regex::AssertPositive(Direction::Forward, r) => Node::Ahead {
            negative: false,
            body: Box::new(build(r, captures)?),
        },
        Regex::AssertNegative(Direction::Forward, r) => Node::Ahead {
            negative: true,
            body: Box::new(build(r, captures)?),
        },
        Regex::Possessive(r) => Node::Atomic(Box::new(build(r, captures)?)),
        Regex::MatchNull => Node::Null,
        Regex::AssertBeginning => Node::Begin,
        Regex::AssertEnd => Node::End,
        Regex::AssertWordBoundary => Node::Boundary,
        Regex::AssertPositive(Direction::Backward, _)
        | Regex::AssertNegative(Direction::Backward, _)
        | Regex::MatchDynamic(_)
        | Regex::MatchCaptured(..)
        | Regex::Subroutine(_) => return None,
    })
}
