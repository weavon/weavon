//! The data model of a KDE syntax definition, and the conversion from the
//! XML tree into that model. Ported from `Skylighting.Types` and
//! `Skylighting.Parser` of skylighting-core 0.15.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock};

use crate::regex;
use crate::token::TokenType;

/// The full name of a context: the syntax name and the context name.
pub type ContextName = (String, String);

/// How a keyword rule compares words.
#[derive(Debug, Clone, PartialEq)]
pub struct KeywordAttr {
    pub case_sensitive: bool,
    pub delims: CharSet,
}

/// A set of characters. A bitmap holds the ASCII characters, so the test
/// for a word delimiter at each character is one bit test.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CharSet {
    ascii: u128,
    other: BTreeSet<char>,
}

impl CharSet {
    /// Tests whether `c` is in the set.
    #[inline(always)]
    pub fn contains(&self, c: char) -> bool {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii >> b & 1 == 1,
            _ => self.other.contains(&c),
        }
    }

    pub fn insert(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii |= 1 << b,
            _ => {
                self.other.insert(c);
            }
        }
    }

    pub fn remove(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii &= !(1 << b),
            _ => {
                self.other.remove(&c);
            }
        }
    }

    /// Tests whether the set has a character that is not ASCII.
    pub fn has_non_ascii(&self) -> bool {
        !self.other.is_empty()
    }

    /// The bitmap of ASCII characters in the set.
    #[inline(always)]
    pub fn ascii_mask(&self) -> u128 {
        self.ascii
    }

    /// The bitmap of the set, for a set of ASCII characters only.
    pub fn ascii_only(&self) -> Option<u128> {
        self.other.is_empty().then_some(self.ascii)
    }

    /// The characters in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = char> + '_ {
        (0..128u8)
            .filter(|b| self.ascii >> b & 1 == 1)
            .map(char::from)
            .chain(self.other.iter().copied())
    }
}

impl Extend<char> for CharSet {
    fn extend<I: IntoIterator<Item = char>>(&mut self, chars: I) {
        for c in chars {
            self.insert(c);
        }
    }
}

impl FromIterator<char> for CharSet {
    fn from_iter<I: IntoIterator<Item = char>>(chars: I) -> Self {
        let mut set = CharSet::default();
        set.extend(chars);
        set
    }
}

/// A set of words, compared with or without case folding. A filter of the
/// word lengths and the first bytes rejects most other words before the
/// search in the set. The words are in one string, and an open-addressing
/// hash table holds their ranges: a test hashes the word once and compares
/// it with few words.
#[derive(Debug, Clone, PartialEq)]
pub struct WordSet {
    /// The words, one after another.
    text: Box<str>,
    /// The byte range of a word in `text`. When `hashed` is true, this is a
    /// power-of-two open-addressing table with [`EMPTY_SLOT`] for unused slots
    /// and a bounded probe length; otherwise it holds the sorted ranges for
    /// binary search.
    slots: Box<[(u32, u32)]>,
    /// True when `slots` is an open-addressing hash table; false when a long
    /// probe chain fell back to a sorted slice.
    hashed: bool,
    /// True when the words are stored case-folded and a test folds the
    /// word first.
    folded: bool,
    /// Bit `n` is set when a word has `n` bytes; bit 63 stands for 63 or
    /// more bytes.
    lengths: u64,
    /// Bit `b` is set when a word starts with the ASCII byte `b`; bit 127
    /// also stands for each byte that is not ASCII.
    firsts: u128,
}

/// The value of an empty slot of [`WordSet::slots`].
const EMPTY_SLOT: (u32, u32) = (u32::MAX, u32::MAX);

/// The longest ASCII word that [`WordSet::contains`] folds without an
/// allocation.
const STACK_WORD: usize = 64;

