use std::collections::HashMap;
use std::fmt;
use std::ops::Range;

use weavon_ast::SortColdFn as _;
use weavon_core::shared::{sha256, sha256_parts};

use crate::error::IndexError;
use crate::fold::fold;

const MAX_WORD_CHARS: usize = 32;

/// What a segmenter makes tokens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentMode {
    /// The text of a document. The tokens must hold each token that
    /// [`SegmentMode::Query`] can give for a part of the text, and each
    /// character and each pair of adjacent characters. A query token longer
    /// than [`IndexLimits::max_token_bytes`](crate::IndexLimits::max_token_bytes)
    /// becomes its pairs or its characters.
    Index,
    /// The text of a query. Fewer and longer tokens give fewer false hits.
    Query,
}

/// The identity of a segmenter. An index records it, and opens only with a
/// segmenter of the same identity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SegmenterId {
    label: String,
    fingerprint: [u8; 32],
}

impl SegmenterId {
    /// Makes an identity from a label for messages and a SHA-256 of the
    /// rules and the data of the segmenter.
    pub fn new(label: impl Into<String>, fingerprint: [u8; 32]) -> Self {
        SegmenterId {
            label: label.into(),
            fingerprint,
        }
    }

    /// Returns the label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns the fingerprint.
    pub fn fingerprint(&self) -> &[u8; 32] {
        &self.fingerprint
    }
}

/// Splits a run of CJK text into tokens.
///
/// A run is folded text of the scripts that do not put spaces between
/// words. These scripts are Han, Hiragana, Katakana, Hangul, Bopomofo, Thai,
/// Lao, Khmer and Myanmar. The segmenter gives the byte range in the run of each token.
pub trait CjkSegmenter: Send + Sync {
    /// Returns the identity of the segmenter.
    fn id(&self) -> SegmenterId;

    /// Calls `token` with the byte range of each token of `run`.
    fn segment(&self, run: &str, mode: SegmentMode, token: &mut dyn FnMut(Range<usize>));
}

/// The segmenter with no data. Each character and each pair of adjacent
/// characters of a run is a token of a document, and each pair is a token
/// of a query.
#[derive(Debug, Clone, Copy, Default)]
pub struct BigramSegmenter;

impl CjkSegmenter for BigramSegmenter {
    fn id(&self) -> SegmenterId {
        SegmenterId::new("bigram", sha256(b"weavon-index bigram segmenter 1"))
    }

    fn segment(&self, run: &str, mode: SegmentMode, token: &mut dyn FnMut(Range<usize>)) {
        let bounds = char_bounds(run);
        match mode {
            SegmentMode::Index => unigrams_and_bigrams(&bounds, token),
            SegmentMode::Query => query_ngrams(&bounds, 0, bounds.len() - 1, token),
        }
    }
}

/// A segmenter with a word list.
///
/// A query run is split by bidirectional maximum matching. The forward and
/// the backward longest-match splits are made, and the split with fewer
/// words wins, then the split with fewer single characters, then the split
/// with the larger sum of word frequencies, then the backward split.
/// Characters that are not words become pairs, as with [`BigramSegmenter`].
/// A document run gives each character, each pair, and each occurrence of
/// each word of three characters or more, so a query word matches only the
/// documents that hold the whole word.
pub struct DictCjkSegmenter {
    index: HashMap<String, usize>,
    entries: Vec<Option<u32>>,
    longest: usize,
    words: usize,
    id: SegmenterId,
}

