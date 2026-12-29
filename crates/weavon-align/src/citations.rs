//! The check of quotes and references against their sources.
//!
//! [`verify`] looks for each quote in the sources. A quote passes when a
//! source has the same words in the same order at the cited place.
//!
//! # What passes
//!
//! * The same text, with other spaces, line ends, punctuation, capital
//!   letters, ligatures, hyphens at line ends or separators in numbers.
//! * A text with a small number of scanner errors, for example `rn` for `m`
//!   and `0` for `o`. The word with the error must have the shape of the
//!   word in the source. A different number, a negation, or a word that the
//!   sources use more than one time is never a scanner error.
//! * Parts of the text around an ellipsis, in the order of the source.
//! * Words in square brackets that the author of the quote added.
//!
//! # What does not pass
//!
//! [`Verdict`] names the cases: an altered number, negation or word, a quote
//! that a different source has, a quote at a different place, a quote that
//! no source has, and a reference with no source.
//!
//! ```
//! use weavon_align::citations::{Quote, QuoteOptions, Source, Verdict, verify};
//!
//! let mut lease = Source::new("lease");
//! lease.push_page(1, "The tenant pays the rent within 30 days.");
//! let quotes = [
//!     Quote::new("the tenant pays the rent").from_source("lease"),
//!     Quote::new("The tenant pays the rent within 60 days.").from_source("lease"),
//! ];
//! let checks = verify(&[lease], &quotes, &QuoteOptions::default(), &mut || true)?;
//! assert!(checks[0].verdict.passes());
//! assert_eq!(checks[1].verdict, Verdict::Altered);
//! assert_eq!(checks[1].changes[0].source, "30");
//! # Ok::<(), weavon_align::CompareError>(())
//! ```

mod extract;
mod search;
mod source;
mod words;

use std::borrow::Cow;
use std::ops::{Range, RangeInclusive};

use weavon_ast::Pandoc;
use weavon_ast::align::Budget;
use weavon_ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;

pub use self::extract::quotes_of;
use self::search::{MAX_WORDS, Match, similar, verbatim};
use self::source::{Index, QuoteWord, quote_parts};
use crate::compare::{CompareError, CompareLimits, cap, not_cancelled};

const ELLIPSIS: char = '\u{2026}';
/// The part of the words of a quote that a source must have for an altered
/// quote.
const ALTERED_PERCENT: usize = 60;
const ALTERED_WORDS: usize = 3;
/// The words of an omitted part that the check for a negation reads at each
/// end.
const OMITTED_ENDS: usize = 6;
const MAX_STARTS: usize = 256;
/// The places of one source that a quote with a difference is compared with.
const WINDOWS: usize = 8;
const FEW_SOURCES: usize = 4;

/// The place of a text in a source, or the place that a reference names.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Place {
    /// The page or the pages, from 1. The locator is `p12`.
    pub pages: Option<RangeInclusive<u32>>,
    /// The top-level block, from 1. The locator is `b12`.
    pub block: Option<u32>,
    /// The region on the page, as `[x0, y0, x1, y1]` in the units of the
    /// source.
    pub bbox: Option<[f32; 4]>,
}

impl Place {
    /// A page.
    pub fn page(page: u32) -> Self {
        Self {
            pages: Some(page..=page),
            ..Self::default()
        }
    }

    /// A top-level block.
    pub fn block(block: u32) -> Self {
        Self {
            block: Some(block),
            ..Self::default()
        }
    }

    /// The same place with a region of the page.
    pub fn with_bbox(mut self, bbox: [f32; 4]) -> Self {
        self.bbox = Some(bbox);
        self
    }

    /// Reads a page, a page range or a block from a locator or from the text
    /// of a reference, for example `p4/b2`, `p. 12`, `pp. 12-14` or `b7`.
    pub fn parse(text: &str) -> Option<Self> {
        extract::parse_place(text)
    }

    fn is_empty(&self) -> bool {
        self.pages.is_none() && self.block.is_none() && self.bbox.is_none()
    }
}

/// A part of a source with one place, for example a page, a paragraph or a
/// line.
#[derive(Debug, Clone, PartialEq)]
struct Segment {
    text: String,
    place: Place,
}

