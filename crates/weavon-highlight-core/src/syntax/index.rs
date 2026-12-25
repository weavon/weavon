use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::{
    CharSet, Context, KW_GROUP_PROMOTE_HITS, Rule, WordSet, first_bit, length_bit, word_hash,
};
use crate::regex;
use crate::token::TokenType;

/// The index of the rules of a context by the next character. A clone is
/// empty, and the index takes no part in the comparison of contexts.
#[derive(Default)]
pub struct RuleIndex(pub OnceLock<Option<Box<FirstCharIndex>>>);

/// Merged open-addressing lookup table for a consecutive run of plain
/// case-sensitive keyword rules sharing identical ASCII-only delimiters.
pub struct KeywordGroup {
    pub start_rule: u8,
    pub len: u8,
    pub delims_ascii: u128,
    lengths: u64,
    firsts: u128,
    text: Box<str>,
    slots: Box<[(u32, u32, TokenType, u8)]>,
}

pub const EMPTY_KW_SLOT: (u32, u32, TokenType, u8) = (u32::MAX, u32::MAX, TokenType::Normal, 0);

impl KeywordGroup {
    pub fn from_parts(
        start_rule: u8,
        len: u8,
        delims_ascii: u128,
        lengths: u64,
        firsts: u128,
        text: Box<str>,
        slots: Box<[(u32, u32, TokenType, u8)]>,
    ) -> KeywordGroup {
        KeywordGroup {
            start_rule,
            len,
            delims_ascii,
            lengths,
            firsts,
            text,
            slots,
        }
    }

    #[inline]
    pub fn lookup(&self, word: &str) -> Option<(TokenType, u8)> {
        if (self.lengths & length_bit(word)) == 0 || (self.firsts & first_bit(word)) == 0 {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut i = word_hash(word.as_bytes()) as usize & mask;
        while let Some(&(start, end, tt, rel)) = self.slots.get(i) {
            if start == u32::MAX {
                return None;
            }
            if self.text.get(start as usize..end as usize) == Some(word) {
                return Some((tt, rel));
            }
            i = (i + 1) & mask;
        }
        None
    }
}

pub struct LazyKeywordGroup {
    pub start_rule: u8,
    pub len: u8,
    pub delims_ascii: u128,
    hits: AtomicU8,
    built: OnceLock<Option<KeywordGroup>>,
}

impl LazyKeywordGroup {
    pub fn new(start_rule: u8, len: u8, delims_ascii: u128) -> Self {
        Self {
            start_rule,
            len,
            delims_ascii,
            hits: AtomicU8::new(0),
            built: OnceLock::new(),
        }
    }

    #[inline(always)]
    pub fn get_or_promote(
        &self,
        rules: &[Rule],
        build: regex::BuildKeywordGroupFn,
    ) -> Option<&KeywordGroup> {
        if let Some(cached) = self.built.get() {
            return cached.as_ref();
        }
        let h = self.hits.load(Ordering::Relaxed);
        if h < KW_GROUP_PROMOTE_HITS {
            self.hits.store(h + 1, Ordering::Relaxed);
            return None;
        }
        self.build_cold(rules, build)
    }

    #[cold]
    #[inline(never)]
    fn build_cold(
        &self,
        rules: &[Rule],
        build: regex::BuildKeywordGroupFn,
    ) -> Option<&KeywordGroup> {
        let start = usize::from(self.start_rule);
        let end = start + usize::from(self.len);
        self.built
            .get_or_init(|| build(start, rules.get(start..end)?, self.delims_ascii))
            .as_ref()
    }
}

/// Conservative second-byte filter for an indexed rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecondFilter {
    /// Bitmask of ASCII second bytes that may match (`u128::MAX` = unrestricted).
    pub ascii: u128,
    /// True when a 1-byte input (no second byte) or non-ASCII second byte may match.
    pub allow_other: bool,
}

impl SecondFilter {
    /// Unrestricted filter accepting any second byte or end-of-line.
    pub const ANY: Self = Self {
        ascii: u128::MAX,
        allow_other: true,
    };

    /// Tests whether `second_byte` (the byte at `pos + 1`, if any) passes.
    #[inline(always)]
    pub fn allows(self, second_byte: Option<u8>) -> bool {
        if self.ascii == u128::MAX && self.allow_other {
            return true;
        }
        match second_byte {
            Some(b) if b < 128 => (self.ascii >> b) & 1 != 0,
            _ => self.allow_other,
        }
    }
}

