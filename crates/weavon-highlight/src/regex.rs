//! Cold regex compilation, fallback set matching, and analysis compiled at `opt-level = "z"`.

use std::collections::HashMap;

#[cfg(test)]
mod bound_tests;
mod compile;
mod fast_compile;
#[cfg(test)]
mod fast_tests;
mod match_set;
mod ordered;
mod search;
#[cfg(test)]
mod tests;

use crate::tokenizer::static_prefix::Prefix2;
#[cfg(test)]
pub(crate) use weavon_highlight_core::regex::is_word_char;
pub(crate) use weavon_highlight_core::regex::{
    AddressHasher, Arrivals, BOUNDARIES, CharPred, Compiled, DEADLINE_STEPS, Direction, Failed,
    FirstChars, Key, Limit, LineMemory, MAX_FIRST_DEPTH, ProgramCell, Regex, RegexHooks,
    RegexMatch, Search, characters, fast,
};

pub(crate) use compile::compile_expression;
use compile::{MAX_TREE_DEPTH, MAX_TREE_NODES, children, too_large};
use fast_compile::{compile_fast, may_be_wide};
pub(crate) use match_set::match_budgeted;
#[cfg(test)]
pub(crate) use match_set::set_search;
#[cfg(test)]
pub(crate) use search::with_probe_check;
use search::{ordered_search_applies, probe_applies};

/// Cold regex compilation, fallback set matching, dynamic substitution, and
/// cold index/table building hooks passed into `weavon-highlight-core`.
pub(crate) const COLD_HOOKS: RegexHooks = RegexHooks {
    compile,
    match_budgeted,
    substitute_dynamic,
    capturing_groups,
    build_rule_index: crate::tokenizer::rule_index::build_rule_index,
    build_keyword_group: crate::syntax::build_keyword_group,
};

/// The first characters of the matches of `re`, or `None` when the pattern
/// can match the empty string, or when its first step is not one simple
/// character.
pub(crate) fn first_chars(re: &Regex) -> Option<FirstChars> {
    let mut preds = Vec::new();
    first_into(re, &mut preds, 0).then(|| FirstChars::new(preds))
}

fn first_into(re: &Regex, out: &mut Vec<CharPred>, depth: usize) -> bool {
    if depth > MAX_FIRST_DEPTH {
        return false;
    }
    match re {
        Regex::MatchChar(p) => {
            out.push(p.clone());
            true
        }
        Regex::MatchAlt(a, b) => first_into(a, out, depth + 1) && first_into(b, out, depth + 1),
        Regex::MatchSome(r) | Regex::Lazy(r) | Regex::Possessive(r) | Regex::MatchCapture(_, r) => {
            first_into(r, out, depth + 1)
        }
        Regex::MatchConcat(items) => {
            for item in items {
                match item {
                    Regex::AssertBeginning
                    | Regex::AssertEnd
                    | Regex::AssertWordBoundary
                    | Regex::AssertPositive(..)
                    | Regex::AssertNegative(..) => continue,
                    other => return first_into(other, out, depth + 1),
                }
            }
            false
        }
        _ => false,
    }
}

#[cold]
#[inline(never)]
pub(crate) fn compile(
    pattern: &str,
    case_sensitive: bool,
    minimal: bool,
) -> Result<Compiled, String> {
    let expression = compile_expression(pattern, case_sensitive, minimal)?;
    let first = first_chars_of_match(&expression);
    let must_have = required_ascii_mask(&expression, 0).filter(|&mask| {
        mask.count_ones() <= 6
            && first
                .as_ref()
                .is_none_or(|f| (f.ascii & !mask) != 0 || f.preds.iter().any(may_be_wide))
    });
    let fast = compile_fast(&expression);
    // `Fast::new` rejects subroutines and dynamic placeholders, so `groups`,
    // `ordered`, and `probe` are only needed when falling back to `match_budgeted`.
    let (groups, ordered, probe) = if fast.is_some() {
        (HashMap::new(), None, None)
    } else {
        (
            capturing_groups(&expression),
            Some(ordered_search_applies(&expression)),
            Some(probe_applies(&expression)),
        )
    };
    Ok(Compiled {
        groups,
        first,
        second: second_chars_of_match(&expression),
        must_have,
        fast,
        ordered,
        probe,
        program: ProgramCell::default(),
        expression,
    })
}

