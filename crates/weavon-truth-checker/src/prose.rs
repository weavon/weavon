//! Compares the numbers of a sentence with the table cell that it names.
//!
//! A sentence contradicts a table only when it names one row, one period and
//! one number of the same unit. In every other case the checker stays silent.

use crate::classify::ColumnAdditivity;
use crate::fixed::Interval;
use crate::graph::Silence;
use crate::number::{Mark, NumberStyle, Printed, parse_cell};
use crate::period::{Mentions, is_only_a_period};
use crate::table::{Grid, Reading};
use crate::unit::{Currency, Unit};
use crate::verify::{SumCheck, compare};
use crate::words::{find_phrase, has_any, has_phrase, words};

/// A number in a sentence, compared with a table cell.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub(crate) raw_text: String,
    pub(crate) printed: Printed,
    pub(crate) unit: Unit,
    pub(crate) sentence: String,
    pub(crate) cell: (usize, usize, usize),
    pub(crate) check: SumCheck,
    pub(crate) result: ClaimResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClaimResult {
    Matches,
    Contradicts,
    Silent(Silence),
}

/// Compares each number of `text` that names a row of `grids`.
pub(crate) fn check_passage(text: &str, grids: &[Grid<'_>]) -> Vec<Claim> {
    let phrases = row_phrases(grids);
    let mut claims = Vec::new();
    for sentence in sentences(text) {
        claims.extend(Sentence::read(&sentence, &phrases).claims(grids));
    }
    claims
}

/// The words that name a row, and the rows that they name.
struct Phrase {
    words: Vec<String>,
    rows: Vec<(usize, usize)>,
}

fn row_phrases(grids: &[Grid<'_>]) -> Vec<Phrase> {
    const TOO_GENERAL: &[&str] = &[
        "total", "other", "all", "net", "combined", "subtotal", "average",
    ];
    let mut phrases: Vec<Phrase> = Vec::new();
    for (table, grid) in grids.iter().enumerate() {
        for (row, read) in grid.rows.iter().enumerate() {
            let label = &read.label.words;
            if !read.has_values() || label.is_empty() {
                continue;
            }
            let core = label.strip_prefix(["total".to_owned()].as_slice());
            for name in [Some(label.as_slice()), core.filter(|core| core.len() >= 2)] {
                let is_specific = |name: &&[String]| {
                    !matches!(name, [word] if TOO_GENERAL.contains(&word.as_str()))
                        && !is_only_a_period(name)
                };
                let Some(name) = name.filter(is_specific) else {
                    continue;
                };
                match phrases.iter_mut().find(|phrase| phrase.words == name) {
                    Some(phrase) => phrase.rows.push((table, row)),
                    None => phrases.push(Phrase {
                        words: name.to_vec(),
                        rows: vec![(table, row)],
                    }),
                }
            }
        }
    }
    phrases
}

/// Splits a text into sentences and joins its lines.
fn sentences(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut sentence: Vec<&str> = Vec::new();
    let mut tokens = text.split_whitespace().peekable();
    while let Some(token) = tokens.next() {
        sentence.push(token);
        let stem = token
            .trim_end_matches(['"', '”', ')'])
            .strip_suffix(['.', '!', '?']);
        let is_initial = stem.is_some_and(|stem| {
            let last = stem.rsplit('.').next().unwrap_or_default();
            last.len() == 1 && last.starts_with(char::is_uppercase)
        });
        let starts_next = tokens.peek().is_none_or(|next| {
            next.starts_with(|c: char| c.is_uppercase() || matches!(c, '"' | '“' | '('))
        });
        if stem.is_some() && !is_initial && starts_next {
            found.push(sentence.join(" "));
            sentence.clear();
        }
    }
    if !sentence.is_empty() {
        found.push(sentence.join(" "));
    }
    found
}

struct Token<'s> {
    text: &'s str,
    clause: usize,
}

struct Mention<'p> {
    phrase: &'p Phrase,
    clause: usize,
    /// Whether the phrase is the whole name of the thing that the sentence
    /// gives a number for, as in `Total revenue was`.
    is_subject: bool,
}

struct Number {
    raw_text: String,
    printed: Printed,
    clause: usize,
}

struct Sentence<'s, 'p> {
    text: &'s str,
    words: Vec<String>,
    tokens: Vec<Token<'s>>,
    mentions: Vec<Mention<'p>>,
}