/// A source that quotes refer to.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    id: String,
    segments: Vec<Segment>,
}

impl Source {
    /// A source with no text.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            segments: Vec::new(),
        }
    }

    /// A source with the text of a document. Each place is a block.
    pub fn of_document(id: impl Into<String>, doc: &Pandoc) -> Self {
        let mut source = Self::new(id);
        for (index, block) in doc.blocks.iter().enumerate() {
            let text = crate::compare::text_of(std::slice::from_ref(block));
            let place = Place::block(index as u32 + 1);
            source.push(text, place);
        }
        source
    }

    /// Adds a text after the other texts. A quote can continue from one text
    /// to the next text.
    pub fn push(&mut self, text: impl Into<String>, place: Place) {
        self.segments.push(Segment {
            text: text.into(),
            place,
        });
    }

    /// Adds the text of a page.
    pub fn push_page(&mut self, page: u32, text: impl Into<String>) {
        self.push(text, Place::page(page));
    }

    /// The name that a reference uses.
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// A quote or a reference to check.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quote {
    /// The quoted text. An empty text is a reference with no quote.
    pub text: String,
    /// The names of the sources. An empty list means that each source can
    /// have the quote.
    pub sources: Vec<String>,
    /// The place that the reference names.
    pub place: Place,
}

impl Quote {
    /// A quote with no source.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// The same quote with one more source.
    pub fn from_source(mut self, id: impl Into<String>) -> Self {
        self.sources.push(id.into());
        self
    }

    /// The same quote with the place that the reference names.
    pub fn at(mut self, place: Place) -> Self {
        self.place = place;
        self
    }
}

/// The result for one quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// The source has the text letter by letter. Only the spaces can differ.
    Exact,
    /// The source has the words. The punctuation, the capital letters or the
    /// omitted parts differ.
    SameWords,
    /// The words are equal after the correction of scanner errors.
    Drifted,
    /// A reference with no quote. The source and the place exist.
    Reference,
    /// A source has the quote with a different number, negation or word.
    Altered,
    /// Only a source that the reference does not name has the quote.
    Misattributed,
    /// The source has the quote, but not at the place of the reference.
    WrongPlace,
    /// No source has the quote.
    NotFound,
    /// No source has the name that the reference uses.
    UnknownSource,
    /// The step cap ended the search, or the quote is too long to compare.
    Unchecked,
}

impl Verdict {
    /// `true` when the quote and its reference are correct.
    pub fn passes(self) -> bool {
        matches!(
            self,
            Self::Exact | Self::SameWords | Self::Drifted | Self::Reference
        )
    }

    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::SameWords => "same_words",
            Self::Drifted => "drifted",
            Self::Reference => "reference",
            Self::Altered => "altered",
            Self::Misattributed => "misattributed",
            Self::WrongPlace => "wrong_place",
            Self::NotFound => "not_found",
            Self::UnknownSource => "unknown_source",
            Self::Unchecked => "unchecked",
        }
    }
}

/// What a change does to the meaning. The later kinds are more serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeKind {
    /// A word, or the order of the parts of the quote.
    Word,
    /// A number, a number word, a sign or a currency.
    Number,
    /// A negation, for example `not` or `without`.
    Negation,
}

impl ChangeKind {
    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::Word => "word",
            Self::Number => "number",
            Self::Negation => "negation",
        }
    }
}

/// A difference between a quote and its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteChange {
    /// What kind of word changed.
    pub kind: ChangeKind,
    /// The text of the source. It is empty for a word that only the quote
    /// has.
    pub source: String,
    /// The words of the quote. The text is empty for a word that only the
    /// source has.
    pub quote: String,
}

/// The text of a source that a quote matches.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    /// The name of the source.
    pub source: String,
    /// The pages, the first block and the region of the text.
    pub place: Place,
    /// The text of the source.
    pub text: String,
}

/// The check of the place that a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceCheck {
    /// The reference names no place, or the source does not have the quote.
    NotChecked,
    /// The quote is at the place.
    Correct,
    /// The quote is at a different place.
    Wrong,
    /// The source does not tell its pages, blocks or regions.
    Unknown,
}