fn prefix2_of(re: &Regex, depth: usize) -> Option<Prefix2> {
    if depth > MAX_FIRST_DEPTH {
        return None;
    }
    match re {
        Regex::MatchChar(p) => Some(Prefix2::single(p.ascii_bits(), may_be_wide(p))),
        Regex::MatchAnyChar => Some(Prefix2::single(u128::MAX, true)),
        Regex::MatchNull
        | Regex::AssertBeginning
        | Regex::AssertEnd
        | Regex::AssertWordBoundary
        | Regex::AssertPositive(..)
        | Regex::AssertNegative(..) => Some(Prefix2::EPS),
        Regex::MatchCapture(_, r) | Regex::Possessive(r) => prefix2_of(r, depth + 1),
        Regex::MatchSome(r) | Regex::Lazy(r) => {
            let one = prefix2_of(r, depth + 1)?;
            // `r+` is `r` followed by zero or more `r`s; for the first 2 bytes,
            // repeating at most twice captures all possible byte-0 and byte-1 values.
            let two = one.concat(one);
            Some(one.alt(two))
        }
        Regex::MatchAlt(a, b) => Some(prefix2_of(a, depth + 1)?.alt(prefix2_of(b, depth + 1)?)),
        Regex::MatchConcat(items) => {
            let mut acc = Prefix2::EPS;
            for item in items {
                acc = acc.concat(prefix2_of(item, depth + 1)?);
            }
            Some(acc)
        }
        Regex::MatchDynamic(_) | Regex::MatchCaptured(..) | Regex::Subroutine(_) => None,
    }
}

fn second_chars_of_match(re: &Regex) -> Option<(u128, bool)> {
    let p = prefix2_of(re, 0)?;
    if p.min_len >= 2 && !p.b0_wide && !(p.b1_ascii == u128::MAX && p.b1_wide) {
        Some((p.b1_ascii, p.b1_wide))
    } else {
        None
    }
}

/// The first characters of the matches of `re`, also through optional
/// parts: the first characters of `a?b` are those of `a` and of `b`.
/// `None` when the pattern can match the empty string or when a possible
/// first step is not one simple character.
fn first_chars_of_match(re: &Regex) -> Option<FirstChars> {
    let mut preds = Vec::new();
    (nullable_first_into(re, &mut preds, 0) == Some(false)).then(|| FirstChars::new(preds))
}

/// Adds the characters that can start a non-empty match of `re` to `out`.
/// Returns a small ASCII byte bitmask where every match of `re` must contain at
/// least one byte from the mask, or `None` if unknown or not purely ASCII.
fn required_ascii_mask(re: &Regex, depth: usize) -> Option<u128> {
    if depth > MAX_FIRST_DEPTH {
        return None;
    }
    match re {
        Regex::MatchChar(p) => {
            if may_be_wide(p) {
                return None;
            }
            let mask = p.ascii_bits();
            (mask != 0).then_some(mask)
        }
        Regex::MatchSome(r) | Regex::Lazy(r) | Regex::Possessive(r) | Regex::MatchCapture(_, r) => {
            required_ascii_mask(r, depth + 1)
        }
        Regex::MatchAlt(a, b) => {
            Some(required_ascii_mask(a, depth + 1)? | required_ascii_mask(b, depth + 1)?)
        }
        Regex::MatchConcat(items) => {
            let mut best: Option<u128> = None;
            for item in items {
                if let Some(m) = required_ascii_mask(item, depth + 1)
                    && best.is_none_or(|b| m.count_ones() < b.count_ones())
                {
                    best = Some(m);
                }
            }
            best
        }
        _ => None,
    }
}

/// The result tells whether `re` can match the empty string; `None` when
/// the first characters are not known.
fn nullable_first_into(re: &Regex, out: &mut Vec<CharPred>, depth: usize) -> Option<bool> {
    if depth > MAX_FIRST_DEPTH {
        return None;
    }
    match re {
        Regex::MatchChar(p) => {
            out.push(p.clone());
            Some(false)
        }
        Regex::MatchNull
        | Regex::AssertBeginning
        | Regex::AssertEnd
        | Regex::AssertWordBoundary
        | Regex::AssertPositive(..)
        | Regex::AssertNegative(..) => Some(true),
        Regex::MatchAlt(a, b) => {
            let a = nullable_first_into(a, out, depth + 1)?;
            let b = nullable_first_into(b, out, depth + 1)?;
            Some(a || b)
        }
        Regex::MatchSome(r) | Regex::Lazy(r) | Regex::Possessive(r) | Regex::MatchCapture(_, r) => {
            nullable_first_into(r, out, depth + 1)
        }
        Regex::MatchConcat(items) => {
            for item in items {
                if !nullable_first_into(item, out, depth + 1)? {
                    return Some(false);
                }
            }
            Some(true)
        }
        Regex::MatchAnyChar
        | Regex::MatchDynamic(_)
        | Regex::MatchCaptured(..)
        | Regex::Subroutine(_) => None,
    }
}