/// The hash of a word for [`WordSet`]: a multiplication for each 8 bytes.
fn word_hash(word: &[u8]) -> u64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h = word.len() as u64;
    let (chunks, rest) = word.as_chunks::<8>();
    for chunk in chunks {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*chunk)).wrapping_mul(K);
    }
    if !rest.is_empty() {
        let mut buf = [0u8; 8];
        if let Some(head) = buf.get_mut(..rest.len()) {
            head.copy_from_slice(rest);
        }
        h = (h.rotate_left(5) ^ u64::from_le_bytes(buf)).wrapping_mul(K);
    }
    h ^ h >> 32
}

/// Maximum probe length allowed in [`WordSet::slots`] before falling back to
/// sorted binary search so adversarial keyword collisions stay O(n) to build
/// and O(log n) to query.
const MAX_WORD_PROBES: usize = 16;

impl WordSet {
    /// A set that compares words as they are. `words` can have any order and
    /// can hold a word more than once.
    pub fn case_sensitive<S: AsRef<str>>(words: &[S]) -> WordSet {
        WordSet::unlimited(words, false)
    }

    /// A set of case-folded words that compares words after
    /// [`fold_case`].
    pub fn case_insensitive<S: AsRef<str>>(words: &[S]) -> WordSet {
        WordSet::unlimited(words, true)
    }

    fn unlimited<S: AsRef<str>>(words: &[S], folded: bool) -> WordSet {
        let (mut word_budget, mut byte_budget) = (usize::MAX, usize::MAX);
        WordSet::within_budget(words, folded, &mut word_budget, &mut byte_budget)
    }

    /// A set of the first words that fit in the budgets. Each different word
    /// costs one of `word_budget` and its length of `byte_budget`. When a word
    /// does not fit, the set is complete and `byte_budget` becomes 0. With
    /// `folded`, [`WordSet::contains`] folds its word, and `words` must have the
    /// result of [`fold_case`].
    pub fn within_budget<S: AsRef<str>>(
        words: &[S],
        folded: bool,
        word_budget: &mut usize,
        byte_budget: &mut usize,
    ) -> WordSet {
        let bytes: usize = words.iter().map(|w| w.as_ref().len()).sum();
        let mut text = String::with_capacity(bytes.min(*byte_budget));
        let (mut slots, mut ranges) = (Vec::new(), Vec::new());
        let (mut lengths, mut firsts) = (0, 0);
        let mut push = |text: &mut String, len: usize, word: &str| {
            if len == *word_budget || word.len() > *byte_budget - text.len() {
                return None;
            }
            let range = push_word(text, word)?;
            lengths |= length_bit(word);
            firsts |= first_bit(word);
            Some(range)
        };
        // The words that get no slot, because their probe is too long. `HashSet`
        // has a different hash, so these words do not share a slot there.
        let mut without_slot = HashSet::new();
        let mut full = false;
        let mut size = table_size(words.len().min(*word_budget));
        while without_slot.is_empty() && slots.len() != size {
            text.clear();
            ranges.clear();
            slots = vec![EMPTY_SLOT; size];
            for word in words.iter().map(AsRef::as_ref) {
                let slot = find_slot(&text, &mut slots, word);
                let is_new = match &slot {
                    Some(slot) => **slot == EMPTY_SLOT,
                    None => without_slot.insert(word),
                };
                if !is_new {
                    continue;
                }
                let Some(range) = push(&mut text, ranges.len(), word) else {
                    full = true;
                    break;
                };
                ranges.push(range);
                if let Some(slot) = slot {
                    *slot = range;
                }
            }
            size = table_size(ranges.len());
        }
        let len = ranges.len();
        let hashed = without_slot.is_empty();
        if !hashed {
            slots = ranges;
            weavon_ast::SortCold::sort_cold_by(slots.as_mut_slice(), |a, b| {
                word_at(&text, *a).cmp(&word_at(&text, *b))
            });
        }
        *word_budget -= len;
        *byte_budget = if full { 0 } else { *byte_budget - text.len() };
        WordSet {
            text: text.into_boxed_str(),
            slots: slots.into_boxed_slice(),
            hashed,
            folded,
            lengths,
            firsts,
        }
    }