impl DictCjkSegmenter {
    /// Reads a word list. The list is UTF-8 text with one word on each line,
    /// then optionally a frequency and other fields, separated by spaces or tabs.
    /// Empty lines and lines that start with `#` do not count. Each word is
    /// folded with [`fold`]. A word with a character of a different script
    /// can never match a run, so the reader skips it.
    ///
    /// # Errors
    ///
    /// [`IndexError::InvalidDictionary`] when the text is not UTF-8, a
    /// frequency is not a number, or a word has more than 32 characters.
    pub fn from_utf8(data: &[u8]) -> Result<Self, IndexError> {
        let text = std::str::from_utf8(data).map_err(|error| IndexError::InvalidDictionary {
            line: 1 + data[..error.valid_up_to()]
                .iter()
                .filter(|&&b| b == b'\n')
                .count(),
            reason: cold!("the text is not UTF-8"),
        })?;
        let mut raw_words: Vec<(String, u32)> = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let word = fold(fields.next().unwrap_or_default());
            let freq = match fields.next() {
                Some(field) => {
                    weavon_data::parse_u32(field).ok_or(IndexError::InvalidDictionary {
                        line: number + 1,
                        reason: cold!("the frequency is not a whole number"),
                    })?
                }
                None => 1,
            };
            if word.chars().count() > MAX_WORD_CHARS {
                return Err(IndexError::InvalidDictionary {
                    line: number + 1,
                    reason: cold!("the word has more than 32 characters"),
                });
            }
            if word.is_empty() || !word.chars().all(is_cjk) {
                continue;
            }
            raw_words.push((word, freq));
        }
        raw_words.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        let mut sorted: Vec<(String, u32)> = Vec::with_capacity(raw_words.len());
        for (word, freq) in raw_words {
            match sorted.last_mut() {
                Some((prev, kept)) if *prev == word => *kept = (*kept).max(freq),
                _ => sorted.push((word, freq)),
            }
        }
        Ok(Self::from_words(&sorted))
    }

    fn from_words(sorted: &[(String, u32)]) -> Self {
        let mut listing = Vec::new();
        let mut freq_buf = String::new();
        for (word, freq) in sorted {
            listing.extend_from_slice(word.as_bytes());
            listing.push(b'\t');
            freq_buf.clear();
            weavon_data::push_u64(&mut freq_buf, u64::from(*freq));
            listing.extend_from_slice(freq_buf.as_bytes());
            listing.push(b'\n');
        }
        let fingerprint = sha256_parts(&[b"weavon-index dictionary segmenter 1\n", &listing]);
        let mut label = String::from("dictionary of ");
        weavon_data::push_usize(&mut label, sorted.len());
        label.push_str(" words (");
        for &b in &fingerprint[..4] {
            weavon_data::push_hex(&mut label, u64::from(b), 2, false);
        }
        label.push(')');
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut entries: Vec<Option<u32>> = Vec::new();
        let mut longest = 1;
        for (word, freq) in sorted {
            let bounds = char_bounds(word);
            longest = longest.max(bounds.len() - 1);
            for end in &bounds[1..bounds.len() - 1] {
                let prefix = &word[..*end];
                if !index.contains_key(prefix) {
                    let slot = entries.len();
                    index.insert(prefix.to_owned(), slot);
                    entries.push(None);
                }
            }
            match index.get(word.as_str()).copied() {
                Some(slot) => {
                    if let Some(entry) = entries.get_mut(slot) {
                        *entry = Some(*freq);
                    }
                }
                None => {
                    let slot = entries.len();
                    index.insert(word.clone(), slot);
                    entries.push(Some(*freq));
                }
            }
        }
        DictCjkSegmenter {
            index,
            entries,
            longest,
            words: sorted.len(),
            id: SegmenterId::new(label, fingerprint),
        }
    }

    /// Returns the number of words.
    pub fn len(&self) -> usize {
        self.words
    }

    /// Returns `true` when the list has no word.
    pub fn is_empty(&self) -> bool {
        self.words == 0
    }

    fn lookup(&self, word: &str) -> Option<Option<u32>> {
        self.index
            .get(word)
            .and_then(|&slot| self.entries.get(slot).copied())
    }

    fn word_freq(&self, word: &str) -> Option<u32> {
        self.lookup(word).flatten()
    }

    fn forward(&self, run: &str, bounds: &[usize]) -> Split {
        let chars = bounds.len() - 1;
        let mut split = Split::default();
        let mut start = 0;
        while start < chars {
            let mut end = start + 1;
            let mut next = start + 1;
            while next <= chars.min(start + self.longest) {
                match self.lookup(&run[bounds[start]..bounds[next]]) {
                    Some(Some(_)) => end = next,
                    Some(None) => {}
                    None => break,
                }
                next += 1;
            }
            split.push(self, run, bounds, start, end);
            start = end;
        }
        split
    }

    fn backward(&self, run: &str, bounds: &[usize]) -> Split {
        let mut split = Split::default();
        let mut end = bounds.len() - 1;
        while end > 0 {
            let start = (end.saturating_sub(self.longest)..end - 1)
                .find(|&start| self.word_freq(&run[bounds[start]..bounds[end]]).is_some())
                .unwrap_or(end - 1);
            split.push(self, run, bounds, start, end);
            end = start;
        }
        split.words.reverse();
        split
    }
}