impl<'s, 'p> Sentence<'s, 'p> {
    fn read(text: &'s str, phrases: &'p [Phrase]) -> Self {
        let tokens = clauses(text);
        let mut words_at: Vec<(String, usize)> = Vec::new();
        for token in &tokens {
            words_at.extend(
                words(token.text)
                    .into_iter()
                    .map(|word| (word, token.clause)),
            );
        }
        let (words, clause_of): (Vec<String>, Vec<usize>) = words_at.into_iter().unzip();
        let mentions = find_mentions(&words, &clause_of, phrases);
        Self {
            text,
            words,
            tokens,
            mentions,
        }
    }

    fn claims(&self, grids: &[Grid<'_>]) -> Vec<Claim> {
        if self.mentions.is_empty() {
            return Vec::new();
        }
        let numbers = self.numbers();
        let mut out = Vec::new();
        for number in &numbers {
            if let Some(claim) = self.judge(number, &numbers, grids) {
                out.push(claim);
            }
        }
        out
    }

    fn clause_text(&self, clause: usize) -> String {
        let parts: Vec<&str> = self
            .tokens
            .iter()
            .filter(|token| token.clause == clause)
            .map(|token| token.text)
            .collect();
        parts.join(" ")
    }

    fn numbers(&self) -> Vec<Number> {
        let mut found = Vec::new();
        let mut index = 0;
        while let Some(token) = self.tokens.get(index) {
            let (number, used) = read_number(self.tokens.get(index..).unwrap_or_default());
            if let Some((raw_text, printed)) = number {
                found.push(Number {
                    raw_text,
                    printed,
                    clause: token.clause,
                });
            }
            index += used;
        }
        found
    }

    /// The row that a number in `clause` belongs to, or `None` when the
    /// sentence names more than one.
    fn mention_for(&self, clause: usize) -> Option<&Mention<'p>> {
        let nearby = self
            .mentions
            .iter()
            .filter(|mention| mention.clause == clause);
        only_row(nearby).or_else(|| only_row(self.mentions.iter()))
    }

    /// Whether `clause` can only be about the row that `mention` names: it
    /// names the row itself, or it has no word that could name another thing.
    fn is_about(&self, mention: &Mention<'_>, clause: usize) -> bool {
        const LINKING_WORDS: &[&str] = &[
            "was",
            "were",
            "is",
            "are",
            "at",
            "to",
            "of",
            "in",
            "for",
            "a",
            "an",
            "the",
            "it",
            "reached",
            "totaled",
            "totalled",
            "amounted",
            "came",
            "stood",
            "rose",
            "fell",
            "grew",
            "increased",
            "decreased",
            "declined",
            "year",
            "quarter",
            "month",
            "fiscal",
            "ended",
            "million",
            "billion",
            "trillion",
            "thousand",
            "percent",
        ];
        mention.clause == clause
            || words(&self.clause_text(clause)).iter().all(|word| {
                LINKING_WORDS.contains(&word.as_str())
                    || word.contains(|sign: char| sign.is_ascii_digit())
                    || !Mentions::find(word).elements.is_empty()
                    || !word.contains(char::is_alphanumeric)
            })
    }