    /// The number of words.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        if self.hashed {
            self.slots
                .iter()
                .filter(|slot| **slot != EMPTY_SLOT)
                .count()
        } else {
            self.slots.len()
        }
    }

    /// Tests whether the set holds `word`, as it is.
    pub fn holds(&self, word: &str) -> bool {
        if !self.hashed {
            return self
                .slots
                .binary_search_by(|&(start, end)| {
                    self.text
                        .get(start as usize..end as usize)
                        .unwrap_or("")
                        .cmp(word)
                })
                .is_ok();
        }
        let mask = self.slots.len() - 1;
        let mut i = word_hash(word.as_bytes()) as usize & mask;
        // At least one slot is empty, so the search ends within MAX_WORD_PROBES.
        while let Some(&(start, end)) = self.slots.get(i) {
            if (start, end) == EMPTY_SLOT {
                return false;
            }
            if self.text.get(start as usize..end as usize) == Some(word) {
                return true;
            }
            i = (i + 1) & mask;
        }
        false
    }

    /// Tests whether `word` is in the set.
    pub fn contains(&self, word: &str) -> bool {
        if !self.folded {
            return self.may_contain(word) && self.holds(word);
        }
        if word.is_ascii() && word.len() <= STACK_WORD {
            // `fold_case` of ASCII text is its ASCII lower case.
            let mut buf = [0u8; STACK_WORD];
            let Some(lower) = buf.get_mut(..word.len()) else {
                return false;
            };
            lower.copy_from_slice(word.as_bytes());
            lower.make_ascii_lowercase();
            return std::str::from_utf8(lower)
                .is_ok_and(|lower| self.may_contain(lower) && self.holds(lower));
        }
        let folded = fold_case(word);
        self.may_contain(&folded) && self.holds(&folded)
    }

    /// True when the set is case-insensitive.
    #[inline]
    pub fn is_folded(&self) -> bool {
        self.folded
    }

    /// Iterates over all words stored in this set.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.slots
            .iter()
            .filter(|slot| **slot != EMPTY_SLOT)
            .filter_map(|&(start, end)| self.text.get(start as usize..end as usize))
    }

    /// 128-bit mask of ASCII bytes that a word in the set can start with.
    #[inline(always)]
    pub fn first_ascii_mask(&self) -> u128 {
        if self.folded {
            let lower_letters = (self.firsts >> b'a') & 0x03ff_ffff;
            self.firsts | (lower_letters << b'A')
        } else {
            self.firsts
        }
    }

    /// False when no word of the set has the length or the first byte of
    /// `word`.
    #[inline(always)]
    fn may_contain(&self, word: &str) -> bool {
        self.lengths & length_bit(word) != 0 && self.firsts & first_bit(word) != 0
    }
}

/// The size of the hash table for `len` words. At most half of its slots have a
/// word.
fn table_size(len: usize) -> usize {
    (len * 2).next_power_of_two()
}

fn word_at(text: &str, (start, end): (u32, u32)) -> Option<&str> {
    text.get(start as usize..end as usize)
}

/// The slot that has `word`, or the empty slot for it. `None` when the first
/// [`MAX_WORD_PROBES`] slots have other words.
#[inline(always)]
fn find_slot<'s>(
    text: &str,
    slots: &'s mut [(u32, u32)],
    word: &str,
) -> Option<&'s mut (u32, u32)> {
    let mask = slots.len() - 1;
    let mut at = word_hash(word.as_bytes()) as usize & mask;
    for _ in 0..MAX_WORD_PROBES {
        let slot = *slots.get(at)?;
        if slot == EMPTY_SLOT || word_at(text, slot) == Some(word) {
            return slots.get_mut(at);
        }
        at = (at + 1) & mask;
    }
    None
}

/// Adds `word` to `text`. `None` when its end does not fit in a range.
fn push_word(text: &mut String, word: &str) -> Option<(u32, u32)> {
    let start = u32::try_from(text.len()).ok()?;
    let end = u32::try_from(text.len() + word.len()).ok()?;
    text.push_str(word);
    Some((start, end))
}