impl PlaceCheck {
    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::NotChecked => "not_checked",
            Self::Correct => "correct",
            Self::Wrong => "wrong",
            Self::Unknown => "unknown",
        }
    }
}

/// The check of one quote.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteCheck {
    /// The result.
    pub verdict: Verdict,
    /// The part of the quote that the passage has, in percent. 100 means the
    /// same words with no scanner error.
    pub confidence: u32,
    /// The number of scanner errors.
    pub drift: u32,
    /// The check of the place.
    pub place: PlaceCheck,
    /// The best passage of the sources.
    pub passage: Option<Passage>,
    /// The differences of an altered quote, or the words with scanner
    /// errors.
    pub changes: Vec<QuoteChange>,
}

/// The settings of [`verify`].
#[derive(Debug, Clone, Copy)]
pub struct QuoteOptions {
    /// The most scanner errors for each 100 characters of a quote. A quote
    /// can always have one error.
    pub max_drift_percent: u32,
    /// The distance between a cited region and the text that still counts as
    /// the same region, in the units of the source.
    pub tolerance: f32,
    /// The caps of the check. The caps apply to all sources together.
    pub limits: CompareLimits,
}

impl Default for QuoteOptions {
    fn default() -> Self {
        Self {
            max_drift_percent: 8,
            tolerance: 2.0,
            limits: CompareLimits::default(),
        }
    }
}

/// Checks each quote. The result has one [`QuoteCheck`] for each quote.
/// `check` runs at regular intervals, and the work stops when it returns
/// `false`.
///
/// # Errors
///
/// The sources or the quotes are above a cap of [`CompareLimits`], or
/// `check` stopped the work.
pub fn verify(
    sources: &[Source],
    quotes: &[Quote],
    options: &QuoteOptions,
    check: &mut dyn FnMut() -> bool,
) -> Result<Vec<QuoteCheck>, CompareError> {
    cap("quotes", quotes.len(), options.limits.max_nodes)?;
    let bytes = quotes.iter().map(|quote| quote.text.len()).sum();
    cap("bytes of quotes", bytes, options.limits.max_text_bytes)?;
    let index = Index::new(sources, &options.limits)?;
    let mut budget = Budget::new(options.limits.max_steps, check);
    let mut out = Vec::with_capacity(quotes.len());
    for quote in quotes {
        not_cancelled(&mut budget)?;
        let mut checker = Checker {
            sources,
            index: &index,
            options,
            quote,
            budget: &mut budget,
        };
        out.push(checker.run());
    }
    not_cancelled(&mut budget)?;
    Ok(out)
}

/// The checks as JSON, with the schema `weavon-citations/1`.
pub fn to_json(quotes: &[Quote], checks: &[QuoteCheck], indent: Option<usize>) -> String {
    let mut writer = indent.map_or_else(JsonWriter::new, JsonWriter::pretty);
    writer.object(|w| {
        w.field_str("schema", "weavon-citations/1");
        let failed = checks.iter().filter(|check| !check.verdict.passes());
        w.field_u64("failed", failed.count() as u64);
        w.field("quotes", |w| {
            w.array(|w| {
                for (quote, check) in quotes.iter().zip(checks) {
                    w.item(|w| write_check(w, quote, check));
                }
            });
        });
    });
    writer.into_string()
}

fn write_check(w: &mut JsonWriter, quote: &Quote, check: &QuoteCheck) {
    w.object(|w| {
        w.field_str("quote", &quote.text);
        w.field("sources", |w| {
            w.array(|w| {
                for source in &quote.sources {
                    w.item_str(source);
                }
            });
        });
        w.field_str("verdict", check.verdict.name());
        w.field_bool("passes", check.verdict.passes());
        w.field_u64("confidence_percent", check.confidence.into());
        w.field_u64("drift", check.drift.into());
        w.field_str("place", check.place.name());
        if let Some(passage) = &check.passage {
            w.field("passage", |w| {
                w.object(|w| {
                    w.field_str("source", &passage.source);
                    if let Some(pages) = &passage.place.pages {
                        w.field_u64("first_page", (*pages.start()).into());
                        w.field_u64("last_page", (*pages.end()).into());
                    }
                    if let Some(block) = passage.place.block {
                        w.field_u64("block", block.into());
                    }
                    if let Some(bbox) = passage.place.bbox {
                        w.field("bbox", |w| {
                            w.array(|w| {
                                for value in bbox {
                                    w.item(|w| {
                                        w.f64(value.into());
                                    });
                                }
                            });
                        });
                    }
                    w.field_str("text", &passage.text);
                });
            });
        }
        w.field("changes", |w| {
            w.array(|w| {
                for change in &check.changes {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("kind", change.kind.name());
                            w.field_str("source", &change.source);
                            w.field_str("quote", &change.quote);
                        });
                    });
                }
            });
        });
    });
}

