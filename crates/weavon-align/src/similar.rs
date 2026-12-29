//! Rules 3 (gap scope), 4 and 5: the pairs of one gap.

use std::collections::HashMap;
use std::sync::OnceLock;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::SortCold as _;
use weavon_ast::align::{Budget, add_words};
use weavon_scene::Role;

use crate::positions::Positions;

pub(crate) const THRESHOLD_PERCENT: u64 = 40;
pub(crate) const POSITIONAL_FLOOR_PERCENT: u32 = 25;
pub(crate) const SHORT_BLOCK_TOKENS: usize = 1;
pub(crate) const SPLIT_IN_PERCENT: u64 = 80;
pub(crate) const SPLIT_COVER_PERCENT: u64 = 50;
pub(crate) const JOIN_OWN_PERCENT: u64 = 50;
pub(crate) const POSTING_CAP: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Bag(Vec<u64>);

impl Bag {
    pub(crate) fn of_text(text: &str, budget: &mut Budget<'_>) -> Self {
        let mut tokens = Vec::new();
        Self::add_text(text, &mut tokens);
        budget.spend(text.len() / 8 + 1);
        Self::from_tokens(tokens)
    }

    pub(crate) fn add_text(text: &str, tokens: &mut Vec<u64>) {
        let mut folded = String::with_capacity(text.len());
        for word in text.split_whitespace() {
            if !folded.is_empty() {
                folded.push(' ');
            }
            folded.extend(
                word.chars()
                    .flat_map(char::to_lowercase)
                    .filter(|c| c.is_alphanumeric()),
            );
        }
        add_words(&folded, |token| tokens.push(token));
    }

    pub(crate) fn from_tokens(mut tokens: Vec<u64>) -> Self {
        tokens.sort_cold();
        tokens.dedup();
        Self(tokens)
    }

    pub(crate) fn union<'a>(bags: impl IntoIterator<Item = &'a Bag>) -> Self {
        let mut tokens = Vec::new();
        for bag in bags {
            tokens.extend_from_slice(&bag.0);
        }
        Self::from_tokens(tokens)
    }

    pub(crate) fn tokens(&self) -> &[u64] {
        &self.0
    }

    fn contains(&self, token: u64) -> bool {
        self.0.binary_search(&token).is_ok()
    }
}

const FUNCTION_WORDS: &str = "a about above after again against all am an and any are as at be \
    because been before being below between both but by can could did do does doing down during \
    each few for from further had has have having he her here hers him his how i if in into is it \
    its itself just me more most my no nor not now of off on once only or other our ours out over \
    own same she should so some such than that the their theirs them then there these they this \
    those through to too under until up very was we were what when where which while who whom why \
    will with would you your yours";

fn function_words() -> &'static Bag {
    static WORDS: OnceLock<Bag> = OnceLock::new();
    WORDS.get_or_init(|| {
        let mut out = Vec::new();
        add_words(FUNCTION_WORDS, |token| out.push(token));
        Bag::from_tokens(out)
    })
}

#[derive(Debug, Default)]
pub(crate) struct Rarity {
    leaves: u64,
    df: HashMap<u64, u32>,
}

impl Rarity {
    pub(crate) fn new<'a>(bags: impl IntoIterator<Item = &'a Bag>) -> Self {
        let mut rarity = Self::default();
        for bag in bags {
            rarity.add(bag);
        }
        rarity
    }

    fn add(&mut self, bag: &Bag) {
        self.leaves += 1;
        for &token in bag.tokens() {
            *self.df.entry(token).or_default() += 1;
        }
    }

    pub(crate) fn weight(&self, token: u64) -> u64 {
        if function_words().contains(token) {
            return 0;
        }
        let df = u64::from(self.df.get(&token).copied().unwrap_or(0).max(1));
        (log2_q16(self.leaves + df) - log2_q16(df)).max(1)
    }

    fn total(&self, tokens: &[u64]) -> u64 {
        tokens.iter().map(|&t| self.weight(t)).sum()
    }

    /// The weighted Dice score of two bags in percent. Two bags with only
    /// function words count each token as one.
    pub(crate) fn percent(&self, a: &Bag, b: &Bag, budget: &mut Budget<'_>) -> u32 {
        if a == b {
            return 100;
        }
        let (small, large) = if a.0.len() <= b.0.len() {
            (a, b)
        } else {
            (b, a)
        };
        if small.0.is_empty() || !budget.spend(small.0.len()) {
            return 0;
        }
        let common = || small.0.iter().filter(|&&token| large.contains(token));
        if common().next().is_none() {
            return 0;
        }
        budget.spend(a.0.len() + b.0.len());
        let mut num = 2 * common().map(|&token| self.weight(token)).sum::<u64>();
        let mut den = self.total(&a.0) + self.total(&b.0);
        if den == 0 {
            num = 2 * common().count() as u64;
            den = (a.0.len() + b.0.len()) as u64;
        }
        u32::try_from(num * 100 / den).unwrap_or(100)
    }
}