fn length_bit(word: &str) -> u64 {
    1 << word.len().min(63)
}

/// The bit of the first byte of `word`; bit 0 for the empty word.
fn first_bit(word: &str) -> u128 {
    1 << word.bytes().next().map_or(0, |b| b.min(127))
}

/// Unicode case folding, as `Data.CaseInsensitive.foldCase` does it for text.
pub fn fold_case(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ß' => out.push_str("ss"),
            'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// The keyword list of a keyword rule: a list name before resolution, a
/// word set after it.
#[derive(Debug, Clone, PartialEq)]
pub enum KeywordList {
    Unresolved(String),
    /// Rules that name the same list share one set.
    Resolved(Arc<WordSet>),
}

/// The regular expression of a `RegExpr` rule. It compiles on first use:
/// most rules of a definition never run for a given text.
#[derive(Debug, Clone)]
pub struct Re {
    pub source: String,
    pub case_sensitive: bool,
    minimal: bool,
    compiled: OnceLock<Result<Arc<regex::Compiled>, String>>,
}

impl Re {
    pub fn new(source: String, case_sensitive: bool, minimal: bool) -> Re {
        Re {
            source,
            case_sensitive,
            minimal,
            compiled: OnceLock::new(),
        }
    }

    /// The compiled pattern, or the compile error, initialized via `compile`.
    #[inline]
    pub fn compiled_with(
        &self,
        compile: fn(&str, bool, bool) -> Result<regex::Compiled, String>,
    ) -> &Result<Arc<regex::Compiled>, String> {
        self.compiled
            .get_or_init(|| compile(&self.source, self.case_sensitive, self.minimal).map(Arc::new))
    }

    /// Returns the already-compiled pattern if initialized and valid.
    #[inline(always)]
    pub fn compiled_get(&self) -> Option<&regex::Compiled> {
        self.compiled.get()?.as_ref().ok().map(Arc::as_ref)
    }

    /// Returns whether this pattern uses minimal (lazy) matching.
    #[inline]
    pub fn minimal(&self) -> bool {
        self.minimal
    }
}

/// The compiled pattern follows from the other fields.
impl PartialEq for Re {
    fn eq(&self, other: &Re) -> bool {
        self.source == other.source
            && self.case_sensitive == other.case_sensitive
            && self.minimal == other.minimal
    }
}

/// The matcher of a rule: one element type of a context.
#[derive(Debug, Clone, PartialEq)]
pub enum Matcher {
    DetectChar(char),
    Detect2Chars(char, char),
    AnyChar(CharSet),
    RangeDetect(char, char),
    StringDetect(String),
    WordDetect(String),
    RegExpr(Box<Re>),
    Keyword(KeywordAttr, KeywordList),
    Int,
    Float,
    HlCOct,
    HlCHex,
    HlCStringChar,
    HlCChar,
    LineContinue(char),
    IncludeRules(ContextName),
    DetectSpaces,
    DetectIdentifier,
}

/// A context switch: a pop or a push.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextSwitch {
    Pop,
    Push(ContextName),
}

/// One rule of a context.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub matcher: Matcher,
    pub attribute: TokenType,
    pub include_attribute: bool,
    pub word_delimiters: CharSet,
    pub dynamic: bool,
    pub case_sensitive: bool,
    pub children: Vec<Rule>,
    pub lookahead: bool,
    pub first_non_space: bool,
    pub column: Option<usize>,
    pub context_switch: Vec<ContextSwitch>,
}

/// A context of a syntax definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Context {
    pub name: String,
    pub syntax: String,
    pub rules: Vec<Rule>,
    pub attribute: TokenType,
    pub line_empty_context: Vec<ContextSwitch>,
    pub line_end_context: Vec<ContextSwitch>,
    pub fallthrough: bool,
    pub fallthrough_context: Vec<ContextSwitch>,
    pub dynamic: bool,
    /// The rules that can match before each character; the tokenizer
    /// makes it on first use.
    pub index: RuleIndex,
}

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

