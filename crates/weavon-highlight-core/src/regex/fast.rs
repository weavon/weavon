//! Hot backtracking matcher execution for compiled [`Fast`] patterns.
//! Construction and soundness analysis live in `weavon-highlight` (`opt-level = "z"`).

use super::Limit;
use super::characters::CharPred;

mod backtrack;
pub mod direct;

use backtrack::{Cont, Run};
pub use direct::{Direct, DirectCaptureAlt2};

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
pub struct Pred {
    pub ascii: u128,
    /// `None` for `.`, which accepts each character.
    pub other: Option<CharPred>,
}

impl Pred {
    #[inline(always)]
    pub(crate) fn matches(&self, c: char) -> bool {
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
pub enum Node {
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
    /// Constructs a [`Fast`] matcher from pre-analyzed parts built by
    /// `weavon-highlight`.
    pub fn from_parts(
        root: Node,
        direct: Option<Direct>,
        direct_capture: Option<DirectCaptureAlt2>,
        captures: bool,
    ) -> Self {
        Self {
            root,
            direct,
            direct_capture,
            captures,
        }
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
