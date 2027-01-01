//! A digest of the words of a document, to find documents that overlap.

use std::fmt;

use weavon_ast::Pandoc;
use weavon_ast::align::{SpacelessTokens, contains_spaceless_script};

use crate::compare::{fold, mix, stable_hash, text_of};

const SHINGLE: usize = 4;
const KEPT: usize = 128;

/// The smallest hashes of the four-word sequences of a document.
///
/// Two documents that share text share a part of these hashes, also when the
/// layout, the case and the punctuation differ. The digest is the same in
/// each build and on each machine. [`Display`](fmt::Display) writes the
/// number of different sequences and the hashes in hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SemanticDigest {
    shingles: u64,
    smallest: Vec<u64>,
}

impl SemanticDigest {
    /// The digest of the text of the blocks of `doc`.
    pub fn of(doc: &Pandoc) -> Self {
        Self::of_text(&text_of(&doc.blocks))
    }

    pub(crate) fn of_text(text: &str) -> Self {
        let folded = fold(text);
        let mut words: Vec<u64> = Vec::new();
        for word in folded.split(' ').filter(|word| !word.is_empty()) {
            if contains_spaceless_script(word) {
                words.extend(SpacelessTokens::new(word).map(|unit| stable_hash(unit.as_bytes())));
            } else {
                words.push(stable_hash(word.as_bytes()));
            }
        }
        let mut all: Vec<u64> = words
            .windows(SHINGLE.min(words.len()).max(1))
            .map(|shingle| shingle.iter().fold(0, |hash, &word| mix(hash ^ word)))
            .collect();
        all.sort_unstable();
        all.dedup();
        let shingles = all.len() as u64;
        all.truncate(KEPT);
        Self {
            shingles,
            smallest: all,
        }
    }

    /// An estimate of the shared part of both texts, in percent of the text
    /// of both. Equal texts give 100.
    pub fn resemblance_percent(&self, other: &Self) -> u32 {
        percent(self.shared(other))
    }

    /// An estimate of the part of the shorter text that is in the longer
    /// text, in percent. A document and an excerpt of it give about 100.
    pub fn overlap_percent(&self, other: &Self) -> u32 {
        let shared = self.shared(other);
        let shorter = self.shingles.min(other.shingles);
        if shorter == 0 {
            return percent(shared);
        }
        let both = (self.shingles + other.shingles) as f64 * shared / (1.0 + shared);
        percent(both / shorter as f64)
    }

    fn shared(&self, other: &Self) -> f64 {
        let mut sample: Vec<u64> = self
            .smallest
            .iter()
            .chain(&other.smallest)
            .copied()
            .collect();
        sample.sort_unstable();
        sample.dedup();
        sample.truncate(KEPT);
        if sample.is_empty() {
            return 1.0;
        }
        let has = |digest: &Self, hash: &u64| digest.smallest.binary_search(hash).is_ok();
        let common = sample
            .iter()
            .filter(|hash| has(self, hash) && has(other, hash))
            .count();
        common as f64 / sample.len() as f64
    }
}

fn percent(part: f64) -> u32 {
    (part.clamp(0.0, 1.0) * 100.0).round() as u32
}

impl fmt::Display for SemanticDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.shingles)?;
        self.smallest
            .iter()
            .try_for_each(|hash| write!(f, "{hash:016x}"))
    }
}
