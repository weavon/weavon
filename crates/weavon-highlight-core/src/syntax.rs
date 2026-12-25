//! The data model of a KDE syntax definition, and the conversion from the
//! XML tree into that model. Ported from `Skylighting.Types` and
//! `Skylighting.Parser` of skylighting-core 0.15.

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};

use crate::regex;
use crate::token::TokenType;

mod index;
pub use index::*;

/// The full name of a context: the syntax name and the context name.
pub type ContextName = (String, String);

/// How a keyword rule compares words.
#[derive(Debug, Clone, PartialEq)]
pub struct KeywordAttr {
    pub case_sensitive: bool,
    pub delims: CharSet,
}

const SMALL_NON_ASCII: usize = 64;

#[derive(Debug, Clone)]
enum NonAscii {
    Small(Vec<char>),
    Bits(NonAsciiBits),
}

impl NonAscii {
    fn contains(&self, c: char) -> bool {
        match self {
            Self::Small(chars) => chars.binary_search(&c).is_ok(),
            Self::Bits(bits) => bits.contains(c),
        }
    }
}

#[derive(Debug, Clone)]
struct NonAsciiBits {
    pages: Vec<(u16, Box<[u64; 16]>)>,
    len: usize,
}

impl NonAsciiBits {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            len: 0,
        }
    }

    fn contains(&self, c: char) -> bool {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        self.pages
            .binary_search_by_key(&page, |&(p, _)| p)
            .ok()
            .is_some_and(|idx| (self.pages[idx].1[bit >> 6] >> (bit & 63)) & 1 != 0)
    }

    fn insert(&mut self, c: char) {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        let words = match self.pages.binary_search_by_key(&page, |&(p, _)| p) {
            Ok(idx) => &mut self.pages[idx].1,
            Err(idx) => {
                self.pages.insert(idx, (page, Box::new([0u64; 16])));
                &mut self.pages[idx].1
            }
        };
        let mask = 1u64 << (bit & 63);
        if (words[bit >> 6] & mask) == 0 {
            words[bit >> 6] |= mask;
            self.len += 1;
        }
    }

    fn remove(&mut self, c: char) -> bool {
        let code = c as usize;
        let page = (code >> 10) as u16;
        let bit = code & 1023;
        if let Ok(idx) = self.pages.binary_search_by_key(&page, |&(p, _)| p) {
            let words = &mut self.pages[idx].1;
            let mask = 1u64 << (bit & 63);
            if (words[bit >> 6] & mask) != 0 {
                words[bit >> 6] &= !mask;
                self.len -= 1;
                if words.iter().all(|&w| w == 0) {
                    self.pages.remove(idx);
                }
            }
        }
        self.len == 0
    }
}

enum NonAsciiIter<'a> {
    Empty,
    Small(std::slice::Iter<'a, char>),
    Bits {
        pages: &'a [(u16, Box<[u64; 16]>)],
        idx: usize,
        word: usize,
        bits: u64,
    },
}

impl Iterator for NonAsciiIter<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::Empty => None,
            Self::Small(it) => it.next().copied(),
            Self::Bits {
                pages,
                idx,
                word,
                bits,
            } => loop {
                if *bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    *bits &= *bits - 1;
                    let code = (usize::from(pages[*idx].0) << 10) | ((*word - 1) << 6) | tz;
                    if let Some(c) = char::from_u32(code as u32) {
                        return Some(c);
                    }
                    continue;
                }
                while *idx < pages.len() {
                    let words = &pages[*idx].1;
                    while *word < 16 {
                        let w = words[*word];
                        *word += 1;
                        if w != 0 {
                            *bits = w;
                            break;
                        }
                    }
                    if *bits != 0 {
                        break;
                    }
                    *idx += 1;
                    *word = 0;
                }
                if *bits == 0 {
                    return None;
                }
            },
        }
    }
}