    fn judge(&self, number: &Number, numbers: &[Number], grids: &[Grid<'_>]) -> Option<Claim> {
        let mention = self.mention_for(number.clause)?;
        let clause = self.clause_text(number.clause);
        let in_clause = Mentions::find(&clause);
        let period = if in_clause.elements.is_empty() {
            Mentions::find(self.text)
        } else {
            in_clause
        };
        if period.conflicts() {
            return None;
        }
        let candidates: Vec<Candidate> = mention
            .phrase
            .rows
            .iter()
            .flat_map(|(table, row)| candidates(grids, *table, *row, number, &period, &clause))
            .collect();
        let matching: Vec<&Candidate> = candidates
            .iter()
            .filter(|found| found.check.holds)
            .collect();
        let claim = |found: &Candidate, result: ClaimResult| Claim {
            raw_text: number.raw_text.clone(),
            printed: number.printed,
            unit: found.unit.clone(),
            sentence: self.text.to_owned(),
            cell: found.cell,
            check: found.check,
            result,
        };
        let exact: Vec<&Candidate> = candidates.iter().filter(|found| found.is_exact).collect();
        let ambiguous =
            |found: &Candidate| claim(found, ClaimResult::Silent(Silence::AmbiguousQualifier));
        match matching.as_slice() {
            [] => {}
            [found] if !found.is_exact || exact.len() == 1 => {
                return Some(claim(found, ClaimResult::Matches));
            }
            [found, ..] => return Some(ambiguous(found)),
        }
        let found = *exact.first()?;
        let same_kind = numbers
            .iter()
            .filter(|other| {
                other.clause == number.clause && is_same_kind(&other.printed, &number.printed)
            })
            .count();
        let is_explicit = exact.len() == 1
            && mention.is_subject
            && same_kind == 1
            && self.is_about(mention, number.clause);
        let (table, row, _) = found.cell;
        let result = if found.mixes_points {
            ClaimResult::Silent(Silence::PercentVsPoints)
        } else if let Some(silence) = self.silence(grids.get(table)?, row) {
            ClaimResult::Silent(silence)
        } else if is_explicit {
            if is_printed_elsewhere(grids.get(table)?, found.cell, &number.printed) {
                return None;
            }
            ClaimResult::Contradicts
        } else {
            ClaimResult::Silent(Silence::AmbiguousQualifier)
        };
        Some(claim(found, result))
    }

    /// A reason in the sentence, or in a footnote of the row, for a number that
    /// differs from the table.
    fn silence(&self, grid: &Grid<'_>, row: usize) -> Option<Silence> {
        const RESTATED: &[&str] = &[
            "revised",
            "restated",
            "restatement",
            "preliminary",
            "provisional",
            "previously",
            "originally",
            "reclassified",
        ];
        const QUALIFIED: &[&str] = &[
            "excluding",
            "excludes",
            "including",
            "includes",
            "adjusted",
            "unadjusted",
            "gaap",
            "organic",
            "proforma",
            "underlying",
            "about",
            "approximately",
            "roughly",
            "nearly",
            "almost",
            "around",
            "over",
            "under",
            "least",
            "most",
            "than",
            "up",
            "estimated",
            "expected",
            "forecast",
            "budget",
            "budgeted",
            "target",
            "planned",
        ];
        let read = grid.rows.get(row)?;
        let known = words(&format!("{} {}", grid.table.title, read.label.text));
        let notes: Vec<String> = grid
            .notes_of(row)
            .filter(|note| note.mark.is_some())
            .flat_map(crate::table::Note::words)
            .collect();
        let new_words: Vec<String> = self
            .words
            .iter()
            .chain(&notes)
            .filter(|word| !known.contains(word))
            .cloned()
            .collect();
        if has_any(&new_words, RESTATED) {
            Some(Silence::RestatedPeriod)
        } else if has_any(&new_words, QUALIFIED) || has_phrase(&new_words, &["net of", "pro forma"])
        {
            Some(Silence::AmbiguousQualifier)
        } else {
            None
        }
    }
}

fn only_row<'m, 'p>(
    mut mentions: impl Iterator<Item = &'m Mention<'p>>,
) -> Option<&'m Mention<'p>> {
    let first = mentions.next()?;
    mentions
        .all(|other| other.phrase.words == first.phrase.words)
        .then_some(first)
}

fn clauses(text: &str) -> Vec<Token<'_>> {
    const CLAUSE_STARTS: &[&str] = &[
        "compared", "versus", "vs", "from", "while", "whereas", "but", "and", "against",
    ];
    let mut clause = 0;
    let mut ended = false;
    text.split(' ')
        .map(|token| {
            let word = token
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            if ended || CLAUSE_STARTS.contains(&word.as_str()) {
                clause += 1;
            }
            ended = token.ends_with([',', ';', ':']);
            Token {
                text: token,
                clause,
            }
        })
        .collect()
}

fn find_mentions<'p>(
    words: &[String],
    clause_of: &[usize],
    phrases: &'p [Phrase],
) -> Vec<Mention<'p>> {
    let mut found: Vec<(usize, &Phrase)> = phrases
        .iter()
        .flat_map(|phrase| {
            find_phrase(words, &phrase.words)
                .into_iter()
                .map(move |start| (start, phrase))
        })
        .collect();
    let spans: Vec<(usize, usize)> = found
        .iter()
        .map(|(start, phrase)| (*start, start + phrase.words.len()))
        .collect();
    found.retain(|(start, phrase)| {
        let end = start + phrase.words.len();
        !spans
            .iter()
            .any(|(from, to)| from <= start && end <= *to && to - from > phrase.words.len())
    });
    found
        .into_iter()
        .filter_map(|(start, phrase)| {
            let clause = clause_of.get(start).copied()?;
            let before = start
                .checked_sub(1)
                .filter(|index| clause_of.get(*index) == Some(&clause));
            let after = words.get(start + phrase.words.len());
            Some(Mention {
                phrase,
                clause,
                is_subject: before
                    .and_then(|index| words.get(index))
                    .is_none_or(|word| can_precede_subject(word))
                    && after.is_some_and(|word| can_follow_subject(word)),
            })
        })
        .collect()
}