impl fmt::Debug for DictCjkSegmenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DictCjkSegmenter")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl CjkSegmenter for DictCjkSegmenter {
    fn id(&self) -> SegmenterId {
        self.id.clone()
    }

    fn segment(&self, run: &str, mode: SegmentMode, token: &mut dyn FnMut(Range<usize>)) {
        let bounds = char_bounds(run);
        match mode {
            SegmentMode::Index => {
                unigrams_and_bigrams(&bounds, token);
                self.long_words(run, &bounds, token);
            }
            SegmentMode::Query => {
                let forward = self.forward(run, &bounds);
                let backward = self.backward(run, &bounds);
                let split = if forward.rank() < backward.rank() {
                    forward
                } else {
                    backward
                };
                split.emit(&bounds, token);
            }
        }
    }
}

impl DictCjkSegmenter {
    fn long_words(&self, run: &str, bounds: &[usize], token: &mut dyn FnMut(Range<usize>)) {
        let chars = bounds.len() - 1;
        for start in 0..chars {
            for end in start + 1..=chars.min(start + self.longest) {
                let Some(freq) = self.lookup(&run[bounds[start]..bounds[end]]) else {
                    break;
                };
                if freq.is_some() && end - start >= 3 {
                    token(bounds[start]..bounds[end]);
                }
            }
        }
    }
}

#[derive(Default)]
struct Split {
    words: Vec<(usize, usize, bool)>,
    singles: usize,
    freq: u64,
}

impl Split {
    fn push(
        &mut self,
        dict: &DictCjkSegmenter,
        run: &str,
        bounds: &[usize],
        start: usize,
        end: usize,
    ) {
        let freq = dict.word_freq(&run[bounds[start]..bounds[end]]);
        if end - start == 1 {
            self.singles += 1;
        }
        self.freq += u64::from(freq.unwrap_or(0));
        self.words.push((start, end, freq.is_some()));
    }

    fn rank(&self) -> (usize, usize, std::cmp::Reverse<u64>) {
        (self.words.len(), self.singles, std::cmp::Reverse(self.freq))
    }

    fn emit(&self, bounds: &[usize], token: &mut dyn FnMut(Range<usize>)) {
        let mut gap: Option<usize> = None;
        for &(start, end, known) in &self.words {
            if !known {
                gap.get_or_insert(start);
                continue;
            }
            if let Some(from) = gap.take() {
                query_ngrams(bounds, from, start, token);
            }
            token(bounds[start]..bounds[end]);
        }
        if let Some(from) = gap {
            query_ngrams(bounds, from, bounds.len() - 1, token);
        }
    }
}

fn char_bounds(run: &str) -> Vec<usize> {
    let mut bounds: Vec<usize> = run.char_indices().map(|(offset, _)| offset).collect();
    bounds.push(run.len());
    bounds
}

fn unigrams_and_bigrams(bounds: &[usize], token: &mut dyn FnMut(Range<usize>)) {
    for pair in bounds.windows(2) {
        token(pair[0]..pair[1]);
    }
    for triple in bounds.windows(3) {
        token(triple[0]..triple[2]);
    }
}