/// The matches of all parts of a quote in one source.
#[derive(Debug, Clone)]
struct Found {
    parts: Vec<Match>,
    place: PlaceCheck,
}

impl Found {
    fn changes(&self) -> impl Iterator<Item = &QuoteChange> {
        self.parts.iter().flat_map(|part| &part.changes)
    }

    fn drift(&self) -> u32 {
        self.parts.iter().map(|part| part.drift).sum()
    }

    fn shared(&self) -> usize {
        self.parts.iter().map(|part| part.shared).sum()
    }
}

struct Checker<'c, 's, 'b, 'k> {
    sources: &'s [Source],
    index: &'c Index<'s>,
    options: &'c QuoteOptions,
    quote: &'c Quote,
    budget: &'b mut Budget<'k>,
}

impl Checker<'_, '_, '_, '_> {
    fn run(&mut self) -> QuoteCheck {
        let known = |id: &String| self.sources.iter().any(|source| source.id == *id);
        let is_known = self.quote.sources.iter().all(known);
        let text = clean(&self.quote.text);
        let parts = quote_parts(&text, self.index);
        if parts.is_empty() {
            return self.check_reference(is_known);
        }
        let (cited, others): (Vec<usize>, Vec<usize>) =
            (0..self.sources.len()).partition(|&source| self.is_cited(source));
        let mut best = self.search(&cited, &parts);
        let mut accepted = best.as_ref().is_some_and(|f| self.accepts(f, &text));
        let mut is_elsewhere = false;
        if !accepted {
            let other = self.search(&others, &parts);
            is_elsewhere = other.as_ref().is_some_and(|f| self.accepts(f, &text));
            let shared = |found: &Option<Found>| found.as_ref().map_or(0, Found::shared);
            if is_elsewhere || shared(&other) > shared(&best) {
                best = other;
                accepted = is_elsewhere;
            }
        }
        let words: usize = parts.iter().map(Vec::len).sum();
        let is_long = parts.iter().any(|part| part.len() > MAX_WORDS);
        let verdict = match &best {
            _ if !is_known => Verdict::UnknownSource,
            Some(_) if is_elsewhere => Verdict::Misattributed,
            Some(found) if accepted => match found.place {
                PlaceCheck::Wrong => Verdict::WrongPlace,
                _ if found.drift() > 0 => Verdict::Drifted,
                _ if self.is_exact(found) => Verdict::Exact,
                _ => Verdict::SameWords,
            },
            _ if is_long || self.budget.is_empty() => Verdict::Unchecked,
            Some(found)
                if found.shared() >= ALTERED_WORDS
                    && found.shared() * 100 >= words * ALTERED_PERCENT =>
            {
                Verdict::Altered
            }
            _ => Verdict::NotFound,
        };
        let found = best.filter(|_| verdict != Verdict::NotFound && verdict != Verdict::Unchecked);
        self.result(verdict, found, &parts, &text)
    }

    fn is_cited(&self, source: usize) -> bool {
        let ids = &self.quote.sources;
        ids.is_empty() || ids.contains(&self.sources.at(source).id)
    }

