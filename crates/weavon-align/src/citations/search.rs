//! The search for the words of a quote in the sources.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;

use weavon_ast::SortColdFn as _;
use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;

use super::source::{Index, QuoteWord};
use super::words::{drift, is_split, mixes, sense};
use super::{ChangeKind, QuoteChange};

/// The most words of a part of a quote that is not a verbatim quote.
pub(super) const MAX_WORDS: usize = 2_000;
const MAX_SEEDS: usize = 50_000;
const COMMON: usize = 4_096;

const SPLIT: u32 = 1;
const ADDED: u32 = 1;
const DRIFT: u32 = 2;
const EDIT: u32 = 8;

/// The words of a source that match one part of a quote.
#[derive(Debug, Clone)]
pub(super) struct Match {
    pub(super) tokens: Range<usize>,
    pub(super) drift: u32,
    pub(super) drifted: Vec<QuoteChange>,
    /// The differences that no scanner error explains.
    pub(super) changes: Vec<QuoteChange>,
    /// The words of the quote that the source has.
    pub(super) shared: usize,
    pub(super) cost: u32,
}

pub(super) fn verbatim(
    index: &Index<'_>,
    range: &Range<usize>,
    quote: &[QuoteWord],
    budget: &mut Budget<'_>,
) -> Vec<Range<usize>> {
    let mut forms = Vec::with_capacity(quote.len());
    for word in quote {
        let Some(form) = word.form else {
            return Vec::new();
        };
        forms.push(form);
    }
    let count = |form: u32| index.places(form, range).len();
    let rarest = forms
        .iter()
        .enumerate()
        .min_by_key(|(_, form)| count(**form));
    let Some((offset, &form)) = rarest else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &place in index.places(form, range) {
        let Some(start) = (place as usize).checked_sub(offset) else {
            continue;
        };
        let end = start + forms.len();
        if start < range.start || end > range.end {
            continue;
        }
        let tokens = index.tokens.at(start..end).iter().zip(&forms);
        let equal = tokens
            .take_while(|(token, form)| token.form == **form)
            .count();
        if !budget.spend(equal + 1) {
            break;
        }
        if equal == forms.len() && index.source_of(start) == index.source_of(end - 1) {
            out.push(start..end);
        }
    }
    out
}

/// The best matches of the quote that are not verbatim, the best first. `most`
/// is the number of places to compare.
pub(super) fn similar(
    index: &Index<'_>,
    range: &Range<usize>,
    quote: &[QuoteWord],
    most: usize,
    budget: &mut Budget<'_>,
) -> Vec<Match> {
    if quote.len() > MAX_WORDS {
        return Vec::new();
    }
    let mut seeds: Vec<(&[u32], usize)> = Vec::new();
    for (at, word) in quote.iter().enumerate() {
        let places = word.form.map_or(&[][..], |form| index.places(form, range));
        if !places.is_empty() {
            seeds.push((places, at));
        }
    }
    seeds.sort_cold_fn(|a, b| (a.0.len(), a.1).cmp(&(b.0.len(), b.1)));
    let width = (quote.len() / 4).max(8);
    let mut votes: HashMap<u64, u32> = HashMap::new();
    let mut used = 0;
    for (places, at) in seeds {
        if used > 0 && (places.len() > COMMON || used + places.len() > MAX_SEEDS) {
            break;
        }
        used += places.len();
        if !budget.spend(places.len()) {
            break;
        }
        let weight = 1 + 1_000 / places.len() as u32;
        for &place in places.iter().take(MAX_SEEDS) {
            let diagonal = ((place as usize + quote.len() - at) / width) as u64;
            *votes.entry(diagonal).or_default() += weight;
            *votes.entry(diagonal + 1).or_default() += weight;
        }
    }
    let mut windows: Vec<(u64, u32)> = Vec::new();
    for (&diagonal, &votes) in &votes {
        windows.push((diagonal, votes));
    }
    windows.sort_cold_fn(|a, b| (Reverse(a.1), a.0).cmp(&(Reverse(b.1), b.0)));
    windows.truncate(most);
    let slack = quote.len() / 3 + 8;
    let mut out: Vec<Match> = Vec::new();
    for (diagonal, _) in windows {
        let diagonal = diagonal as usize;
        let start = (diagonal * width).saturating_sub(quote.len() + width + slack);
        let end = (diagonal + 1) * width + slack;
        let window = start.max(range.start)..end.min(range.end);
        for window in split_by_source(index, window) {
            if let Some(found) = align(index, window, quote, budget)
                && !out.iter().any(|other| other.tokens == found.tokens)
            {
                out.push(found);
            }
        }
    }
    out.sort_cold_fn(|a, b| (a.cost, a.tokens.start).cmp(&(b.cost, b.tokens.start)));
    out
}