/// The capturing groups of a pattern by number, with the whole pattern at
/// key 0. For a number that occurs more than once (`(?|...)`), the first
/// group in pattern order wins, as with Haskell's left-biased union.
#[cold]
#[inline(never)]
pub(crate) fn capturing_groups(re: &Regex) -> HashMap<usize, Regex> {
    let mut captures = Vec::new();
    let mut calls = false;
    let mut stack = Vec::with_capacity(16);
    stack.push(re);
    while let Some(node) = stack.pop() {
        match node {
            Regex::MatchCapture(i, inner) => {
                captures.push((*i, inner));
                stack.push(inner);
            }
            Regex::MatchAlt(a, b) => {
                stack.push(b);
                stack.push(a);
            }
            _ => {
                calls |= matches!(node, Regex::Subroutine(_));
                stack.extend(children(node).iter().rev());
            }
        }
    }
    let mut groups = HashMap::new();
    if calls {
        for (i, inner) in captures {
            groups.entry(i).or_insert_with(|| inner.as_ref().clone());
        }
        groups.insert(0, re.clone());
    }
    groups
}

/// Replaces each `%N` with the literal text of capture N. A missing
/// capture gives no match. The replacement is case sensitive and leaves
/// placeholders inside `Possessive` and `Lazy` unchanged.
///
/// Checks the node and byte budgets before cloning the tree or expanding
/// captures. The budgets include the copies made for the group table.
#[cold]
#[inline(never)]
pub(crate) fn substitute_dynamic<'c>(
    re: &Regex,
    capture: &dyn Fn(usize) -> Option<&'c str>,
) -> Result<Option<Regex>, String> {
    let mut nodes = 0;
    let mut bytes = 0;
    let mut replacements = Vec::new();
    // The result tree and group 0 each contain the full pattern.
    let mut pending = Vec::with_capacity(16);
    pending.push((re, 1, 2, true));
    while let Some((node, depth, copies, substitute)) = pending.pop() {
        let (size, depth) = match node {
            Regex::MatchDynamic(n) if substitute => {
                let Some(text) = capture(*n) else {
                    return Ok(None);
                };
                bytes += text.len().saturating_mul(copies).min(MAX_TREE_NODES + 1);
                if bytes > MAX_TREE_NODES {
                    return Err(weavon_ast::join_text!(
                        "captured text exceeds ",
                        MAX_TREE_NODES,
                        " bytes"
                    ));
                }
                replacements.push(text);
                if text.is_empty() {
                    (1, depth)
                } else {
                    // A concatenation contains the characters and a null node.
                    (text.chars().count() + 2, depth + 1)
                }
            }
            Regex::MatchAlt(a, b) => {
                pending.push((b, depth + 1, copies, substitute));
                pending.push((a, depth + 1, copies, substitute));
                (1, depth)
            }
            _ => {
                let copies = copies + usize::from(matches!(node, Regex::MatchCapture(..)));
                let substitute =
                    substitute && !matches!(node, Regex::Possessive(_) | Regex::Lazy(_));
                pending.extend(
                    children(node)
                        .iter()
                        .rev()
                        .map(|child| (child, depth + 1, copies, substitute)),
                );
                (1, depth)
            }
        };
        nodes += size * copies;
        if nodes > MAX_TREE_NODES || depth > MAX_TREE_DEPTH {
            return Err(too_large());
        }
    }

    // An explicit stack instead of recursion: the tree can be
    // `MAX_TREE_DEPTH` levels deep.
    let mut out = re.clone();
    let mut replacements = replacements.into_iter();
    let mut stack = Vec::with_capacity(16);
    stack.push(&mut out);
    while let Some(node) = stack.pop() {
        if matches!(node, Regex::MatchDynamic(_)) {
            let Some(text) = replacements.next() else {
                return Ok(None);
            };
            *node = Regex::MatchConcat(
                text.chars()
                    .map(|c| Regex::MatchChar(CharPred::is(c)))
                    .chain([Regex::MatchNull])
                    .collect(),
            );
            continue;
        }
        match node {
            Regex::MatchAlt(a, b) => {
                stack.push(b);
                stack.push(a);
            }
            Regex::MatchConcat(items) => stack.extend(items.iter_mut().rev()),
            Regex::MatchSome(r)
            | Regex::MatchCapture(_, r)
            | Regex::AssertPositive(_, r)
            | Regex::AssertNegative(_, r) => stack.push(r),
            _ => {}
        }
    }
    Ok(Some(out))
}

/// Matches `re` at the start of `input` and returns the match that PCRE
/// finds first. Computes the capturing groups for subroutine calls.
#[cfg(test)]
pub(crate) fn match_regex(re: &Regex, input: &str) -> Option<RegexMatch> {
    match_with_groups(&capturing_groups(re), re, input)
}

/// Like [`match_regex`] with the groups from [`capturing_groups`], so that
/// a caller can compute them once per pattern.
#[cfg(test)]
pub(crate) fn match_with_groups(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
) -> Option<RegexMatch> {
    tests::run_match(groups, re, input, tests::MAX_STEPS)
}