    fn result(
        &self,
        verdict: Verdict,
        found: Option<Found>,
        parts: &[Vec<QuoteWord>],
        text: &str,
    ) -> QuoteCheck {
        let Some(found) = found else {
            return QuoteCheck {
                verdict,
                confidence: 0,
                drift: 0,
                place: PlaceCheck::NotChecked,
                passage: None,
                changes: Vec::new(),
            };
        };
        let words: usize = parts.iter().map(Vec::len).sum();
        let letters = text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        let lost = (found.drift() as usize * 100).div_ceil(letters);
        let added: usize = parts.iter().flatten().filter(|word| word.added).count();
        let shared = (found.shared() + added).min(words) * 100 / words.max(1);
        let is_altered = found.changes().next().is_some();
        let confidence = shared
            .saturating_sub(lost)
            .min(if is_altered { 99 } else { 100 });
        let mut changes = Vec::new();
        for part in &found.parts {
            changes.extend_from_slice(if is_altered {
                &part.changes
            } else {
                &part.drifted
            });
        }
        QuoteCheck {
            verdict,
            confidence: confidence as u32,
            drift: found.drift(),
            place: found.place,
            passage: self.passage(&found),
            changes,
        }
    }

    fn check_reference(&self, is_known: bool) -> QuoteCheck {
        let place = if self.quote.place.is_empty() {
            PlaceCheck::NotChecked
        } else {
            let mut best = PlaceCheck::Wrong;
            for source in (0..self.sources.len()).filter(|&source| self.is_cited(source)) {
                for segment in &self.sources.at(source).segments {
                    match self.check_place(std::iter::once(&segment.place)) {
                        PlaceCheck::Correct => best = PlaceCheck::Correct,
                        PlaceCheck::Unknown if best == PlaceCheck::Wrong => {
                            best = PlaceCheck::Unknown;
                        }
                        _ => {}
                    }
                }
            }
            best
        };
        let verdict = if !is_known {
            Verdict::UnknownSource
        } else if self.quote.sources.is_empty() {
            Verdict::NotFound
        } else if place == PlaceCheck::Wrong {
            Verdict::WrongPlace
        } else {
            Verdict::Reference
        };
        QuoteCheck {
            verdict,
            confidence: if verdict.passes() { 100 } else { 0 },
            drift: 0,
            place,
            passage: None,
            changes: Vec::new(),
        }
    }

    fn accepts(&self, found: &Found, text: &str) -> bool {
        let letters = text.chars().filter(|c| !c.is_whitespace()).count();
        let most = letters as u64 * u64::from(self.options.max_drift_percent) / 100;
        found.changes().next().is_none() && u64::from(found.drift()) <= most.max(1)
    }

    fn search(&mut self, sources: &[usize], parts: &[Vec<QuoteWord>]) -> Option<Found> {
        let mut best: Option<Found> = None;
        let mut approximate = Vec::new();
        for &source in sources {
            let range = self.index.source_range(source);
            let exact: Vec<Vec<Range<usize>>> = parts
                .iter()
                .map(|part| verbatim(self.index, &range, part, self.budget))
                .collect();
            if exact.iter().any(Vec::is_empty) {
                approximate.push((range, exact));
                continue;
            }
            let found =
                self.best_passage(&exact.iter().map(|part| matches(part)).collect::<Vec<_>>());
            if let Some(found) = found {
                keep(&mut best, found);
            }
        }
        if best
            .as_ref()
            .is_some_and(|best| best.changes().next().is_none())
        {
            return best;
        }
        let everywhere: Option<Vec<Vec<Match>>> = (approximate.len() > FEW_SOURCES).then(|| {
            let all = self.index.all();
            let find = |part: &Vec<QuoteWord>| {
                similar(self.index, &all, part, WINDOWS * FEW_SOURCES, self.budget)
            };
            parts.iter().map(find).collect()
        });
        for (range, exact) in approximate {
            let mut all = Vec::with_capacity(parts.len());
            for (at, (part, exact)) in parts.iter().zip(exact).enumerate() {
                all.push(match &everywhere {
                    _ if !exact.is_empty() => matches(&exact),
                    Some(found) => {
                        let mut inside = found.at(at).clone();
                        inside.retain(|m| range.contains(&m.tokens.start));
                        inside
                    }
                    None => similar(self.index, &range, part, WINDOWS, self.budget),
                });
            }
            if let Some(found) = self.best_passage(&all) {
                keep(&mut best, found);
            }
        }
        best
    }