const EMPTY_KW_SLOT: (u32, u32, TokenType, u8) = (u32::MAX, u32::MAX, TokenType::Normal, 0);

impl KeywordGroup {
    pub fn build(start_rule: usize, rules: &[Rule], delims_ascii: u128) -> Option<KeywordGroup> {
        let mut word_count = 0usize;
        let mut text_bytes = 0usize;
        for rule in rules {
            let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rule.matcher else {
                return None;
            };
            for w in words.words() {
                word_count += 1;
                text_bytes += w.len();
            }
        }
        if word_count == 0 {
            return None;
        }
        let cap = (word_count * 2).next_power_of_two().max(4);
        let mask = cap - 1;
        let mut slots = vec![EMPTY_KW_SLOT; cap];
        let mut text = String::with_capacity(text_bytes);
        let mut lengths = 0u64;
        let mut firsts = 0u128;
        for (rel, rule) in rules.iter().enumerate() {
            let Matcher::Keyword(_, KeywordList::Resolved(words)) = &rule.matcher else {
                return None;
            };
            let tt = rule.attribute;
            let rel_u8 = u8::try_from(rel).ok()?;
            for w in words.words() {
                if w.is_empty() {
                    continue;
                }
                let mut i = word_hash(w.as_bytes()) as usize & mask;
                let mut probes = 0usize;
                let mut duplicate = false;
                while slots[i].0 != u32::MAX {
                    let (s, e, _, _) = slots[i];
                    if text.get(s as usize..e as usize) == Some(w) {
                        duplicate = true;
                        break;
                    }
                    probes += 1;
                    if probes >= MAX_WORD_PROBES {
                        return None;
                    }
                    i = (i + 1) & mask;
                }
                if duplicate {
                    continue;
                }
                let start = u32::try_from(text.len()).ok()?;
                let end = u32::try_from(text.len() + w.len()).ok()?;
                text.push_str(w);
                lengths |= length_bit(w);
                firsts |= first_bit(w);
                slots[i] = (start, end, tt, rel_u8);
            }
        }
        Some(KeywordGroup {
            start_rule: u8::try_from(start_rule).ok()?,
            len: u8::try_from(rules.len()).ok()?,
            delims_ascii,
            lengths,
            firsts,
            text: text.into_boxed_str(),
            slots: slots.into_boxed_slice(),
        })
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
    /// Per-rule conservative second-byte filter (`len == rules.len()`).
    pub second_filter: Box<[SecondFilter]>,
    /// Merged lookup tables for consecutive plain keyword rules.
    pub kw_groups: Box<[KeywordGroup]>,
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

/// An item of a keyword list.
#[derive(Debug, Clone, PartialEq)]
pub enum ListItem {
    Item(String),
    /// A list of a different syntax: the syntax name and the list name.
    IncludeList(String, String),
}

/// A complete syntax definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Syntax {
    pub name: String,
    pub filename: String,
    pub short_name: String,
    pub lists: BTreeMap<String, Vec<ListItem>>,
    pub contexts: NameMap<Context>,
    pub author: String,
    pub version: String,
    pub license: String,
    pub extensions: Vec<String>,
    pub starting_context: String,
}

impl Syntax {
    /// The full name of the syntax, for example `Haskell`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The short name that comes from the file name, for example `Haskell`
    /// for `haskell.xml`.
    pub fn short_name(&self) -> &str {
        &self.short_name
    }

    /// The file name patterns of the syntax, for example `*.hs`.
    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }

    /// The value of the `license` attribute.
    pub fn license(&self) -> &str {
        &self.license
    }

    pub fn context(&self, name: &str) -> Option<&Context> {
        self.contexts.get(name)
    }
}

/// A hash map by context name. The tokenizer looks up the targets of
/// context switches and includes by name.
pub type NameMap<V> = HashMap<String, V, BuildHasherDefault<NameHasher>>;

