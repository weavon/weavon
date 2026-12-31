use std::num::NonZeroU32;

use super::*;

const UNMATCHED_END_BIT: u32 = 1 << 31;
const END_INDEX_MASK: u32 = !UNMATCHED_END_BIT;

struct OpenGroup {
    index: usize,
    env_depth: isize,
    min_env_depth: isize,
}

impl Parser<'_, '_> {
    pub fn group_ends(&self) -> &GroupEnds {
        self.group_ends
            .get_or_init(|| self.match_groups(&self.tokens))
    }

    pub fn match_groups(&self, tokens: &[Tok]) -> GroupEnds {
        if self.late.get() || self.is_late() {
            return GroupEnds(Vec::new());
        }
        match_groups_inner(tokens, !self.native_features, self.context, Some(self)).unwrap_or_else(
            |_| {
                self.late.set(true);
                GroupEnds(Vec::new())
            },
        )
    }
}

#[cold]
#[inline(never)]
pub(crate) fn match_literal_groups(tokens: &[Tok], context: &Context) -> R<GroupEnds> {
    match_groups_inner(tokens, false, context, None)
}

#[inline(never)]
fn match_groups_inner(
    tokens: &[Tok],
    compat: bool,
    context: &Context,
    parser: Option<&Parser<'_, '_>>,
) -> R<GroupEnds> {
    let literal_only = parser.is_none();
    let mut open: Vec<OpenGroup> = Vec::new();
    let mut ends = vec![None; tokens.len()];
    let mut env_depth = 0isize;
    let mut index = 0u32;
    for part in tokens.chunks(DEADLINE_STEPS) {
        if context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        for tok in part {
            let tag = if literal_only {
                tok.literal_tag()
            } else {
                tok.tag()
            };
            match tag {
                KindTag::Open => open.push(OpenGroup {
                    index: index as usize,
                    env_depth,
                    min_env_depth: env_depth,
                }),
                KindTag::Close => {
                    if let Some(frame) = open.pop() {
                        let unmatched = !literal_only && frame.min_env_depth < frame.env_depth;
                        if !literal_only && let Some(parent) = open.last_mut() {
                            parent.min_env_depth = parent.min_env_depth.min(frame.min_env_depth);
                        }
                        if let Some(end) = ends.get_mut(frame.index) {
                            let encoded = index | if unmatched { UNMATCHED_END_BIT } else { 0 };
                            *end = NonZeroU32::new(encoded);
                        }
                    }
                }
                KindTag::Word => {
                    if let Some(p) = parser {
                        let len = tok.span.len();
                        if len == 4 && p.is_word(tok, "end") {
                            env_depth -= 1;
                            if let Some(top) = open.last_mut()
                                && env_depth < top.min_env_depth
                            {
                                top.min_env_depth = env_depth;
                            }
                        } else if len == 6 && p.is_word(tok, "begin") {
                            env_depth += 1;
                        } else if compat && len == 7 {
                            if p.is_word(tok, "bgroup") {
                                open.push(OpenGroup {
                                    index: index as usize,
                                    env_depth,
                                    min_env_depth: env_depth,
                                });
                            } else if p.is_word(tok, "egroup")
                                && let Some(frame) = open.pop()
                            {
                                let unmatched = frame.min_env_depth < frame.env_depth;
                                if let Some(parent) = open.last_mut() {
                                    parent.min_env_depth =
                                        parent.min_env_depth.min(frame.min_env_depth);
                                }
                                if let Some(end) = ends.get_mut(frame.index) {
                                    let encoded =
                                        index | if unmatched { UNMATCHED_END_BIT } else { 0 };
                                    *end = NonZeroU32::new(encoded);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            index += 1;
        }
    }
    Ok(GroupEnds(ends))
}

/// The group depth before each input token, in one pass. With it, a scan
/// for the close of open groups is one lookup. See
/// [`Parser::group_word_unclosed_in_input`].
#[derive(Default)]
pub struct GroupDepths {
    /// The depth before each token, and after the last token.
    before: Vec<i64>,
    /// The smallest depth from each token on.
    least_from: Vec<i64>,
    /// The position of each open, in order.
    opens: Vec<usize>,
    last_end: Option<usize>,
}

impl GroupDepths {
    pub fn new(kinds: impl Iterator<Item = Kind>) -> Self {
        Self::new_with_ends(kinds.map(|kind| (kind, false)))
    }

    pub fn new_with_ends(items: impl Iterator<Item = (Kind, bool)>) -> Self {
        Self::new_with_ends_checked(items, &mut || true)
    }

    pub fn new_with_ends_checked(
        items: impl Iterator<Item = (Kind, bool)>,
        keep_going: &mut dyn FnMut() -> bool,
    ) -> Self {
        let mut before = Vec::new();
        let mut opens = Vec::new();
        let mut depth = 0i64;
        let mut last_end = None;
        for (at, (kind, is_end)) in items.enumerate() {
            if at & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && !keep_going() {
                return Self::default();
            }
            before.push(depth);
            if is_end {
                last_end = Some(at);
            }
            match kind {
                Kind::Open => {
                    depth += 1;
                    opens.push(at);
                }
                Kind::Close => depth -= 1,
                _ => {}
            }
        }
        before.push(depth);
        if !keep_going() {
            return Self::default();
        }
        let mut least_from = Vec::with_capacity(before.len());
        for chunk in before.chunks(DEADLINE_STEPS) {
            if !keep_going() {
                return Self::default();
            }
            least_from.extend_from_slice(chunk);
        }
        for chunk in least_from.rchunks_mut(DEADLINE_STEPS) {
            if !keep_going() {
                return Self::default();
            }
            for least in chunk.iter_mut().rev() {
                depth = depth.min(*least);
                *least = depth;
            }
        }
        Self {
            before,
            least_from,
            opens,
            last_end,
        }
    }

    pub fn has_end_from(&self, position: usize) -> bool {
        self.last_end.is_some_and(|end| end >= position)
    }

    /// True when the tokens from `position` close `nesting` open groups. A
    /// close with no open group is not counted, so with `nesting` zero the
    /// count starts after the next open.
    pub fn closes(&self, position: usize, nesting: usize) -> bool {
        let (position, nesting) = if nesting == 0 {
            let next = self.opens.partition_point(|&open| open < position);
            match self.opens.get(next) {
                Some(&open) => (open + 1, 1),
                None => return false,
            }
        } else {
            (position, nesting)
        };
        let (Some(depth), Some(least)) = (self.before.get(position), self.least_from.get(position))
        else {
            return false;
        };
        *least <= depth - i64::try_from(nesting).unwrap_or(i64::MAX)
    }
}

pub struct GroupEnds(Vec<Option<NonZeroU32>>);

impl GroupEnds {
    pub fn of(&self, open: usize) -> Option<usize> {
        self.entry(open).map(|(end, _)| end)
    }

    pub fn entry(&self, open: usize) -> Option<(usize, bool)> {
        let raw = (*self.0.get(open)?)?.get();
        Some((
            (raw & END_INDEX_MASK) as usize,
            raw & UNMATCHED_END_BIT != 0,
        ))
    }

    pub fn closes_cleanly(&self, open: usize) -> bool {
        self.entry(open)
            .is_some_and(|(_, unmatched_end)| !unmatched_end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::tokenize;

    /// The forward scan that [`GroupDepths::closes`] answers with one
    /// lookup.
    fn scan_closes(tokens: &[Tok], position: usize, mut nesting: usize) -> bool {
        for tok in &tokens[position..] {
            match tok.kind() {
                Kind::Open => nesting += 1,
                Kind::Close if nesting == 1 => return true,
                Kind::Close => nesting = nesting.saturating_sub(1),
                _ => {}
            }
        }
        false
    }

    /// At each position and for each count of open groups, the depths give
    /// the answer of the forward scan.
    #[test]
    fn group_depths_give_the_answer_of_the_scan() {
        const PARTS: [&str; 6] = ["{", "}", "a", "\\begingroup ", "\\endgroup ", "\n\n"];
        let mut state = 12_345u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap_or(0) % bound
        };
        for _ in 0..2_000 {
            let input: String = (0..next(24)).map(|_| PARTS[next(PARTS.len())]).collect();
            let mut pool = TextPool::default();
            let tokens = tokenize(&input, &mut pool, false, &Context::pure())
                .expect("tokens")
                .tokens;
            let depths = GroupDepths::new(tokens.iter().map(Tok::kind));
            for position in 0..=tokens.len() {
                for nesting in 0..4 {
                    assert_eq!(
                        depths.closes(position, nesting),
                        scan_closes(&tokens, position, nesting),
                        "{input:?} at {position} with {nesting} open"
                    );
                }
            }
        }
    }
}