fn can_precede_subject(word: &str) -> bool {
    [
        "the", "our", "its", "their", "total", "overall", "reported", "that", "of", "for", "on",
        "in",
    ]
    .contains(&word)
}

fn can_follow_subject(word: &str) -> bool {
    [
        "was",
        "were",
        "is",
        "are",
        "of",
        "totaled",
        "totalled",
        "reached",
        "came",
        "stood",
        "amounted",
        "hit",
        "equaled",
        "equalled",
        "rose",
        "fell",
        "grew",
        "increased",
        "decreased",
        "declined",
        "dropped",
        "climbed",
        "in",
        "for",
    ]
    .contains(&word)
}

/// Reads the number at the start of `tokens` with its scale and unit words.
/// Returns the number and how many tokens it uses.
fn read_number(tokens: &[Token<'_>]) -> (Option<(String, Printed)>, usize) {
    let trim_end = |text: &str| {
        text.trim_end_matches([',', ';', ':', ')', '.', '"', '”', '*', ']'])
            .to_owned()
    };
    let parse = |text: &str| parse_cell(text, NumberStyle::Point).number();
    let Some(first) = tokens.first() else {
        return (None, 1);
    };
    let token = first
        .text
        .trim_matches(['"', '“', '”', '[', ']', ',', ';', ':', '.']);
    if token.starts_with('(') && token.ends_with(')') {
        let amount = parse(token).filter(|n| matches!(n.mark, Some(Mark::Currency(_))));
        return (amount.map(|n| (token.to_owned(), n)), 1);
    }
    let start = first.text.trim_start_matches(['(', '"', '“', '[']);
    let mut text = trim_end(start);
    let Some(mut printed) =
        parse(&text).filter(|_| start.starts_with(|c: char| !c.is_alphabetic() || c == 'U'))
    else {
        return (None, 1);
    };
    let mut used = 1;
    let mut is_open = text == start;
    while is_open {
        let next = |count: usize| {
            let words = tokens.get(used..used + count)?;
            let joined: Vec<&str> = words.iter().map(|token| token.text).collect();
            let longer = format!("{text} {}", trim_end(&joined.join(" ")));
            let is_open = longer.ends_with(joined.last().copied().unwrap_or_default());
            parse(&longer).map(|printed| (longer, printed, count, is_open))
        };
        let Some((longer, parsed, count, open)) = next(2).or_else(|| next(1)) else {
            break;
        };
        (text, printed, is_open) = (longer, parsed, open);
        used += count;
    }
    let names_dollars = is_open
        && tokens
            .get(used)
            .is_some_and(|token| trim_end(token.text) == "dollars");
    if names_dollars && printed.mark.is_none() {
        printed.mark = Some(Mark::Currency(Currency {
            code: None,
            symbol: "$",
        }));
    }
    let is_claim = printed.mark.is_some() || printed.own_scale.is_some() || printed.grouped;
    (is_claim.then_some((text, printed)), used)
}

fn is_same_kind(left: &Printed, right: &Printed) -> bool {
    let kind = |printed: &Printed| match printed.mark {
        Some(Mark::Currency(_)) => 0,
        Some(Mark::Percent | Mark::PercentagePoints | Mark::BasisPoints) => 1,
        Some(Mark::Multiple) => 2,
        None => 3,
    };
    kind(left) == kind(right)
}

/// Whether the row prints the same digits in a column that the checker did not
/// understand. The sentence then most likely means that column.
///
/// A level in another known period is not such a column: a sentence that gives
/// last year's amount for this year is wrong.
fn is_printed_elsewhere(grid: &Grid<'_>, cell: (usize, usize, usize), claim: &Printed) -> bool {
    let (_, row, stated_column) = cell;
    let digits = claim.value.units().unsigned_abs().to_string();
    let is_percent = !matches!(claim.mark, None | Some(Mark::Currency(_)));
    grid.columns.iter().enumerate().any(|(column, profile)| {
        let is_clear = !is_percent && profile.additivity != ColumnAdditivity::Unknown;
        let printed = grid
            .rows
            .get(row)
            .and_then(|row| row.value(column).number());
        column != stated_column
            && !is_clear
            && printed.is_some_and(|printed| repeats_digits(&printed, &digits))
    })
}

/// Whether the number equals `digits` when it is rounded to their length.
fn repeats_digits(printed: &Printed, digits: &str) -> bool {
    let units = printed.value.units().unsigned_abs();
    let extra = units.to_string().len().saturating_sub(digits.len());
    let step = u32::try_from(extra)
        .ok()
        .and_then(|extra| 10_u128.checked_pow(extra));
    step.is_some_and(|step| ((units + step / 2) / step).to_string() == digits)
}

struct Candidate {
    cell: (usize, usize, usize),
    unit: Unit,
    check: SumCheck,
    /// Whether the sentence names the period of the column and no other.
    is_exact: bool,
    mixes_points: bool,
}

fn candidates(
    grids: &[Grid<'_>],
    table: usize,
    row: usize,
    number: &Number,
    period: &Mentions,
    clause: &str,
) -> Vec<Candidate> {
    let Some(grid) = grids.get(table) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (column, profile) in grid.columns.iter().enumerate() {
        if profile.additivity == ColumnAdditivity::Unknown {
            continue;
        }
        let Some(grid_row) = grid.rows.get(row) else {
            continue;
        };
        let mut columns = profile.period.clone();
        columns.include(&grid_row.period);
        if columns.elements.is_empty() {
            columns = Mentions::find(&grid.table.title);
        }
        if columns.conflicts()
            || period.basis.zip(columns.basis).is_some_and(|(a, b)| a != b)
            || !period.elements.is_subset(&columns.elements)
        {
            continue;
        }
        let Some(reading) = grid.reading(row, column) else {
            continue;
        };
        let Some((unit, mixes_points)) = shared_unit(&number.printed, &reading, profile.additivity)
        else {
            continue;
        };
        let is_percent = !matches!(number.printed.mark, None | Some(Mark::Currency(_)));
        let Some(check) = compare_claim(&number.printed, &reading, is_percent.then_some(clause))
        else {
            continue;
        };
        let names_period = !period.elements.is_empty();
        out.push(Candidate {
            cell: (table, row, column),
            unit,
            check: SumCheck {
                holds: check.holds && !mixes_points,
                ..check
            },
            is_exact: names_period && period.elements == columns.elements,
            mixes_points,
        });
    }
    out
}

/// The unit that a claim has when it repeats `reading`, and whether one of the
/// two is a percentage and the other a difference of percentages.
fn shared_unit(
    claim: &Printed,
    reading: &Reading,
    additivity: ColumnAdditivity,
) -> Option<(Unit, bool)> {
    match (claim.mark, &reading.unit) {
        (Some(Mark::Currency(currency)), Unit::Currency(known)) if known.can_equal(currency) => {
            Some((reading.unit.clone(), false))
        }
        (Some(Mark::Percent), Unit::Percent)
        | (Some(Mark::PercentagePoints), Unit::PercentagePoints) => {
            Some((reading.unit.clone(), false))
        }
        (Some(Mark::PercentagePoints), Unit::Percent) => Some((Unit::PercentagePoints, true)),
        (Some(Mark::BasisPoints), Unit::Percent | Unit::PercentagePoints) => {
            Some((Unit::BasisPoints, true))
        }
        (Some(Mark::Percent), Unit::PercentagePoints) => Some((Unit::Percent, true)),
        (None, Unit::Count { .. } | Unit::Other { .. })
            if additivity == ColumnAdditivity::Additive =>
        {
            Some((reading.unit.clone(), false))
        }
        _ => None,
    }
}

/// Compares a claim with a cell. A fall has a negative sign.
fn compare_claim(
    claim: &Printed,
    reading: &Reading,
    percent_clause: Option<&str>,
) -> Option<SumCheck> {
    const DOWN: &[&str] = &[
        "fell",
        "below",
        "down",
        "decreased",
        "decrease",
        "declined",
        "decline",
        "lower",
        "dropped",
        "drop",
        "under",
        "shrank",
        "contracted",
    ];
    const UP: &[&str] = &[
        "rose",
        "above",
        "up",
        "increased",
        "increase",
        "grew",
        "higher",
        "gained",
        "climbed",
        "expanded",
    ];
    let scale = claim.own_scale.unwrap_or(0);
    let step = scale.checked_sub(i32::try_from(claim.decimals).ok()?)?;
    let mut stated = Reading {
        interval: Interval::of_printed(claim.value, step)?,
        unit: reading.unit.clone(),
        scale,
        printed: *claim,
    };
    let cell = reading.interval;
    if let Some(clause) = percent_clause {
        let clause = words(clause);
        match (has_any(&clause, UP), has_any(&clause, DOWN)) {
            (false, true) => {
                let size = stated.interval.center.checked_abs()?;
                stated.interval.center = size.checked_neg()?;
            }
            (true, true) => return None,
            _ => {}
        }
    }
    compare(&stated, cell)
}