fn log2_q16(x: u64) -> u64 {
    let x = x.max(1);
    let int = u64::from(63 - x.leading_zeros());
    let mut mantissa: u128 = (u128::from(x) << 32) >> int;
    let mut frac = 0u64;
    for bit in (0..16).rev() {
        mantissa = (mantissa * mantissa) >> 32;
        if mantissa >= 2u128 << 32 {
            mantissa >>= 1;
            frac |= 1 << bit;
        }
    }
    (int << 16) | frac
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// A pair of the chain of rule 2.
    Chain,
    /// An equal key in the same gap (rule 3).
    Key,
    /// An edited block (rules 4 and 5).
    Edited,
}

pub(crate) struct Units<'a> {
    pub(crate) keys: &'a [u64],
    pub(crate) roles: &'a [Role],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Positional {
    None,
    Floor,
    Relaxed,
}

fn same_role(src: &Units<'_>, tree: &Units<'_>, s: u32, t: u32) -> bool {
    src.roles.copy_at(s as usize) == tree.roles.copy_at(t as usize)
}

fn is_short_pair(src_tokens: usize, tree_tokens: usize) -> bool {
    src_tokens <= SHORT_BLOCK_TOKENS || tree_tokens <= SHORT_BLOCK_TOKENS
}

fn is_container(role: Role) -> bool {
    matches!(
        role,
        Role::Table | Role::BulletList | Role::OrderedList | Role::DefinitionList
    )
}

fn allows_positional_fallback(
    ctx: &PairCtx<'_>,
    role: Role,
    src_tokens: usize,
    tree_tokens: usize,
) -> bool {
    ctx.positional == Positional::Relaxed
        || is_container(role)
        || is_short_pair(src_tokens, tree_tokens)
}

struct PairCtx<'a> {
    src: &'a Units<'a>,
    tree: &'a Units<'a>,
    positional: Positional,
    rarity: &'a Rarity,
}

