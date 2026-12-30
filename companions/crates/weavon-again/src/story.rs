use crate::{Decimal, Error, Proposal, Slot, Target, Unit};
use std::ops::Range;

/// Signed evidence for one numeric span. For comparisons, supply deviations
/// from the named benchmark. For a change slot, supply the signed changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StoryChange {
    /// Previous signed delta, when the earlier period exists.
    pub old_delta: Option<Decimal>,
    /// Current signed delta.
    pub new_delta: Decimal,
    /// Previous signed level for profit and loss.
    pub old_level: Decimal,
    /// Current signed level for profit and loss.
    pub new_level: Decimal,
}

/// A direction statement that the new value contradicts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoryFlip {
    /// Original report block.
    pub locator: String,
    /// Sentence byte range within the block.
    pub sentence: Range<usize>,
    /// Number byte range within the block.
    pub number: Range<usize>,
    /// Direction phrase byte range within the block.
    pub cue_range: Range<usize>,
    /// Verbatim direction phrase, including negation.
    pub cue: String,
    /// Verbatim sentence.
    pub quote: String,
    /// Verbatim previous display.
    pub old_quote: String,
    /// Verbatim new source display.
    pub new_quote: String,
    /// Previous signed comparison, if known.
    pub old_delta: Option<Decimal>,
    /// New signed comparison.
    pub new_delta: Decimal,
    /// The unit of the affected number.
    pub unit: Unit,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Direction {
    Up,
    Down,
    Flat,
    Profit,
    Loss,
}
struct Word {
    offset: usize,
    end: usize,
    text: String,
}
fn words(text: &str, range: Range<usize>) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text[range.clone()]
        .char_indices()
        .chain([(range.len(), ' ')])
    {
        let pos = range.start + i;
        if c.is_alphanumeric() || matches!(c, '\'' | '’' | 'ʼ') {
            start.get_or_insert(pos);
        } else if let Some(offset) = start.take() {
            out.push(Word {
                offset,
                end: pos,
                text: text[offset..pos].to_lowercase().replace(['’', 'ʼ'], "'"),
            });
        }
    }
    out
}
fn direction(word: &str, next: &str) -> Option<(Direction, usize)> {
    use Direction::*;
    Some(match (word, next) {
        ("fell" | "fall" | "falls" | "fallen" | "falling", "short") => (Down, 2),
        ("held" | "hold" | "holds" | "holding", "steady") => (Flat, 2),
        (
            "rise" | "rises" | "rose" | "risen" | "rising" | "increase" | "increases" | "increased"
            | "increasing" | "grow" | "grows" | "grew" | "grown" | "growing" | "climb" | "climbs"
            | "climbed" | "climbing" | "gain" | "gains" | "gained" | "gaining" | "expand"
            | "expands" | "expanded" | "expanding" | "accelerate" | "accelerates" | "accelerated"
            | "accelerating" | "exceed" | "exceeds" | "exceeded" | "exceeding" | "widen" | "widens"
            | "widened" | "widening" | "above" | "up" | "higher",
            _,
        ) => (Up, 1),
        (
            "fall" | "falls" | "fell" | "fallen" | "falling" | "decline" | "declines" | "declined"
            | "declining" | "drop" | "drops" | "dropped" | "dropping" | "decrease" | "decreases"
            | "decreased" | "decreasing" | "shrink" | "shrinks" | "shrank" | "shrunk" | "shrinking"
            | "contract" | "contracts" | "contracted" | "contracting" | "slip" | "slips"
            | "slipped" | "slipping" | "narrow" | "narrows" | "narrowed" | "narrowing" | "below"
            | "down" | "lower",
            _,
        ) => (Down, 1),
        ("unchanged" | "flat" | "steady", _) => (Flat, 1),
        ("surplus" | "profit", _) => (Profit, 1),
        ("deficit" | "loss", _) => (Loss, 1),
        _ => return None,
    })
}

fn bounds(slot: &Slot, sentence: bool) -> Range<usize> {
    let text = &slot.text;
    let mut start = 0;
    let mut end = text.len();
    for (i, c) in text.char_indices() {
        if slot.range.contains(&i) {
            continue;
        }
        let numeric = matches!(c, '.' | ',')
            && i > 0
            && text.as_bytes()[i - 1].is_ascii_digit()
            && text.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit);
        let initial = c == '.'
            && i > 0
            && text.as_bytes()[i - 1].is_ascii_alphabetic()
            && ((i >= 3
                && text.as_bytes()[i - 2] == b'.'
                && text.as_bytes()[i - 3].is_ascii_alphabetic())
                || (text
                    .as_bytes()
                    .get(i + 1)
                    .is_some_and(u8::is_ascii_alphabetic)
                    && text.as_bytes().get(i + 2) == Some(&b'.')));
        if numeric
            || initial
            || !(matches!(c, '.' | '?' | '!' | '\n')
                || (!sentence && matches!(c, ',' | ';' | ':' | '—' | '–')))
        {
            continue;
        }
        if i < slot.range.start {
            start = i + c.len_utf8()
        } else {
            end = i + if sentence { c.len_utf8() } else { 0 };
            break;
        }
    }
    let block = &text[start..end];
    start += block.len() - block.trim_start().len();
    start..start + block.trim().len()
}