    fn best_passage(&self, parts: &[Vec<Match>]) -> Option<Found> {
        let mut best: Option<Found> = None;
        let (first, rest) = parts.split_first()?;
        let starts = if rest.is_empty() {
            usize::MAX
        } else {
            MAX_STARTS
        };
        for start in first.iter().take(starts) {
            let mut chosen = vec![start.clone()];
            for part in rest {
                let end = chosen.last().map_or(0, |last| last.tokens.end);
                let after = part.iter().filter(|next| next.tokens.start >= end);
                let next = after.min_by_key(|next| (next.cost, next.tokens.start));
                let Some(next) = next.or_else(|| part.first()) else {
                    continue;
                };
                let mut next = next.clone();
                if next.tokens.start < end {
                    next.changes.push(QuoteChange {
                        kind: ChangeKind::Word,
                        source: self.index.text(&next.tokens),
                        quote: ELLIPSIS.to_string(),
                    });
                } else {
                    next.changes.extend(self.omitted(end..next.tokens.start));
                }
                chosen.push(next);
            }
            let places = chosen
                .iter()
                .flat_map(|m| self.index.segment_places(&m.tokens));
            let place = self.check_place(places);
            keep(
                &mut best,
                Found {
                    parts: chosen,
                    place,
                },
            );
            let done = |best: &Found| {
                best.changes().next().is_none()
                    && best.drift() == 0
                    && best.place != PlaceCheck::Wrong
            };
            if rest.is_empty() && best.as_ref().is_some_and(done) {
                break;
            }
        }
        best
    }

    /// A negation that an ellipsis hides next to the quoted parts.
    fn omitted(&self, tokens: Range<usize>) -> Option<QuoteChange> {
        let is_near =
            |at: &usize| at - tokens.start < OMITTED_ENDS || tokens.end - at <= OMITTED_ENDS;
        let negation = tokens
            .clone()
            .filter(is_near)
            .find(|&at| words::sense(self.index.norm(at)) == ChangeKind::Negation)?;
        Some(QuoteChange {
            kind: ChangeKind::Negation,
            source: self.index.text(&(negation..negation + 1)),
            quote: ELLIPSIS.to_string(),
        })
    }

    fn check_place<'p>(&self, found: impl Iterator<Item = &'p Place>) -> PlaceCheck {
        let cited = &self.quote.place;
        if cited.is_empty() {
            return PlaceCheck::NotChecked;
        }
        let mut result = PlaceCheck::Wrong;
        let (mut inside, mut outside) = (0, 0);
        for place in found {
            let known = (cited.pages.is_none() || place.pages.is_some())
                && (cited.block.is_none() || place.block.is_some())
                && (cited.bbox.is_none() || place.bbox.is_some());
            if !known {
                result = PlaceCheck::Unknown;
                continue;
            }
            let pages = match (&cited.pages, &place.pages) {
                (Some(cited), Some(place)) => {
                    cited.start() <= place.end() && place.start() <= cited.end()
                }
                _ => true,
            };
            let block = cited.block.is_none() || cited.block == place.block;
            let region = match (&cited.bbox, &place.bbox) {
                (Some(cited), Some(place)) => overlaps(cited, place, self.options.tolerance),
                _ => true,
            };
            if pages && block && region {
                inside += 1;
            } else {
                outside += 1;
            }
        }
        // A quote can continue on the next page or in the next block. Most
        // of its lines must be in a cited region.
        let enough = if cited.bbox.is_some() {
            inside > outside
        } else {
            inside > 0
        };
        if enough { PlaceCheck::Correct } else { result }
    }

    fn is_exact(&self, found: &Found) -> bool {
        let [part] = found.parts.as_slice() else {
            return false;
        };
        let source = self.index.text(&part.tokens);
        let mut quoted = self
            .quote
            .text
            .trim_matches(|c: char| !c.is_alphanumeric())
            .split_whitespace();
        let source = source.trim_matches(|c: char| !c.is_alphanumeric());
        source
            .split_whitespace()
            .all(|word| quoted.next() == Some(word))
            && quoted.next().is_none()
    }

    fn passage(&self, found: &Found) -> Option<Passage> {
        let first = found.parts.first()?;
        let source = self.index.source_of(first.tokens.start);
        let texts: Vec<String> = found
            .parts
            .iter()
            .map(|part| self.index.text(&part.tokens))
            .collect();
        let mut place = Place::default();
        for part in &found.parts {
            for next in self.index.segment_places(&part.tokens) {
                if let Some(pages) = &next.pages {
                    let (start, end) = (*pages.start(), *pages.end());
                    let old = place.pages.take().unwrap_or(start..=end);
                    place.pages = Some(start.min(*old.start())..=end.max(*old.end()));
                }
                place.block = place.block.or(next.block);
                if let Some(b) = next.bbox {
                    let a = place.bbox.unwrap_or(b);
                    place.bbox = Some([
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ]);
                }
            }
        }
        Some(Passage {
            source: self.sources.at(source).id.clone(),
            place,
            text: texts.join(" \u{2026} "),
        })
    }
}

