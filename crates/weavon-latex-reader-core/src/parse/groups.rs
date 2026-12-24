use std::num::NonZeroU32;

use super::*;

/// The group depth before each input token, in one pass. With it, a scan
/// for the close of open groups is one lookup. See
/// [`Parser::group_word_unclosed_in_input`].
pub struct GroupDepths {
    /// The depth before each token, and after the last token.
    before: Vec<i64>,
    /// The smallest depth from each token on.
    least_from: Vec<i64>,
    /// The position of each open, in order.
    opens: Vec<usize>,
}

impl GroupDepths {
    /// Counts the opens and the closes of `tokens` as `kind` gives them.
    pub fn new(tokens: &[Tok], kind: impl Fn(&Tok) -> Kind) -> Self {
        let mut before = Vec::with_capacity(tokens.len() + 1);
        let mut opens = Vec::new();
        let mut depth = 0i64;
        for (at, tok) in tokens.iter().enumerate() {
            before.push(depth);
            match kind(tok) {
                Kind::Open => {
                    depth += 1;
                    opens.push(at);
                }
                Kind::Close => depth -= 1,
                _ => {}
            }
        }
        before.push(depth);
        let mut least_from = before.clone();
        for least in least_from.iter_mut().rev() {
            depth = depth.min(*least);
            *least = depth;
        }
        Self {
            before,
            least_from,
            opens,
        }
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
        let end = *self.0.get(open)?;
        end.map(|end| end.get() as usize)
    }
}

/// The position of the `}` of each `{` of the input, in one pass.
pub fn match_groups(tokens: &[Tok]) -> GroupEnds {
    let mut open = Vec::new();
    let mut ends = vec![None; tokens.len()];
    for (index, tok) in tokens.iter().enumerate() {
        match tok.tag() {
            KindTag::Open => open.push(index),
            KindTag::Close => {
                if let Some(end) = open.pop().and_then(|start| ends.get_mut(start)) {
                    *end = NonZeroU32::new(index as u32);
                }
            }
            _ => {}
        }
    }
    GroupEnds(ends)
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
            let depths = GroupDepths::new(&tokens, Tok::kind);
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
