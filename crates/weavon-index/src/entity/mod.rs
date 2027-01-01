pub(crate) mod amount;
mod date;
mod terms;
mod xref;

use std::ops::Range;

use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::FastHashMap;

use crate::analyze::ascii_words;
use crate::error::Result;
use crate::fold::fold;
use crate::limits::{Interrupt, check_limit};

const ENTITIES_PER_CHECK: usize = 1024;

/// The kind of a contract entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    /// A quoted term that a definition introduces, as in `"Term" means`,
    /// `(the "Term")` or `hereinafter "Term"`. The key is the folded term.
    DefinedTerm,
    /// A party named before its role in a clause with `between` or `among`,
    /// as in `between Acme Inc., a Delaware corporation ("Buyer")`. The key
    /// is the folded name.
    Party,
    /// A date in ISO form or written in the US or UK style. The key is
    /// `YYYY-MM-DD`.
    Date,
    /// A sum of money with a currency sign or an ISO 4217 code and an
    /// optional `thousand`, `million`, `billion` or `trillion`. The key is
    /// the lowercase code, a space, and the exact decimal value, as in
    /// `usd 4500000`.
    Amount,
    /// A mention of a section, clause, article, exhibit, schedule, appendix
    /// or annex. It is a reference such as `under Section 4.2` or `§ 4.2`,
    /// or a heading such as `Article III`. The words exhibit, schedule and
    /// annex count only with a capital letter.
    /// The key is the lowercase singular word, a space, and the lowercase
    /// identifier, with Roman article numbers as Arabic numbers, as in
    /// `article 3` or `section 4.2(a)`.
    CrossReference,
}

impl EntityKind {
    /// Each kind, in the order of the index.
    pub const ALL: [EntityKind; 5] = [
        EntityKind::DefinedTerm,
        EntityKind::Party,
        EntityKind::Date,
        EntityKind::Amount,
        EntityKind::CrossReference,
    ];

    /// Returns the name of the kind, for example `defined-term`.
    pub fn name(self) -> &'static str {
        match self {
            EntityKind::DefinedTerm => "defined-term",
            EntityKind::Party => "party",
            EntityKind::Date => "date",
            EntityKind::Amount => "amount",
            EntityKind::CrossReference => "cross-reference",
        }
    }

    pub(crate) fn code(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        EntityKind::ALL.get(usize::from(code)).copied()
    }
}

/// An entity that [`extract_entities`] found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    /// The kind.
    pub kind: EntityKind,
    /// The normalized key.
    pub key: String,
    /// The text as the document writes it.
    pub raw: String,
    /// The byte range of the raw text in the block.
    pub span: Range<usize>,
}

/// Finds the defined terms, parties, dates, amounts and cross-references
/// of the text of one block, in the order of their start.
///
/// ```
/// use weavon_index::{EntityKind, extract_entities};
///
/// let found = extract_entities(r#"The fee is $1,250,000.00 under Section 4.2 ("Fee")."#);
/// let keys: Vec<_> = found.iter().map(|entity| (entity.kind, entity.key.as_str())).collect();
/// assert_eq!(
///     keys,
///     [
///         (EntityKind::Amount, "usd 1250000"),
///         (EntityKind::CrossReference, "section 4.2"),
///         (EntityKind::DefinedTerm, "fee"),
///     ]
/// );
/// ```
pub fn extract_entities(text: &str) -> Vec<Entity> {
    extract(text, 0, u64::MAX, &Interrupt::none()).unwrap_or_default()
}

pub(crate) fn extract(
    text: &str,
    entities_before: u64,
    max_entities: u64,
    interrupt: &Interrupt,
) -> Result<Vec<Entity>> {
    type Pass = fn(&Scan<'_>, &mut Found<'_>) -> Result<()>;
    let scan = Scan::new(text);
    let mut found = Found {
        entities: Vec::new(),
        seen: FastHashMap::default(),
        next: Vec::new(),
        entities_before,
        max_entities,
        interrupt,
    };
    for pass in [
        terms::defined_terms_and_parties as Pass,
        date::dates,
        amount::amounts,
        xref::cross_references,
    ] {
        interrupt.poll()?;
        pass(&scan, &mut found)?;
    }
    let mut entities = found.entities;
    entities.sort_cold_fn(|a, b| {
        (a.span.start, a.kind, a.span.end).cmp(&(b.span.start, b.kind, b.span.end))
    });
    Ok(entities)
}