fn pair_equal_count(
    ctx: &PairCtx<'_>,
    left_src: &[u32],
    left_tree: &[u32],
    bags: &mut dyn FnMut(Side, u32, &mut Budget<'_>) -> Bag,
    budget: &mut Budget<'_>,
    out: &mut Vec<(u32, u32, How)>,
) -> Option<(Vec<u32>, Vec<u32>)> {
    if left_src.len() == 1 {
        let (s, t) = (left_src.copy_at(0), left_tree.copy_at(0));
        if same_role(ctx.src, ctx.tree, s, t) {
            let role = ctx.src.roles.copy_at(s as usize);
            if ctx.positional == Positional::Relaxed || is_container(role) {
                out.push((s, t, How::Edited));
            } else {
                let s_bag = bags(Side::Source, s, budget);
                let t_bag = bags(Side::Tree, t, budget);
                if is_short_pair(s_bag.tokens().len(), t_bag.tokens().len())
                    || ctx.rarity.percent(&s_bag, &t_bag, budget) >= POSITIONAL_FLOOR_PERCENT
                {
                    out.push((s, t, How::Edited));
                }
            }
        }
        return None;
    }
    let mut next_src = Vec::new();
    let mut next_tree = Vec::new();
    let mut last_lens = (0usize, 0usize);
    for (&s, &t) in left_src.iter().zip(left_tree) {
        if same_role(ctx.src, ctx.tree, s, t) {
            let s_bag = bags(Side::Source, s, budget);
            let t_bag = bags(Side::Tree, t, budget);
            if ctx.rarity.percent(&s_bag, &t_bag, budget) >= POSITIONAL_FLOOR_PERCENT {
                out.push((s, t, How::Edited));
                continue;
            }
            last_lens = (s_bag.tokens().len(), t_bag.tokens().len());
        }
        next_src.push(s);
        next_tree.push(t);
    }
    if next_src.len() <= 1 {
        if let ([s], [t]) = (next_src.as_slice(), next_tree.as_slice())
            && same_role(ctx.src, ctx.tree, *s, *t)
            && allows_positional_fallback(
                ctx,
                ctx.src.roles.copy_at(*s as usize),
                last_lens.0,
                last_lens.1,
            )
        {
            out.push((*s, *t, How::Edited));
        }
        return None;
    }
    Some((next_src, next_tree))
}

fn pair_leftovers(
    ctx: &PairCtx<'_>,
    candidates: &[Candidate],
    scored: &[Scored],
    matched_src: &[bool],
    matched_tree: &[bool],
    out: &mut Vec<(u32, u32, How)>,
) {
    let rem_src: Vec<usize> = (0..candidates.len())
        .filter(|&ci| !matched_src.copy_at(ci))
        .collect();
    let rem_tree: Vec<usize> = (0..scored.len())
        .filter(|&ti| !matched_tree.copy_at(ti))
        .collect();
    if rem_src.len() != rem_tree.len() {
        return;
    }
    for (ci, ti) in rem_src.into_iter().zip(rem_tree) {
        let candidate = candidates.at(ci);
        let item = scored.at(ti);
        if same_role(ctx.src, ctx.tree, candidate.unit, item.tree)
            && allows_positional_fallback(
                ctx,
                ctx.src.roles.copy_at(candidate.unit as usize),
                candidate.tokens.len(),
                item.bag.tokens().len(),
            )
        {
            out.push((candidate.unit, item.tree, How::Edited));
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the two unit lists, the two gaps, the positional mode, the bag source, the rarity and the budget are separate inputs"
)]
pub(crate) fn pair_gap(
    src: &Units<'_>,
    tree: &Units<'_>,
    gap_src: &[u32],
    gap_tree: &[u32],
    positional: Positional,
    bags: &mut dyn FnMut(Side, u32, &mut Budget<'_>) -> Bag,
    rarity: &Rarity,
    budget: &mut Budget<'_>,
) -> Vec<(u32, u32, How)> {
    let mut out = Vec::new();
    if gap_src.is_empty() || gap_tree.is_empty() {
        return out;
    }
    let keys: Vec<u64> = gap_src
        .iter()
        .map(|&s| src.keys.copy_at(s as usize))
        .collect();
    let mut by_key = Positions::new(&keys);
    let mut used = vec![false; gap_src.len()];
    let mut left_tree = Vec::new();
    for &t in gap_tree {
        match by_key.take(tree.keys.copy_at(t as usize)) {
            Some(at) => {
                *used.at_mut(at as usize) = true;
                out.push((gap_src.copy_at(at as usize), t, How::Key));
            }
            None => left_tree.push(t),
        }
    }
    budget.spend(gap_src.len() + gap_tree.len());
    let mut left_src = Vec::new();
    for (&s, used) in gap_src.iter().zip(&used) {
        if !used {
            left_src.push(s);
        }
    }
    if left_tree.is_empty() || left_src.is_empty() {
        return out;
    }
    let ctx = PairCtx {
        src,
        tree,
        positional,
        rarity,
    };
    let equal_count = positional != Positional::None && left_tree.len() == left_src.len();
    if equal_count {
        let Some((next_src, next_tree)) =
            pair_equal_count(&ctx, &left_src, &left_tree, bags, budget, &mut out)
        else {
            return out;
        };
        left_src = next_src;
        left_tree = next_tree;
    }
    let (mut tokens, mut owners) = (Vec::new(), Vec::new());
    let mut candidates: Vec<Candidate> = Vec::with_capacity(left_src.len());
    for (i, &s) in (0u32..).zip(&left_src) {
        let start = tokens.len();
        tokens.extend(bags(Side::Source, s, budget).0);
        owners.resize(tokens.len(), i);
        candidates.push(Candidate {
            unit: s,
            tokens: start..tokens.len(),
            total: rarity.total(tokens.at(start..)),
            ..Candidate::default()
        });
    }
    let postings = Positions::new(&tokens);
    for candidate in &candidates {
        budget.spend(candidate.tokens.len());
    }
    let mut list: Vec<u32> = Vec::new();
    let mut touched: Vec<u32> = Vec::new();
    let mut scored: Vec<Scored> = Vec::with_capacity(left_tree.len());
    for &t in &left_tree {
        let bag = bags(Side::Tree, t, budget);
        let total = rarity.total(bag.tokens());
        for &token in bag.tokens() {
            list.clear();
            list.extend(postings.of(token).take(POSTING_CAP + 1));
            budget.spend(1 + list.len().min(POSTING_CAP));
            if list.is_empty() || list.len() > POSTING_CAP {
                continue;
            }
            let weight = rarity.weight(token);
            for &at in &list {
                let i = owners.copy_at(at as usize);
                let candidate = candidates.at_mut(i as usize);
                if !std::mem::replace(&mut candidate.seen, true) {
                    touched.push(i);
                }
                candidate.common += weight;
                if list.len() == 1 {
                    candidate.own += weight;
                }
            }
        }
        let role = tree.roles.copy_at(t as usize);
        let mut item = Scored {
            tree: t,
            bag,
            join: None,
            split: None,
            dice: None,
        };
        let (mut joined, mut inside) = (0, 0);
        touched.sort_cold();
        budget.spend(touched.len());
        for i in touched.drain(..) {
            let candidate = candidates.at_mut(i as usize);
            let common = std::mem::take(&mut candidate.common);
            let own = std::mem::take(&mut candidate.own);
            candidate.seen = false;
            if src.roles.copy_at(candidate.unit as usize) != role {
                continue;
            }
            if own > 0 && own * 100 >= JOIN_OWN_PERCENT * candidate.total {
                joined += 1;
                item.join = Some(i);
            }
            if total > 0 && common * 100 >= SPLIT_IN_PERCENT * total {
                inside += 1;
                item.split = Some(i);
            }
            let (num, den) = (2 * common, total + candidate.total);
            if den > 0 && num * 100 >= THRESHOLD_PERCENT * den {
                let better = item.dice.is_none_or(|(_, bn, bd)| {
                    u128::from(num) * u128::from(bd) >= u128::from(bn) * u128::from(den)
                });
                if better {
                    item.dice = Some((i, num, den));
                }
            }
        }
        item.join = item.join.filter(|_| joined >= 2);
        item.split = item.split.filter(|_| item.join.is_none() && inside == 1);
        scored.push(item);
    }
    let mut covered = vec![false; tokens.len()];
    for item in &scored {
        let Some(i) = item.split else { continue };
        let candidate = candidates.at_mut(i as usize);
        for &token in item.bag.tokens() {
            let own = tokens.at(candidate.tokens.clone());
            let Ok(at) = own.binary_search(&token) else {
                continue;
            };
            if !std::mem::replace(covered.at_mut(candidate.tokens.start + at), true) {
                candidate.cover += rarity.weight(token);
            }
        }
        budget.spend(item.bag.tokens().len());
    }
    let mut matched_src = vec![false; left_src.len()];
    let mut matched_tree = vec![false; left_tree.len()];
    let mut had_join = false;
    for (ti, item) in scored.iter().enumerate() {
        let split = item.split.filter(|&i| {
            let candidate = candidates.at(i as usize);
            candidate.cover * 100 >= SPLIT_COVER_PERCENT * candidate.total
        });
        if item.join.is_some() {
            had_join = true;
        }
        let pick = item.join.or(split).or(item.dice.map(|(i, _, _)| i));
        if let Some(i) = pick {
            *matched_src.at_mut(i as usize) = true;
            *matched_tree.at_mut(ti) = true;
            out.push((candidates.at(i as usize).unit, item.tree, How::Edited));
        }
    }
    if equal_count && !had_join {
        pair_leftovers(
            &ctx,
            &candidates,
            &scored,
            &matched_src,
            &matched_tree,
            &mut out,
        );
    }
    out
}

#[derive(Default)]
struct Candidate {
    unit: u32,
    tokens: std::ops::Range<usize>,
    total: u64,
    common: u64,
    own: u64,
    seen: bool,
    cover: u64,
}

struct Scored {
    tree: u32,
    bag: Bag,
    join: Option<u32>,
    split: Option<u32>,
    dice: Option<(u32, u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Source,
    Tree,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log2_is_exact_on_powers_of_two_and_grows() {
        assert_eq!(log2_q16(1), 0);
        assert_eq!(log2_q16(2), 1 << 16);
        assert_eq!(log2_q16(1024), 10 << 16);
        let three = log2_q16(3);
        assert!((103_800..103_900).contains(&three), "{three}");
        assert!(log2_q16(5) > three);
    }

    #[test]
    fn words_fold_case_and_drop_punctuation() {
        let mut check = || true;
        let mut budget = Budget::new(usize::MAX, &mut check);
        let a = Bag::of_text("In Summary, the plan.", &mut budget);
        let b = Bag::of_text("in summary the PLAN", &mut budget);
        assert_eq!(a, b);
        assert_eq!(a.tokens().len(), 4);
    }
}