fn split_by_source(index: &Index<'_>, window: Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = window.start;
    while start < window.end {
        let end = index.source_range(index.source_of(start)).end;
        out.push(start..end.min(window.end));
        start = end;
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    Same,
    Drift(u8),
    /// Two words of the quote are one word of the source.
    QuoteSplit,
    /// One word of the quote is two words of the source.
    SourceSplit,
    Replace,
    OnlyQuote,
    OnlySource,
}

/// Aligns the whole quote with the best part of the window.
fn align(
    index: &Index<'_>,
    window: Range<usize>,
    quote: &[QuoteWord],
    budget: &mut Budget<'_>,
) -> Option<Match> {
    let (n, m) = (quote.len(), window.len());
    if n == 0 || m == 0 || !budget.spend(n * m) {
        return None;
    }
    let width = m + 1;
    let source = |j: usize| window.start + j;
    let mut steps = vec![Step::Start; (n + 1) * width];
    let mut rows: [Vec<u32>; 3] = [vec![0; width], vec![0; width], vec![0; width]];
    for (i, word) in quote.iter().enumerate() {
        let [current, last, before_last] = &mut rows;
        let is_added = |at: Option<&QuoteWord>| at.is_some_and(|word| word.added);
        let skip = if word.added || is_added(quote.get(i + 1)) {
            ADDED + 1
        } else {
            EDIT
        };
        let edit = if word.added { ADDED } else { EDIT };
        *current.at_mut(0) = last.copy_at(0) + edit;
        *steps.at_mut((i + 1) * width) = Step::OnlyQuote;
        for j in 0..m {
            let at = source(j);
            let same = word.form == Some(index.tokens.at(at).form);
            let diagonal = last.copy_at(j);
            let mut best = if same {
                (diagonal, Step::Same)
            } else {
                (diagonal + edit, Step::Replace)
            };
            let mut offer = |cost: u32, step: Step| {
                if cost < best.0 {
                    best = (cost, step);
                }
            };
            if !same {
                let norm = index.norm(at);
                // Two words that the sources both use are different words.
                // A scanner error in a source gives a form with one place.
                let is_scanner = word.form.is_none() || index.is_rare(at) || mixes(norm);
                if !word.added
                    && is_scanner
                    && let Some(errors) = drift(&word.norm, norm)
                {
                    offer(diagonal + DRIFT * errors, Step::Drift(errors as u8));
                }
                if let Some(before) = i.checked_sub(1).map(|before| quote.at(before))
                    && is_split(&before.norm, &word.norm, norm)
                {
                    offer(before_last.copy_at(j) + SPLIT, Step::QuoteSplit);
                }
                if let Some(before) = j.checked_sub(1)
                    && is_split(index.norm(source(before)), norm, &word.norm)
                {
                    offer(last.copy_at(before) + SPLIT, Step::SourceSplit);
                }
            }
            offer(last.copy_at(j + 1) + edit, Step::OnlyQuote);
            if i + 1 < n {
                offer(current.copy_at(j) + skip, Step::OnlySource);
            }
            *current.at_mut(j + 1) = best.0;
            *steps.at_mut((i + 1) * width + j + 1) = best.1;
        }
        rows.rotate_right(1);
    }
    let [_, last, _] = &rows;
    let (end, cost) = last
        .iter()
        .copied()
        .enumerate()
        .min_by_key(|&(_, cost)| cost)?;
    let trace = |i: usize, j: usize| steps.copy_at(i * width + j);
    let mut found = Match {
        tokens: source(end)..source(end),
        drift: 0,
        drifted: Vec::new(),
        changes: Vec::new(),
        shared: 0,
        cost,
    };
    let (mut i, mut j) = (n, end);
    while i > 0 {
        let step = if j == 0 { Step::OnlyQuote } else { trace(i, j) };
        let (di, dj) = match step {
            Step::Start => break,
            Step::Same | Step::Drift(_) | Step::Replace => (1, 1),
            Step::QuoteSplit => (2, 1),
            Step::SourceSplit => (1, 2),
            Step::OnlyQuote => (1, 0),
            Step::OnlySource => (0, 1),
        };
        let words = quote.at(i - di..i);
        let tokens = source(j - dj)..source(j);
        let texts = || (index.text(&tokens), join(words));
        match step {
            Step::Same | Step::QuoteSplit | Step::SourceSplit => found.shared += di,
            Step::Drift(errors) => {
                found.shared += 1;
                found.drift += u32::from(errors);
                let (source, quote) = texts();
                found.drifted.push(QuoteChange {
                    kind: ChangeKind::Word,
                    source,
                    quote,
                });
            }
            _ => {
                let around = quote.at(i.saturating_sub(1)..(i + 1).min(n));
                let added = words.iter().all(|word| word.added)
                    && (di > 0 || around.iter().any(|word| word.added));
                let source_senses = tokens.clone().map(|token| sense(index.norm(token)));
                let quote_senses = words.iter().map(|word| sense(&word.norm));
                let kind = source_senses.chain(quote_senses).max();
                let kind = kind.unwrap_or(ChangeKind::Word);
                let explained = kind == ChangeKind::Word
                    || kind == ChangeKind::Number && step == Step::OnlyQuote;
                if !added || !explained {
                    let (source, quote) = texts();
                    found.changes.push(QuoteChange {
                        kind,
                        source,
                        quote,
                    });
                }
            }
        }
        (i, j) = (i - di, j - dj);
    }
    found.tokens.start = source(j);
    found.changes.reverse();
    found.drifted.reverse();
    (!found.tokens.is_empty()).then_some(found)
}

fn join(words: &[QuoteWord]) -> String {
    let words: Vec<&str> = words.iter().map(|word| word.shown.as_str()).collect();
    words.join(" ")
}