pub(super) struct Found<'a> {
    entities: Vec<Entity>,
    seen: FastHashMap<u64, usize>,
    next: Vec<usize>,
    entities_before: u64,
    max_entities: u64,
    interrupt: &'a Interrupt,
}

impl Found<'_> {
    fn push(&mut self, entity: Entity) -> Result<()> {
        let key = (u64::from(entity.kind.code()) << 58)
            ^ ((entity.span.start as u64) << 29)
            ^ (entity.span.end as u64);
        let head = self.seen.get(&key).copied().unwrap_or(usize::MAX);
        let mut cur = head;
        while cur != usize::MAX {
            let prev = self.entities.at(cur);
            if prev.kind == entity.kind && prev.span == entity.span {
                return Ok(());
            }
            cur = *self.next.at(cur);
        }
        let count = self.entities_before + self.entities.len() as u64 + 1;
        check_limit("max_entities", count, self.max_entities)?;
        if self.entities.len().is_multiple_of(ENTITIES_PER_CHECK) {
            self.interrupt.poll()?;
        }
        let slot = self.entities.len();
        self.entities.push(entity);
        self.next.push(head);
        self.seen.insert(key, slot);
        Ok(())
    }
}

pub(crate) fn key_text(raw: &str) -> String {
    fold(raw).split_whitespace().collect::<Vec<_>>().join(" ")
}

const LETTERS: usize = 26;

fn letter_index(byte: u8) -> usize {
    usize::from(byte.wrapping_sub(b'a'))
}

pub(super) struct Scan<'a> {
    text: &'a str,
    lower: String,
    has_digit: bool,
    /// The starts of the words in `lower`, one list for each first letter from `a` to `z`.
    word_starts: [Vec<usize>; LETTERS],
}

impl<'a> Scan<'a> {
    fn new(text: &'a str) -> Self {
        let lower = text.to_ascii_lowercase();
        let mut word_starts = [const { Vec::new() }; LETTERS];
        let mut add = |start: usize| {
            let letter = letter_index(lower.as_bytes()[start]);
            if let Some(starts) = word_starts.get_mut(letter) {
                starts.push(start);
            }
        };
        if text.is_ascii() {
            for word in ascii_words(text.as_bytes()) {
                add(word.start);
            }
        } else {
            let mut in_word = false;
            for (start, c) in text.char_indices() {
                let after_word = std::mem::replace(&mut in_word, c.is_alphanumeric());
                if in_word && !after_word {
                    add(start);
                }
            }
        }
        Scan {
            text,
            lower,
            has_digit: text.bytes().any(|byte| byte.is_ascii_digit()),
            word_starts,
        }
    }

    fn words(&self, word: &str) -> Vec<usize> {
        let mut found = Vec::new();
        let Some(starts) = self.word_starts.get(letter_index(word.as_bytes()[0])) else {
            return found;
        };
        for &start in starts {
            if self.lower.at(start..).starts_with(word) && self.boundary_after(start + word.len()) {
                found.push(start);
            }
        }
        found
    }

    fn boundary_before(&self, at: usize) -> bool {
        self.text
            .at(..at)
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric())
    }

    fn boundary_after(&self, at: usize) -> bool {
        self.text
            .at(at..)
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric())
    }

    fn entity(&self, kind: EntityKind, key: String, span: Range<usize>) -> Entity {
        Entity {
            kind,
            key,
            raw: self.text[span.clone()].to_owned(),
            span,
        }
    }
}

fn digits_end(text: &str, at: usize) -> usize {
    at + text.at(at..).bytes().take_while(u8::is_ascii_digit).count()
}

fn spaces_end(text: &str, at: usize) -> usize {
    at + text
        .at(at..)
        .chars()
        .take_while(|&c| is_space(c))
        .map(char::len_utf8)
        .sum::<usize>()
}

fn is_space(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
}

fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn ceil_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}
