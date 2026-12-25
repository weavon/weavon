//! Cold analysis and construction of [`fast::Fast`] patterns compiled at
//! `opt-level = "z"`.
//!
//! The set search takes the final state with the smallest path. For the
//! patterns of [`compile_fast`], that state is the first final state of a
//! depth-first search that tries the choices in path order:
//!
//! - each repetition has a body of one character, and the offsets of its
//!   entry states never grow in path order (see `check`);
//! - no back-reference, subroutine call, `%N` or look-behind occurs.

use weavon_ast::slicing::SliceExt as _;

use super::characters::{CharClass, CharPred};
use super::fast::{Direct, DirectCaptureAlt2, Fast, GROUPS, Node, Pred};
use super::{Direction, MAX_FIRST_DEPTH, Regex};

/// The deepest pattern tree that [`compile_fast`] accepts.
const MAX_TREE_DEPTH: usize = 64;

/// False when `pred` matches ASCII characters only.
pub(crate) fn may_be_wide(pred: &CharPred) -> bool {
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

/// Builds a [`Fast`] matcher for `re`, or `None` when depth-first search could
/// disagree with the set search.
#[cold]
#[inline(never)]
pub(crate) fn compile_fast(re: &Regex) -> Option<Fast> {
    check(re, ONE, 0)?;
    let mut captures = false;
    let root = build(re, &mut captures)?;
    let direct = (!captures).then(|| direct_from_node(&root)).flatten();
    let direct_capture = captures.then(|| direct_capture_from_node(&root)).flatten();
    Some(Fast::from_parts(root, direct, direct_capture, captures))
}

fn pred_new(pred: Option<&CharPred>) -> Pred {
    let ascii = match pred {
        None => u128::MAX,
        Some(p) => p.ascii_bits(),
    };
    Pred {
        ascii,
        other: pred.cloned(),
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

    fn first(re: &Regex) -> Option<Chars> {
        let mut acc = Chars::NONE;
        Self::first_into(re, &mut acc, 0).then_some(acc)
    }

    fn first_into(re: &Regex, out: &mut Chars, depth: usize) -> bool {
        if depth > MAX_FIRST_DEPTH {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Many,
    Mono(Chars),
}

const ONE: Kind = Kind::Mono(Chars::NONE);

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

fn one_char(re: &Regex) -> Option<Pred> {
    match re {
        Regex::MatchChar(p) => Some(pred_new(Some(p))),
        Regex::MatchAnyChar => Some(pred_new(None)),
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

#[cold]
#[inline(never)]
fn direct_from_node(node: &Node) -> Option<Direct> {
    match node {
        Node::Lit(bytes) => Some(Direct::Lit(bytes.clone())),
        Node::Repeat { pred, lazy: false } => Some(Direct::Repeat(pred.clone())),
        Node::Seq(items) => match items.as_ref() {
            [Node::Char(first), Node::Alt(alts)] => match alts.as_ref() {
                [
                    Node::Repeat {
                        pred: rest,
                        lazy: false,
                    },
                    Node::Null,
                ] => Some(Direct::CharThenRepeat {
                    first: first.clone(),
                    rest: rest.clone(),
                }),
                _ => None,
            },
            [Node::Char(first), Node::Alt(alts1), Node::Alt(alts2)] => {
                match (alts1.as_ref(), alts2.as_ref()) {
                    (
                        [
                            Node::Repeat {
                                pred: rest,
                                lazy: false,
                            },
                            Node::Null,
                        ],
                        [Node::Char(opt), Node::Null],
                    ) if Chars::of(rest).disjoint(Chars::of(opt)) => Some(Direct::CharRepeatOpt {
                        first: first.clone(),
                        rest: rest.clone(),
                        opt: opt.clone(),
                    }),
                    _ => None,
                }
            }
            [
                Node::Char(first),
                Node::Char(second),
                Node::Repeat {
                    pred: rest,
                    lazy: false,
                },
            ] => Some(Direct::Char2Repeat {
                first: first.clone(),
                second: second.clone(),
                rest: rest.clone(),
            }),
            _ => None,
        },
        _ => None,
    }
}

fn ascii_lit(node: &Node) -> Option<Box<[u8]>> {
    match node {
        Node::Lit(bytes) if !bytes.is_empty() && bytes.iter().all(|&b| b < 128) => {
            Some(bytes.clone())
        }
        Node::Char(pred)
            if pred.ascii.count_ones() == 1
                && pred.other.as_ref().is_none_or(|p| !may_be_wide(p)) =>
        {
            let b = pred.ascii.trailing_zeros() as u8;
            Some(Box::from([b]))
        }
        _ => None,
    }
}

#[cold]
#[inline(never)]
fn direct_capture_from_node(node: &Node) -> Option<DirectCaptureAlt2> {
    let (prefix, cap_node) = match node {
        Node::Capture(..) => (None, node),
        Node::Seq(items) => match items.as_ref() {
            [Node::Alt(alts), cap @ Node::Capture(..)] => match alts.as_ref() {
                [Node::Char(p), Node::Null] => (Some(p.clone()), cap),
                _ => return None,
            },
            _ => return None,
        },
        _ => return None,
    };
    let Node::Capture(group, inner) = cap_node else {
        return None;
    };
    if *group >= GROUPS {
        return None;
    }
    let Node::Alt(alts) = inner.as_ref() else {
        return None;
    };
    let [a, b] = alts.as_ref() else {
        return None;
    };
    let lit1 = ascii_lit(a)?;
    let lit2 = ascii_lit(b)?;
    if let Some(p) = &prefix
        && ((p.ascii >> lit1.copy_at(0)) & 1 != 0 || (p.ascii >> lit2.copy_at(0)) & 1 != 0)
    {
        return None;
    }
    Some(DirectCaptureAlt2 {
        prefix,
        group: *group,
        lit1,
        lit2,
    })
}
