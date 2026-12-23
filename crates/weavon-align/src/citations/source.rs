//! The words of all sources, with an index.

use std::collections::HashMap;
use std::ops::Range;

use weavon_ast::slicing::SliceExt as _;

use super::words::{Word, words};
use super::{Place, Source};
use crate::compare::{CompareError, CompareLimits, cap};

/// A word of a source: its form, and its place in a segment.
#[derive(Debug, Clone, Copy)]
pub(super) struct Token {
    pub(super) form: u32,
    pub(super) segment: u32,
    start: u32,
    end: u32,
}

pub(super) struct Index<'s> {
    sources: &'s [Source],
    pub(super) tokens: Vec<Token>,
    ranges: Vec<Range<usize>>,
    /// The source and the segment of each segment number.
    segments: Vec<(u32, u32)>,
    forms: Vec<String>,
    by_form: HashMap<String, u32>,
    /// The tokens with the form `f` are `places[starts[f]..starts[f + 1]]`.
    starts: Vec<usize>,
    places: Vec<u32>,
}

impl<'s> Index<'s> {
    pub(super) fn new(sources: &'s [Source], limits: &CompareLimits) -> Result<Self, CompareError> {
        cap("sources", sources.len(), limits.max_documents)?;
        let segments = sources.iter().flat_map(|source| &source.segments);
        let bytes = segments.map(|segment| segment.text.len()).sum();
        cap("bytes of text", bytes, limits.max_text_bytes)?;
        let most_tokens = limits.max_nodes.saturating_mul(8).min(u32::MAX as usize);

        let mut index = Self {
            sources,
            tokens: Vec::new(),
            ranges: Vec::with_capacity(sources.len()),
            segments: Vec::new(),
            forms: Vec::new(),
            by_form: HashMap::new(),
            starts: Vec::new(),
            places: Vec::new(),
        };
        for (number, source) in sources.iter().enumerate() {
            let first = index.tokens.len();
            for (at, segment) in source.segments.iter().enumerate() {
                let id = index.segments.len() as u32;
                index.segments.push((number as u32, at as u32));
                words(&segment.text, |word| {
                    // One word more than the cap is enough to see the error.
                    if index.tokens.len() <= most_tokens {
                        let token = Token {
                            form: 0,
                            segment: id,
                            start: word.start as u32,
                            end: word.end as u32,
                        };
                        let form = index.intern(word.norm);
                        index.tokens.push(Token { form, ..token });
                    }
                });
                cap("words", index.tokens.len(), most_tokens)?;
            }
            index.ranges.push(first..index.tokens.len());
        }
        index.fill_places();
        Ok(index)
    }

    fn intern(&mut self, norm: String) -> u32 {
        if let Some(&form) = self.by_form.get(&norm) {
            return form;
        }
        let form = self.forms.len() as u32;
        self.forms.push(norm.clone());
        self.by_form.insert(norm, form);
        form
    }

    fn fill_places(&mut self) {
        let mut starts = vec![0usize; self.forms.len() + 1];
        for token in &self.tokens {
            *starts.at_mut(token.form as usize + 1) += 1;
        }
        for form in 0..self.forms.len() {
            *starts.at_mut(form + 1) += starts.copy_at(form);
        }
        let mut next = starts.clone();
        let mut places = vec![0u32; self.tokens.len()];
        for (at, token) in self.tokens.iter().enumerate() {
            let slot = next.at_mut(token.form as usize);
            *places.at_mut(*slot) = at as u32;
            *slot += 1;
        }
        self.starts = starts;
        self.places = places;
    }

    pub(super) fn form(&self, norm: &str) -> Option<u32> {
        self.by_form.get(norm).copied()
    }

    pub(super) fn norm(&self, token: usize) -> &str {
        self.forms.at(self.tokens.at(token).form as usize)
    }

    /// `true` when no other token has the form of this token.
    pub(super) fn is_rare(&self, token: usize) -> bool {
        let form = self.tokens.at(token).form as usize;
        self.starts.copy_at(form + 1) - self.starts.copy_at(form) == 1
    }

    pub(super) fn places(&self, form: u32, range: &Range<usize>) -> &[u32] {
        let (from, to) = (form as usize, form as usize + 1);
        let all = self
            .places
            .at(self.starts.copy_at(from)..self.starts.copy_at(to));
        let first = all.partition_point(|&at| (at as usize) < range.start);
        let last = all.partition_point(|&at| (at as usize) < range.end);
        all.at(first..last)
    }

    pub(super) fn all(&self) -> Range<usize> {
        0..self.tokens.len()
    }

    pub(super) fn source_range(&self, source: usize) -> Range<usize> {
        self.ranges.at(source).clone()
    }

    pub(super) fn source_of(&self, token: usize) -> usize {
        self.segments.at(self.tokens.at(token).segment as usize).0 as usize
    }

    /// The text of a range of tokens, with one line for each segment.
    pub(super) fn text(&self, range: &Range<usize>) -> String {
        let mut out = String::new();
        for piece in self.pieces(range) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(piece);
        }
        out
    }

    fn pieces(&self, range: &Range<usize>) -> Vec<&'s str> {
        let tokens = self.tokens.at(range.clone());
        let runs: Vec<&[Token]> = tokens.chunk_by(|a, b| a.segment == b.segment).collect();
        let count = runs.len();
        runs.into_iter()
            .enumerate()
            .filter_map(|(at, run)| {
                let (first, last) = (run.first()?, run.last()?);
                let (source, segment) = self.segments.copy_at(first.segment as usize);
                let source = self.sources.at(source as usize);
                let text = source.segments.at(segment as usize).text.as_str();
                let start = if at == 0 { first.start as usize } else { 0 };
                let end = if at + 1 == count {
                    last.end as usize
                } else {
                    text.len()
                };
                Some(text.at(start..end))
            })
            .collect()
    }

    pub(super) fn segment_places(&self, range: &Range<usize>) -> impl Iterator<Item = &'s Place> {
        let tokens = self.tokens.at(range.clone());
        let runs = tokens.chunk_by(|a, b| a.segment == b.segment);
        let sources = self.sources;
        runs.filter_map(move |run| {
            let (source, segment) = self.segments.copy_at(run.first()?.segment as usize);
            let source = sources.at(source as usize);
            Some(&source.segments.at(segment as usize).place)
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct QuoteWord {
    pub(super) norm: String,
    /// The form in the index. `None` for a word that no source has.
    pub(super) form: Option<u32>,
    /// `true` for a word in square brackets, which the author of the quote
    /// added.
    pub(super) added: bool,
    /// The word as the quote shows it.
    pub(super) shown: String,
}

pub(super) fn quote_parts(text: &str, index: &Index<'_>) -> Vec<Vec<QuoteWord>> {
    let mut parts = Vec::new();
    for part in text.split(super::ELLIPSIS) {
        let mut found = Vec::new();
        let mut brackets: Vec<Range<usize>> = Vec::new();
        for (open, _) in part.match_indices('[') {
            let length = part.at(open..).find(']');
            brackets.extend(length.map(|length| open..open + length));
        }
        let mut bracket = brackets.iter().peekable();
        words(part, |word: Word| {
            while bracket
                .next_if(|bracket| bracket.end <= word.start)
                .is_some()
            {}
            found.push(QuoteWord {
                form: index.form(&word.norm),
                norm: word.norm,
                added: bracket.peek().is_some_and(|b| b.start < word.start),
                shown: part.at(word.start..word.end).to_owned(),
            });
        });
        if !found.is_empty() {
            parts.push(found);
        }
    }
    parts
}