/// A set of characters. A bitmap holds the ASCII characters, so the test
/// for a word delimiter at each character is one bit test.
#[derive(Debug, Clone, Default)]
pub struct CharSet {
    ascii: u128,
    other: Option<Arc<NonAscii>>,
}

impl Eq for CharSet {}

impl PartialEq for CharSet {
    fn eq(&self, other: &Self) -> bool {
        self.ascii == other.ascii
            && match (&self.other, &other.other) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    Arc::ptr_eq(a, b) || self.non_ascii_iter().eq(other.non_ascii_iter())
                }
                _ => false,
            }
    }
}

impl CharSet {
    /// Tests whether `c` is in the set.
    #[inline(always)]
    pub fn contains(&self, c: char) -> bool {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii >> b & 1 == 1,
            _ => self.contains_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn contains_non_ascii(&self, c: char) -> bool {
        self.other.as_deref().is_some_and(|other| other.contains(c))
    }

    pub fn insert(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii |= 1 << b,
            _ => self.insert_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn insert_non_ascii(&mut self, c: char) {
        match self.other.as_mut() {
            None => {
                self.other = Some(Arc::new(NonAscii::Small(vec![c])));
            }
            Some(arc) => {
                if arc.contains(c) {
                    return;
                }
                let other = Arc::make_mut(arc);
                match other {
                    NonAscii::Small(chars) => {
                        if let Err(pos) = chars.binary_search(&c) {
                            if chars.len() < SMALL_NON_ASCII {
                                chars.insert(pos, c);
                            } else {
                                let mut bits = NonAsciiBits::new();
                                for &existing in chars.iter() {
                                    bits.insert(existing);
                                }
                                bits.insert(c);
                                *other = NonAscii::Bits(bits);
                            }
                        }
                    }
                    NonAscii::Bits(bits) => bits.insert(c),
                }
            }
        }
    }

    pub fn remove(&mut self, c: char) {
        match u8::try_from(c) {
            Ok(b) if b < 128 => self.ascii &= !(1 << b),
            _ => self.remove_non_ascii(c),
        }
    }

    #[cold]
    #[inline(never)]
    fn remove_non_ascii(&mut self, c: char) {
        let Some(arc) = self.other.as_mut() else {
            return;
        };
        if !arc.contains(c) {
            return;
        }
        let empty = match Arc::make_mut(arc) {
            NonAscii::Small(chars) => {
                if let Ok(pos) = chars.binary_search(&c) {
                    chars.remove(pos);
                }
                chars.is_empty()
            }
            NonAscii::Bits(bits) => bits.remove(c),
        };
        if empty {
            self.other = None;
        }
    }

    /// Tests whether the set has a character that is not ASCII.
    pub fn has_non_ascii(&self) -> bool {
        self.other.is_some()
    }

    /// The bitmap of ASCII characters in the set.
    #[inline(always)]
    pub fn ascii_mask(&self) -> u128 {
        self.ascii
    }

    /// The bitmap of the set, for a set of ASCII characters only.
    pub fn ascii_only(&self) -> Option<u128> {
        self.other.is_none().then_some(self.ascii)
    }

    fn non_ascii_iter(&self) -> NonAsciiIter<'_> {
        match self.other.as_deref() {
            None => NonAsciiIter::Empty,
            Some(NonAscii::Small(chars)) => NonAsciiIter::Small(chars.iter()),
            Some(NonAscii::Bits(bits)) => NonAsciiIter::Bits {
                pages: &bits.pages,
                idx: 0,
                word: 0,
                bits: 0,
            },
        }
    }

    /// The characters in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = char> + '_ {
        (0..128u8)
            .filter(|b| self.ascii >> b & 1 == 1)
            .map(char::from)
            .chain(self.non_ascii_iter())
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

const PACKED_PROMOTE_HITS: u8 = 32;

pub const KW_GROUP_PROMOTE_HITS: u8 = 48;

pub const LIST_FLAG_SORTED: u8 = 1;

pub const LIST_FLAG_ASCII_LOWER: u8 = 2;

#[derive(Debug, Clone)]
pub struct OwnedWordSet {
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

pub type PromotePackedFn = fn(&'static str, bool) -> OwnedWordSet;

#[derive(Debug)]
pub struct PackedWordSet {
    raw: &'static str,
    folded: bool,
    firsts: u128,
    hits: AtomicU8,
    promote: PromotePackedFn,
    promoted: OnceLock<OwnedWordSet>,
}

impl Clone for PackedWordSet {
    fn clone(&self) -> Self {
        Self {
            raw: self.raw,
            folded: self.folded,
            firsts: self.firsts,
            hits: AtomicU8::new(0),
            promote: self.promote,
            promoted: OnceLock::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum WordSet {
    Owned(OwnedWordSet),
    Packed(PackedWordSet),
}

impl PartialEq for WordSet {
    fn eq(&self, other: &Self) -> bool {
        if self.is_folded() != other.is_folded() {
            return false;
        }
        if let (Self::Packed(a), Self::Packed(b)) = (self, other)
            && a.raw == b.raw
        {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        let mut equal = true;
        self.for_each_word(|word| {
            if !other.holds(word) {
                equal = false;
            }
        });
        equal
    }
}

pub const EMPTY_SLOT: (u32, u32) = (u32::MAX, u32::MAX);

/// The longest ASCII word that [`WordSet::contains`] folds without an
/// allocation.
const STACK_WORD: usize = 64;

/// The hash of a word for [`WordSet`]: a multiplication for each 8 bytes.
pub fn word_hash(word: &[u8]) -> u64 {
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

pub const MAX_WORD_PROBES: usize = 16;

const PACKED_RESTART: u8 = 1;
const MAX_PACKED_MARK: u8 = 30;

#[inline(never)]
fn packed_firsts(raw: &[u8]) -> u128 {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    let mut firsts = 0u128;
    let mut i = 0usize;
    while i + 8 <= raw.len() {
        let word = u64::from_le_bytes([
            raw[i],
            raw[i + 1],
            raw[i + 2],
            raw[i + 3],
            raw[i + 4],
            raw[i + 5],
            raw[i + 6],
            raw[i + 7],
        ]);
        let x = word ^ ONES;
        let mut hits = x.wrapping_sub(ONES) & !x & HIGHS;
        while hits != 0 {
            let off = (hits.trailing_zeros() / 8) as usize;
            let at = i + off;
            if raw[at] == PACKED_RESTART {
                let b = match raw.get(at + 1) {
                    Some(&b) if b >= b' ' => b.min(127),
                    _ => 0,
                };
                firsts |= 1u128 << b;
            }
            hits &= hits - 1;
        }
        i += 8;
    }
    while i < raw.len() {
        if raw[i] == PACKED_RESTART {
            let b = match raw.get(i + 1) {
                Some(&b) if b >= b' ' => b.min(127),
                _ => 0,
            };
            firsts |= 1u128 << b;
        }
        i += 1;
    }
    firsts
}

#[inline(always)]
fn cmp_prefixed(prefix: &[u8], suffix: &[u8], target: &[u8]) -> std::cmp::Ordering {
    let p = prefix.len();
    let common = p.min(target.len());
    match prefix[..common].cmp(&target[..common]) {
        std::cmp::Ordering::Equal => {
            if target.len() < p {
                std::cmp::Ordering::Greater
            } else {
                suffix.cmp(&target[p..])
            }
        }
        ord => ord,
    }
}

#[inline(never)]
fn packed_contains(raw: &[u8], target: &[u8]) -> bool {
    if raw.first() != Some(&PACKED_RESTART) {
        return false;
    }
    let mut lo = 0usize;
    let mut hi = raw.len();
    while hi - lo > 64 {
        let mid = lo + (hi - lo) / 2;
        let restart = match raw[mid..hi].iter().position(|&b| b == PACKED_RESTART) {
            Some(off) => mid + off,
            None => match raw[lo + 1..mid].iter().rposition(|&b| b == PACKED_RESTART) {
                Some(off) => lo + 1 + off,
                None => break,
            },
        };
        let word_start = restart + 1;
        let word_end = word_start
            + raw[word_start..]
                .iter()
                .position(|&b| b < b' ')
                .unwrap_or(raw.len() - word_start);
        match raw[word_start..word_end].cmp(target) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => lo = restart,
            std::cmp::Ordering::Greater => hi = restart,
        }
    }
    let mut prefix = [0u8; 29];
    let mut prefix_len = 0usize;
    let mut pos = lo;
    while pos < hi {
        let mark = raw[pos];
        if !(PACKED_RESTART..=MAX_PACKED_MARK).contains(&mark) {
            return false;
        }
        let shared = usize::from(mark - PACKED_RESTART);
        if shared > prefix_len {
            return false;
        }
        pos += 1;
        let end = pos
            + raw[pos..hi]
                .iter()
                .position(|&b| b < b' ')
                .unwrap_or(hi - pos);
        let suffix = &raw[pos..end];
        pos = end;
        match cmp_prefixed(&prefix[..shared], suffix, target) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Greater => return false,
            std::cmp::Ordering::Less => {}
        }
        let keep = (prefix.len() - shared).min(suffix.len());
        prefix[shared..shared + keep].copy_from_slice(&suffix[..keep]);
        prefix_len = shared + keep;
    }
    false
}

pub fn for_each_packed_word(raw: &str, mut f: impl FnMut(&str)) {
    let bytes = raw.as_bytes();
    let mut buf = String::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let mark = bytes[pos];
        if !(PACKED_RESTART..=MAX_PACKED_MARK).contains(&mark) {
            break;
        }
        let shared = usize::from(mark - PACKED_RESTART);
        if shared > buf.len() || !buf.is_char_boundary(shared) {
            break;
        }
        pos += 1;
        let end = pos
            + bytes[pos..]
                .iter()
                .position(|&b| b < b' ')
                .unwrap_or(bytes.len() - pos);
        buf.truncate(shared);
        if let Some(suffix) = raw.get(pos..end) {
            buf.push_str(suffix);
        }
        pos = end;
        f(&buf);
    }
}

impl OwnedWordSet {
    pub fn from_parts(
        text: Box<str>,
        slots: Box<[(u32, u32)]>,
        hashed: bool,
        folded: bool,
        lengths: u64,
        firsts: u128,
    ) -> OwnedWordSet {
        OwnedWordSet {
            text,
            slots,
            hashed,
            folded,
            lengths,
            firsts,
        }
    }

    pub fn is_hashed(&self) -> bool {
        self.hashed
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    fn len(&self) -> usize {
        if self.hashed {
            self.slots
                .iter()
                .filter(|slot| **slot != EMPTY_SLOT)
                .count()
        } else {
            self.slots.len()
        }
    }

    fn holds(&self, word: &str) -> bool {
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

    #[inline(always)]
    fn may_contain(&self, word: &str) -> bool {
        self.lengths & length_bit(word) != 0 && self.firsts & first_bit(word) != 0
    }
}

impl PackedWordSet {
    pub fn new(raw: &'static str, folded: bool, promote: PromotePackedFn) -> Self {
        Self {
            raw,
            folded,
            firsts: packed_firsts(raw.as_bytes()),
            hits: AtomicU8::new(0),
            promote,
            promoted: OnceLock::new(),
        }
    }

    fn len(&self) -> usize {
        self.raw
            .bytes()
            .filter(|&b| (PACKED_RESTART..=MAX_PACKED_MARK).contains(&b))
            .count()
    }

    fn holds(&self, word: &str) -> bool {
        if (self.firsts & first_bit(word)) == 0 {
            return false;
        }
        if let Some(owned) = self.promoted.get() {
            return owned.may_contain(word) && owned.holds(word);
        }
        let h = self.hits.load(Ordering::Relaxed);
        if h >= PACKED_PROMOTE_HITS {
            let owned = self
                .promoted
                .get_or_init(|| (self.promote)(self.raw, self.folded));
            return owned.may_contain(word) && owned.holds(word);
        }
        self.hits.store(h + 1, Ordering::Relaxed);
        packed_contains(self.raw.as_bytes(), word.as_bytes())
    }
}

impl WordSet {
    pub fn from_packed(raw: &'static str, folded: bool, promote: PromotePackedFn) -> WordSet {
        WordSet::Packed(PackedWordSet::new(raw, folded, promote))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Owned(s) => s.len(),
            Self::Packed(s) => s.len(),
        }
    }

    pub fn holds(&self, word: &str) -> bool {
        match self {
            Self::Owned(s) => s.holds(word),
            Self::Packed(s) => s.holds(word),
        }
    }

    #[inline(always)]
    fn contains_folded_exact(&self, word: &str) -> bool {
        match self {
            Self::Owned(s) => s.may_contain(word) && s.holds(word),
            Self::Packed(s) => s.holds(word),
        }
    }

    /// Tests whether `word` is in the set.
    pub fn contains(&self, word: &str) -> bool {
        if !self.is_folded() {
            return self.contains_folded_exact(word);
        }
        if word.is_ascii() && word.len() <= STACK_WORD {
            // `fold_case` of ASCII text is its ASCII lower case.
            let mut buf = [0u8; STACK_WORD];
            let Some(lower) = buf.get_mut(..word.len()) else {
                return false;
            };
            lower.copy_from_slice(word.as_bytes());
            lower.make_ascii_lowercase();
            return std::str::from_utf8(lower).is_ok_and(|lower| self.contains_folded_exact(lower));
        }
        let folded = fold_case(word);
        self.contains_folded_exact(&folded)
    }

    /// True when the set is case-insensitive.
    #[inline]
    pub fn is_folded(&self) -> bool {
        match self {
            Self::Owned(s) => s.folded,
            Self::Packed(s) => s.folded,
        }
    }

    pub fn for_each_word(&self, mut f: impl FnMut(&str)) {
        match self {
            Self::Owned(s) => {
                for &(start, end) in &s.slots {
                    if (start, end) != EMPTY_SLOT
                        && let Some(word) = s.text.get(start as usize..end as usize)
                    {
                        f(word);
                    }
                }
            }
            Self::Packed(s) => for_each_packed_word(s.raw, f),
        }
    }

    /// 128-bit mask of ASCII bytes that a word in the set can start with.
    #[inline(always)]
    pub fn first_ascii_mask(&self) -> u128 {
        let (firsts, folded) = match self {
            Self::Owned(s) => (s.firsts, s.folded),
            Self::Packed(s) => (s.firsts, s.folded),
        };
        if folded {
            let lower_letters = (firsts >> b'a') & 0x03ff_ffff;
            firsts | (lower_letters << b'A')
        } else {
            firsts
        }
    }
}

pub fn length_bit(word: &str) -> u64 {
    1 << word.len().min(63)
}

/// The bit of the first byte of `word`; bit 0 for the empty word.
pub fn first_bit(word: &str) -> u128 {
    1 << word.bytes().next().map_or(0, |b| b.min(127))
}

/// Unicode case folding, as `Data.CaseInsensitive.foldCase` does it for text.
#[cold]
#[inline(never)]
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
    fn charset_promotes_between_small_and_paged_bitmap_and_preserves_order() {
        let mut small = CharSet::default();
        let mut promoted = CharSet::default();
        let kept = ['\u{00e9}', '\u{03b1}', '\u{2014}', '\u{4e2d}', '\u{1f600}'];
        for &c in &kept {
            small.insert(c);
            promoted.insert(c);
        }
        let extra: Vec<char> = (0..64u32)
            .rev()
            .filter_map(|i| char::from_u32(0x0500 + i))
            .collect();
        for &c in &extra {
            promoted.insert(c);
        }
        assert!(matches!(small.other.as_deref(), Some(NonAscii::Small(_))));
        assert!(matches!(promoted.other.as_deref(), Some(NonAscii::Bits(_))));
        assert_ne!(small, promoted);
        for &c in &extra {
            promoted.remove(c);
        }
        assert_eq!(small, promoted);
        assert_eq!(promoted.iter().collect::<Vec<_>>(), kept);
        for &c in &kept {
            promoted.remove(c);
        }
        assert!(!promoted.has_non_ascii());
        assert_eq!(promoted.ascii_only(), Some(0));
        assert_eq!(promoted, CharSet::default());

        let mut huge = CharSet::default();
        let descending: Vec<char> = (0..200_000u32)
            .rev()
            .filter_map(|i| char::from_u32(0x100 + i))
            .collect();
        for &c in &descending {
            huge.insert(c);
        }
        assert_eq!(huge.iter().count(), descending.len());
        assert!(huge.contains('\u{100}'));
        assert!(huge.contains(*descending.first().expect("non-empty")));
        for &c in &descending {
            huge.remove(c);
        }
        assert!(!huge.has_non_ascii());
    }

    #[test]
    fn charset_shares_non_ascii_storage_across_clones_and_compacts_sparse_pages() {
        let scattered: Vec<char> = (1..1088u32)
            .filter_map(|p| {
                let code = p * 1024 + 512;
                (!(0xd800..=0xdfff).contains(&code)).then(|| char::from_u32(code))?
            })
            .collect();
        assert_eq!(scattered.len(), 1085);

        let set: CharSet = scattered.iter().copied().collect();
        let mut cloned = set.clone();
        assert_eq!(set, cloned);
        assert_eq!(
            set.other.as_deref().map(std::ptr::from_ref),
            cloned.other.as_deref().map(std::ptr::from_ref),
            "cloning CharSet must share non-ASCII storage"
        );

        let existing = scattered[0];
        cloned.insert(existing);
        cloned.remove('\u{00e9}');
        assert_eq!(
            set.other.as_deref().map(std::ptr::from_ref),
            cloned.other.as_deref().map(std::ptr::from_ref),
            "no-op insert or remove must keep sharing"
        );

        cloned.remove(existing);
        assert!(set.contains(existing));
        assert!(!cloned.contains(existing));
        assert_ne!(set, cloned);

        cloned.insert('\u{00e9}');
        assert!(!set.contains('\u{00e9}'));
        assert!(cloned.contains('\u{00e9}'));
        assert_eq!(set.iter().collect::<Vec<_>>(), scattered);

        let sparse_17: CharSet = (0..17u32)
            .filter_map(|i| {
                char::from_u32(if i == 16 {
                    0x10ffff
                } else {
                    0x100 + i * 0x10000
                })
            })
            .collect();
        assert!(matches!(
            sparse_17.other.as_deref(),
            Some(NonAscii::Small(_))
        ));

        let sparse_80: CharSet = (0..80u32)
            .filter_map(|i| {
                let code = if i == 79 {
                    0x10ffff
                } else {
                    0x100 + i * 0x2000
                };
                (!(0xd800..=0xdfff).contains(&code)).then(|| char::from_u32(code))?
            })
            .collect();
        let Some(NonAscii::Bits(bits)) = sparse_80.other.as_deref() else {
            panic!("expected Bits variant for 80 scattered non-ASCII chars");
        };
        assert!(
            bits.pages.len() <= 80,
            "sparse page table allocated {} slots for <= 80 pages",
            bits.pages.len()
        );
    }
}