/// Bit `i` of a mask is set when rule `i` can match before the character.
pub struct FirstCharIndex {
    pub ascii: [u64; 128],
    /// The mask for each character that is not ASCII.
    pub other: u64,
    /// Bitmask of ASCII bytes (`0..128`) that can start any rule not in `deferred_rules`.
    pub static_mask: u128,
    /// Rule indices resolved dynamically by `stop_mask_for` (plain `IncludeRules`
    /// and case-sensitive dynamic `StringDetect("%N")`).
    pub deferred_rules: u64,
    /// Bit `i` is set when rule `i` has `first_non_space == true`.
    pub first_non_space_mask: u64,
    /// Bit `i` is set when `second_filter[i]` is more restrictive than `SecondFilter::ANY`.
    pub second_filter_mask: u64,
    /// Bit `i` is set when rule `i` is a plain leaf rule (non-dynamic, no lookahead,
    /// no children, no context switch, no column/first_non_space constraint).
    pub plain_leaf_mask: u64,
    /// True when any rule (or child rule) in the context is `IncludeRules`.
    pub has_includes: bool,
    pub used_embedded_cross_masks: bool,
    /// Per-rule conservative second-byte filter (`len == rules.len()`).
    pub second_filter: Box<[SecondFilter]>,
    pub kw_groups: Box<[LazyKeywordGroup]>,
    /// For rule index `i < 64`, the index in `kw_groups` or `u8::MAX`.
    pub kw_group_of: [u8; 64],
    /// The index of the rules after the first [`INDEXED_RULES`].
    pub rest: Option<Box<FirstCharIndex>>,
}

/// The most rules of one [`FirstCharIndex`].
pub const INDEXED_RULES: usize = 64;

impl Clone for RuleIndex {
    fn clone(&self) -> Self {
        RuleIndex::default()
    }
}

impl PartialEq for RuleIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for RuleIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RuleIndex")
    }
}

pub struct LazyListCache {
    pub case_sensitive: OnceLock<Arc<WordSet>>,
    pub folded: OnceLock<Arc<WordSet>>,
}

impl LazyListCache {
    pub fn new() -> Self {
        Self {
            case_sensitive: OnceLock::new(),
            folded: OnceLock::new(),
        }
    }

    pub fn slot(&self, case_sensitive: bool) -> &OnceLock<Arc<WordSet>> {
        if case_sensitive {
            &self.case_sensitive
        } else {
            &self.folded
        }
    }
}

impl Default for LazyListCache {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
pub struct LazyContextStreams {
    pub text: &'static str,
    pub code: &'static str,
    pub chars: &'static str,
    pub targets: &'static str,
}

pub struct LazyContexts {
    pub names: Box<[&'static str]>,
    pub streams: Box<[LazyContextStreams]>,
    pub slots: Box<[OnceLock<Option<Box<Context>>>]>,
}

impl LazyContexts {
    #[inline]
    pub fn find(&self, name: &str) -> Option<usize> {
        let &first = self.names.first()?;
        if name.is_empty() || name == first {
            return Some(0);
        }
        self.names
            .get(1..)?
            .binary_search(&name)
            .ok()
            .map(|i| i + 1)
    }
}

impl Clone for LazyContexts {
    fn clone(&self) -> Self {
        Self {
            names: self.names.clone(),
            streams: self.streams.clone(),
            slots: (0..self.names.len()).map(|_| OnceLock::new()).collect(),
        }
    }
}

pub struct LazySyntax {
    pub delims: CharSet,
    pub list_names: Box<[&'static str]>,
    pub list_raws: Box<[&'static str]>,
    pub list_flags: Box<[u8]>,
    pub list_cache: Box<[LazyListCache]>,
    /// Shared per-syntax `(word_budget, resolved_bytes, read_bytes)` remaining
    /// across fallback keyword resolutions.
    pub list_budget: Mutex<(usize, usize, usize)>,
    pub contexts: Option<LazyContexts>,
}

impl LazySyntax {
    #[inline]
    pub fn find_list(&self, name: &str) -> Option<usize> {
        self.list_names.binary_search(&name).ok()
    }
}

impl Clone for LazySyntax {
    fn clone(&self) -> Self {
        let list_cache = (0..self.list_names.len())
            .map(|_| LazyListCache::new())
            .collect();
        let budget = self
            .list_budget
            .lock()
            .map(|guard| *guard)
            .unwrap_or((0, 0, 0));
        Self {
            delims: self.delims.clone(),
            list_names: self.list_names.clone(),
            list_raws: self.list_raws.clone(),
            list_flags: self.list_flags.clone(),
            list_cache,
            list_budget: Mutex::new(budget),
            contexts: self.contexts.clone(),
        }
    }
}

impl std::fmt::Debug for LazySyntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazySyntax")
            .field("lists", &self.list_names.len())
            .field(
                "contexts",
                &self.contexts.as_ref().map_or(0, |c| c.names.len()),
            )
            .finish()
    }
}