fn matches(exact: &[Range<usize>]) -> Vec<Match> {
    let found = |tokens: &Range<usize>| Match {
        tokens: tokens.clone(),
        drift: 0,
        drifted: Vec::new(),
        changes: Vec::new(),
        shared: tokens.len(),
        cost: 0,
    };
    exact.iter().map(found).collect()
}

fn keep(best: &mut Option<Found>, found: Found) {
    let rank = |found: &Found| {
        let changes = found.changes().count();
        let start = found.parts.first().map_or(0, |part| part.tokens.start);
        let end = found.parts.last().map_or(0, |part| part.tokens.end);
        (
            changes,
            found.place == PlaceCheck::Wrong,
            found.drift(),
            std::cmp::Reverse(found.shared()),
            end.saturating_sub(start),
        )
    };
    if best.as_ref().is_none_or(|best| rank(&found) < rank(best)) {
        *best = Some(found);
    }
}

/// `true` when the smaller of two regions is at least half inside the other.
fn overlaps(cited: &[f32; 4], place: &[f32; 4], tolerance: f32) -> bool {
    let grown = [
        cited[0].min(cited[2]) - tolerance,
        cited[1].min(cited[3]) - tolerance,
        cited[0].max(cited[2]) + tolerance,
        cited[1].max(cited[3]) + tolerance,
    ];
    let width = grown[2].min(place[2]) - grown[0].max(place[0]);
    let height = grown[3].min(place[3]) - grown[1].max(place[1]);
    let area = |b: &[f32; 4]| (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let smaller = area(&grown).min(area(place));
    width >= 0.0 && height >= 0.0 && width * height * 2.0 >= smaller
}

/// Gives each ellipsis one character, and removes the brackets inside a
/// word, as in `[T]he`.
fn clean(text: &str) -> Cow<'_, str> {
    let has_dots = text.contains("..") || text.contains(". .");
    if !has_dots && !text.contains('[') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let dots = ellipsis_end(rest);
        if dots > 0 {
            out.push(ELLIPSIS);
            rest = rest.at(dots..);
            continue;
        }
        let after = rest.at(c.len_utf8()..);
        if c == '['
            && let Some((inner, next)) = after.split_once(']')
            && inner.chars().count() <= 3
            && inner.chars().all(char::is_alphabetic)
            && (next.starts_with(char::is_alphabetic) || out.ends_with(char::is_alphabetic))
        {
            out.push_str(inner);
            rest = next;
            continue;
        }
        out.push(c);
        rest = after;
    }
    Cow::Owned(out)
}

/// The length of `...`, `. . .`, `[...]` or `[…]` at the start of a text.
fn ellipsis_end(text: &str) -> usize {
    let inner = text.strip_prefix('[').unwrap_or(text);
    let bracket = text.len() - inner.len();
    let mut end = 0;
    let mut dots = 0;
    for (at, c) in inner.char_indices() {
        match c {
            '.' => dots += 1,
            ELLIPSIS => dots += 3,
            ' ' if dots > 0 => continue,
            _ => break,
        }
        end = at + c.len_utf8();
    }
    if dots < 3 {
        return 0;
    }
    if bracket == 0 {
        return end;
    }
    if inner.at(end..).trim_start().starts_with(']') {
        let close = inner.at(end..).find(']').unwrap_or(0);
        return bracket + end + close + 1;
    }
    0
}