fn query_ngrams(bounds: &[usize], from: usize, to: usize, token: &mut dyn FnMut(Range<usize>)) {
    if to == from + 1 {
        token(bounds[from]..bounds[to]);
        return;
    }
    for start in from..to.saturating_sub(1) {
        token(bounds[start]..bounds[start + 2]);
    }
}

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x0E00..=0x0EFF // Thai, Lao
        | 0x1000..=0x109F // Myanmar
        | 0x1100..=0x11FF // Hangul Jamo
        | 0x1780..=0x17FF // Khmer
        | 0x3005..=0x3007 // iteration mark, closing mark, ideographic zero
        | 0x303B // vertical ideographic iteration mark
        | 0x3040..=0x30FF // Hiragana, Katakana
        | 0x3100..=0x318F // Bopomofo, Hangul compatibility Jamo
        | 0x31A0..=0x31BF // Bopomofo extended
        | 0x31F0..=0x31FF // Katakana phonetic extensions
        | 0x3400..=0x4DBF // CJK extension A
        | 0x4E00..=0x9FFF // CJK unified ideographs
        | 0xA960..=0xA97F // Hangul Jamo extended A
        | 0xAC00..=0xD7FF // Hangul syllables, Hangul Jamo extended B
        | 0xF900..=0xFAFF // CJK compatibility ideographs
        | 0x1AFF0..=0x1B16F // Kana extended-B, Kana supplement, Kana extended-A, small Kana extension
        | 0x20000..=0x3FFFF // CJK extensions B to J, CJK compatibility ideographs supplement
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(segmenter: &dyn CjkSegmenter, run: &str, mode: SegmentMode) -> Vec<String> {
        let mut out = Vec::new();
        segmenter.segment(run, mode, &mut |range| out.push(run[range].to_owned()));
        out
    }

    fn dict() -> DictCjkSegmenter {
        DictCjkSegmenter::from_utf8("北京 100\n大学 80\n北京大学 50\n东京 60\n东京大学 30\n研究 40\n研究生 10\n生命 30\n起源 20\n".as_bytes()).unwrap()
    }

    #[test]
    fn bigram_segmenter_gives_pairs_for_queries_and_all_grams_for_documents() {
        assert_eq!(
            tokens(&BigramSegmenter, "北京大学", SegmentMode::Query),
            ["北京", "京大", "大学"]
        );
        assert_eq!(tokens(&BigramSegmenter, "京", SegmentMode::Query), ["京"]);
        assert_eq!(
            tokens(&BigramSegmenter, "北京大", SegmentMode::Index),
            ["北", "京", "大", "北京", "京大"]
        );
    }

    #[test]
    fn dictionary_segmenter_keeps_whole_words_in_queries() {
        let dict = dict();
        assert_eq!(tokens(&dict, "北京大学", SegmentMode::Query), ["北京大学"]);
        assert_eq!(
            tokens(&dict, "研究生命起源", SegmentMode::Query),
            ["研究", "生命", "起源"]
        );
        assert_eq!(
            tokens(&dict, "王小明在北京", SegmentMode::Query),
            ["王小", "小明", "明在", "北京"]
        );
        assert_eq!(tokens(&dict, "我", SegmentMode::Query), ["我"]);
    }

    #[test]
    fn dictionary_documents_hold_every_query_token_of_their_text() {
        let dict = dict();
        let document = "他在东京大学和北京大学研究生命起源";
        let indexed = tokens(&dict, document, SegmentMode::Index);
        for query in ["北京大学", "东京大学", "研究生命起源", "大学研究", "京大"]
        {
            for token in tokens(&dict, query, SegmentMode::Query) {
                assert!(indexed.contains(&token), "{token} of {query}");
            }
        }
    }

    #[test]
    fn dictionary_reader_checks_its_input() {
        assert!(matches!(
            DictCjkSegmenter::from_utf8(b"\xff\n"),
            Err(IndexError::InvalidDictionary { line: 1, .. })
        ));
        assert!(matches!(
            DictCjkSegmenter::from_utf8("北京\n大学 many\n".as_bytes()),
            Err(IndexError::InvalidDictionary { line: 2, .. })
        ));
        let dict = DictCjkSegmenter::from_utf8("# words\n\nT恤 5\n北京\n".as_bytes()).unwrap();
        assert_eq!(dict.len(), 1);
        let same = DictCjkSegmenter::from_utf8("北京 1\n".as_bytes()).unwrap();
        assert_eq!(dict.id(), same.id());
        assert_ne!(dict.id(), BigramSegmenter.id());
    }
}