fn negation(words: &[Word], mut i: usize) -> (usize, bool) {
    let mut negated = false;
    while i > 0 {
        let last = words[i - 1].text.as_str();
        let prior = i.checked_sub(2).map(|j| words[j].text.as_str());
        let count = match (prior, last) {
            (Some("no"), "longer")
            | (Some("failed" | "fail" | "fails" | "failing"), "to")
            | (Some("not" | "never"), "materially" | "significantly" | "actually") => 2,
            (_, "never" | "not" | "no") => 1,
            (_, s) if s.ends_with("n't") => 1,
            _ => break,
        };
        i -= count;
        negated = !negated;
        if i > 0
            && matches!(
                words[i - 1].text.as_str(),
                "did" | "does" | "do" | "was" | "is" | "has" | "had"
            )
        {
            i -= 1;
        }
    }
    (i, negated)
}

fn intervening_number(word: &str) -> bool {
    if matches!(word, "q1" | "q2" | "q3" | "q4") || matches!(word.parse::<u16>(), Ok(1000..=2999)) {
        return false;
    }
    word.bytes().any(|c| c.is_ascii_digit())
}

fn holds(d: Direction, v: Decimal, slot: &Slot) -> bool {
    match d {
        Direction::Up | Direction::Profit => v.amount > 0,
        Direction::Down | Direction::Loss => v.amount < 0,
        Direction::Flat => v
            .round(slot.number.printed.scale, slot.number.display.rounding)
            .is_ok_and(|n| n.amount == 0),
    }
}

/// Inspect the clause containing the exact occurrence. A prior contradiction
/// does not count as a new flip. The function never rewrites a sentence.
pub fn inspect_story(slot: &Slot, change: StoryChange, new_quote: &str) -> Vec<StoryFlip> {
    if !matches!(
        slot.target,
        Target::Level | Target::Change | Target::Magnitude
    ) {
        return vec![];
    }
    let mut clause = bounds(slot, false);
    let tokens = words(&slot.text, clause.clone());
    for w in &tokens {
        if matches!(
            w.text.as_str(),
            "but" | "while" | "whereas" | "although" | "yet" | "and" | "however"
        ) {
            if w.end <= slot.range.start {
                clause.start = w.end
            } else if w.offset >= slot.range.end {
                clause.end = w.offset;
                break;
            }
        }
    }
    let tokens: Vec<_> = tokens
        .into_iter()
        .filter(|w| w.offset >= clause.start && w.end <= clause.end)
        .collect();
    let mut flips = Vec::new();
    let sentence = bounds(slot, true);
    let mut loss = false;
    let mut i = 0;
    while i < tokens.len() {
        let word = &tokens[i];
        let next = tokens.get(i + 1).map_or("", |w| w.text.as_str());
        let Some((dir, len)) = direction(&word.text, next) else {
            i += 1;
            continue;
        };
        if matches!(word.text.as_str(), "contract" | "contracts")
            && tokens[..i].iter().any(|w| w.text == "signing")
        {
            i += len;
            continue;
        }
        let (first, negated) = negation(&tokens, i);
        let span = tokens[first].offset..tokens[i + len - 1].end;
        i += len;
        let gap = if span.end <= slot.range.start {
            span.end..slot.range.start
        } else if span.start >= slot.range.end {
            slot.range.end..span.start
        } else {
            continue;
        };
        let to_level = slot.target == Target::Level
            && span.end <= slot.range.start
            && slot.text[gap.clone()]
                .split_whitespace()
                .next_back()
                .is_some_and(|w| w.eq_ignore_ascii_case("to"));
        let level = matches!(dir, Direction::Profit | Direction::Loss);
        if level
            && (matches!(slot.target, Target::Change | Target::Magnitude)
                || matches!(next, "margin" | "rate" | "growth"))
        {
            continue;
        }
        if !to_level
            && tokens.iter().any(|w| {
                gap.contains(&w.offset) && (w.text == "from" || intervening_number(&w.text))
            })
        {
            continue;
        }
        if level {
            loss = dir == Direction::Loss;
        }
        let (old, new) = if level {
            (Some(change.old_level), change.new_level)
        } else {
            (change.old_delta, change.new_delta)
        };
        let direction = match (loss, dir) {
            (true, Direction::Up) => Direction::Down,
            (true, Direction::Down) => Direction::Up,
            _ => dir,
        };
        if holds(direction, new, slot) != negated
            || old.is_some_and(|v| holds(direction, v, slot) == negated)
        {
            continue;
        }
        flips.push(StoryFlip {
            locator: slot.locator(),
            quote: slot.text[sentence.clone()].into(),
            sentence: sentence.clone(),
            number: slot.range.clone(),
            cue: slot.text[span.clone()].into(),
            cue_range: span,
            old_quote: slot.number.raw.clone(),
            new_quote: new_quote.into(),
            old_delta: old,
            new_delta: new,
            unit: slot.number.display.unit.clone(),
        });
    }
    flips
}

pub(crate) fn for_proposal(p: &Proposal, count: usize) -> Result<Vec<StoryFlip>, Error> {
    if !matches!(
        p.target.target,
        Target::Level | Target::Change | Target::Magnitude
    ) || p.target.text == p.target.number.raw
    {
        return Ok(vec![]);
    }
    let sources = &p.evidence[count..];
    let current = &sources[count].number;
    let new_level = current.value();
    let old_level = sources[count - 1].number.value();
    let (old_delta, new_delta) = if matches!(p.target.target, Target::Change | Target::Magnitude) {
        (Some(old_level), new_level)
    } else if let Some(reference) = &p.target.benchmark {
        (
            Some(old_level.difference(reference.value())?),
            new_level.difference(reference.value())?,
        )
    } else {
        let old = if count >= 2 {
            Some(old_level.difference(sources[count - 2].number.value())?)
        } else {
            None
        };
        (old, new_level.difference(old_level)?)
    };
    Ok(inspect_story(
        &p.target,
        StoryChange {
            old_delta,
            new_delta,
            old_level,
            new_level,
        },
        current.raw(),
    ))
}