/// FNV-1a with a final mix: faster than SipHash for short names. The names
/// come from the syntax definitions, not from the highlighted text.
pub struct NameHasher(u64);

impl Default for NameHasher {
    fn default() -> Self {
        NameHasher(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for NameHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        let h = self.0 ^ self.0 >> 32;
        h.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ h >> 29
    }
}

/// The delimiters of a word when the definition does not change them.
pub fn standard_delims() -> CharSet {
    " \n\t.():!+,-<=>%&*/;?[]^{|}~\\".chars().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_set_holds_words_that_share_one_slot() {
        // The set has 21 words, so it has 64 slots.
        let mut words: Vec<String> = (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| word_hash(word.as_bytes()) & 63 == 0)
            .take(20)
            .collect();
        words.push(words[0].clone());
        let set = WordSet::case_sensitive(&words);
        assert_eq!(set.len(), 20);
        assert!(words.iter().all(|word| set.contains(word)));
        assert!(!set.contains("w") && !set.contains("x0"));
    }

    #[test]
    fn a_word_set_of_one_repeated_word_has_a_small_table() {
        let set = WordSet::case_sensitive(&vec!["a"; 1_000_000]);
        assert_eq!(set.len(), 1);
        assert!(set.contains("a") && !set.contains("b"));
        assert!(set.slots.len() <= 4, "{} slots", set.slots.len());
    }

    #[test]
    fn a_sorted_word_set_holds_the_words_after_the_first_long_probe() {
        let mut words: Vec<String> = (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| word_hash(word.as_bytes()) & 127 == 0)
            .take(MAX_WORD_PROBES + 1)
            .collect();
        words.extend(["zebra-crossing", "w", "zebra-crossing"].map(str::to_owned));
        let set = WordSet::case_sensitive(&words);
        assert!(!set.hashed);
        assert_eq!(set.len(), words.len() - 1);
        assert!(words.iter().all(|word| set.contains(word)));
        assert!(!set.contains("zebra"));
    }

    #[test]
    fn a_word_set_with_repeated_words_has_a_table_of_its_own_size() {
        let mut words: Vec<String> = (0..65).map(|i| format!("w{i}")).collect();
        words.resize(256, "w0".to_owned());
        let set = WordSet::case_sensitive(&words);
        assert_eq!(set.len(), 65);
        assert!(words.iter().all(|word| set.contains(word)));
        assert!(set.slots.len() <= 4 * 65, "{} slots", set.slots.len());
    }

    fn long_probe_words(mut has_slot: impl FnMut(u64) -> bool) -> Vec<String> {
        (0..)
            .map(|i| format!("w{i}"))
            .filter(|word| has_slot(word_hash(word.as_bytes())))
            .take(MAX_WORD_PROBES + 1)
            .collect()
    }

    /// The words of the test need a first table of 2,048 slots and then a table of
    /// 64 slots. The long probe is in the first table, and then in the second one.
    #[test]
    fn a_sorted_word_set_holds_the_first_words_that_fit() {
        let mut used = BTreeSet::new();
        for (table, first) in [
            (1, long_probe_words(|hash| hash & 2047 == 0)),
            (
                2,
                long_probe_words(|hash| hash & 63 == 0 && used.insert(hash & 2047)),
            ),
        ] {
            let mut words = first.clone();
            words.resize(1_000, first[0].clone());
            words.extend(["b".repeat(100), "0".to_owned()]);
            let mut byte_budget = first.concat().len() + 50;
            let mut word_budget = 1_000;
            let set = WordSet::within_budget(&words, false, &mut word_budget, &mut byte_budget);
            assert!(!set.hashed);
            assert_eq!(set.words().count(), first.len(), "table {table}");
            assert!(first.iter().all(|word| set.contains(word)), "table {table}");
            assert!(!set.contains("0"));
            assert_eq!((word_budget, byte_budget), (1_000 - first.len(), 0));
        }
    }
}
