//! What the block phase finds for the inline phase.

use super::references::normalize_key;
use super::*;
use crate::labels::Labels;
use std::sync::OnceLock;

/// The headings and texts that one block parser leaves for the inline phase.
#[derive(Default)]
pub struct Pending {
    /// Indexed by negative `Block::Header` levels.
    pub headers: Vec<PendingHeader>,
    /// Indexed by `PLACEHOLDER` raw inlines.
    pub inlines: Vec<PendingInline>,
}

/// The definitions of a document. The threads of the inline phase share them
/// and change none.
#[derive(Default)]
pub struct Definitions {
    pub refs: Labels<(Target, Attr)>,
    pub notes: Labels<(NoteBody, u64)>,
    pub examples: Labels<(i64, u32)>,
    /// No key of `refs` and no heading has more characters than this.
    pub longest_key: usize,
    /// The implicit references to headings. The first lookup that a heading
    /// can answer makes them.
    header_refs: OnceLock<Labels<Target>>,
    /// The index and the identifier of each heading that `header_refs` gets.
    header_ids: Vec<(usize, Text)>,
    /// A bit for the first byte of each explicit reference key in lowercase ASCII.
    refs_first_bytes: u128,
    /// A bit for the first byte of each heading in lowercase ASCII.
    header_first_bytes: u128,
    /// `header_first_bytes` has no bit for a heading such as `\u{130}x`, so
    /// the result of its lookup depends on the lookups before it.
    pub ordered_lookups: bool,
    /// Indexed by the number of the block parser. The parser of the document
    /// is number 0.
    pub pending: Vec<Pending>,
    /// Some block of the document comes from the parser of a section.
    pub has_sections: bool,
}

pub enum Definition {
    Reference(Text, Target, Attr),
    Note(NoteBody, u64),
}

/// The bits of a placeholder index below the number of its block parser.
const PART_SHIFT: u32 = 32;

/// Returns the index of the first placeholder of the block parser `part`.
pub(super) fn part_base(part: usize) -> Option<usize> {
    part.checked_mul(1usize.checked_shl(PART_SHIFT)?)
}

/// Splits a placeholder index into the number of the block parser and the
/// index in its [`Pending`].
fn split_index(index: usize) -> (usize, usize) {
    match 1usize.checked_shl(PART_SHIFT) {
        Some(size) => (index / size, index % size),
        None => (0, index),
    }
}

fn insert_header_ref(refs: &mut Labels<Target>, header: &PendingHeader, id: &Text) {
    for name in header.names() {
        let key = normalize_key(name);
        if !key.is_empty() && !refs.contains(&key) {
            let mut url = Text::with_capacity(1 + id.len());
            url.push('#');
            url.push_str(id);
            refs.insert(key, Target::new(url, ""));
        }
    }
}

impl PendingHeader {
    /// Returns the text and the label, which is empty when it is the text.
    fn names(&self) -> [&str; 2] {
        [
            self.raw_text.as_str(),
            self.label.as_deref().unwrap_or_default(),
        ]
    }
}

impl Definitions {
    pub(super) fn take_first_pass(&mut self) -> Self {
        Definitions {
            examples: std::mem::take(&mut self.examples),
            ..Definitions::default()
        }
    }

    pub fn pending_header(&self, index: usize) -> Option<&PendingHeader> {
        let (part, index) = split_index(index);
        self.pending.get(part)?.headers.get(index)
    }

    pub fn pending_inline(&self, index: usize) -> Option<&PendingInline> {
        let (part, index) = split_index(index);
        self.pending.get(part)?.inlines.get(index)
    }

    pub fn header_count(&self) -> usize {
        self.pending.iter().map(|part| part.headers.len()).sum()
    }

    pub(super) fn reserve_header_ids(&mut self, count: usize) {
        if self.header_refs.get().is_none() && self.header_ids.capacity() < count {
            self.header_ids.reserve(count - self.header_ids.len());
        }
    }

    pub(super) fn add_header_ref(&mut self, index: usize, id: &Text) {
        let (part, local) = split_index(index);
        let Some(header) = self.pending.get(part).and_then(|p| p.headers.get(local)) else {
            return;
        };
        if header.first_byte != 0 {
            self.longest_key = self.longest_key.max(header.name_len as usize);
            self.header_first_bytes |= 1u128 << u32::from(header.first_byte);
        } else {
            for name in header.names() {
                let name = name.trim_start();
                let Some(first) = name.chars().next() else {
                    continue;
                };
                self.longest_key = self.longest_key.max(name.len());
                if first.is_ascii() {
                    self.header_first_bytes |= 1u128 << u32::from(first.to_ascii_lowercase());
                } else {
                    self.ordered_lookups |=
                        first.to_lowercase().next().is_some_and(|c| c.is_ascii());
                }
            }
        }
        if let Some(refs) = self.header_refs.get_mut() {
            insert_header_ref(refs, header, id);
        } else {
            self.header_ids.push((index, id.clone()));
        }
    }

    #[inline(always)]
    pub fn may_have_ref_starting_ascii(&self, lower_ascii: u8) -> bool {
        let mask = 1u128 << u32::from(lower_ascii);
        ((self.refs_first_bytes | self.header_first_bytes) & mask) != 0 || self.ordered_lookups
    }

    pub fn header_ref(&self, key: &str) -> Option<&Target> {
        let refs = match self.header_refs.get() {
            Some(refs) => refs,
            None => {
                let no_heading = |&b: &u8| b < 128 && self.header_first_bytes & (1u128 << b) == 0;
                if self.header_ids.is_empty() || key.as_bytes().first().is_some_and(no_heading) {
                    return None;
                }
                self.header_refs.get_or_init(|| self.make_header_refs())
            }
        };
        refs.get(key)
    }

    #[cold]
    fn make_header_refs(&self) -> Labels<Target> {
        let mut refs = Labels::default();
        refs.reserve(self.header_ids.len());
        for (index, id) in &self.header_ids {
            if let Some(header) = self.pending_header(*index) {
                insert_header_ref(&mut refs, header, id);
            }
        }
        refs
    }
}

impl Parser {
    /// Returns the definitions of the document.
    #[inline]
    pub fn known(&self) -> &Definitions {
        self.shared.as_deref().unwrap_or(&self.defs)
    }

    /// Adds the definition of `label`, which starts on line `line`. The
    /// parser of a section keeps it, because only the parser of the document
    /// knows whether it is the first one.
    pub fn define(&mut self, label: Text, line: u32, definition: Definition) {
        if let Some(later) = &mut self.later {
            later.push((self.log.len(), label, line, definition));
            return;
        }
        match definition {
            Definition::Reference(key, target, attr) => {
                if self
                    .defs
                    .refs
                    .get(&key)
                    .is_some_and(|old| old.0 != target || old.1 != attr)
                {
                    let pos = self.pos(line);
                    self.warn(LogMessage::DuplicateLinkReference(
                        weavon_ast::join_text!("[", label, "]").into(),
                        pos,
                    ));
                }
                self.defs.longest_key = self.defs.longest_key.max(key.chars().count());
                if let Some(&b) = key.as_bytes().first()
                    && b < 128
                {
                    self.defs.refs_first_bytes |= 1u128 << u32::from(b);
                }
                self.defs.refs.insert(key, (target, attr));
            }
            Definition::Note(body, bytes) => {
                let pos = self.pos(line);
                if self.defs.notes.contains(&label) {
                    self.warn(LogMessage::DuplicateNoteReference(
                        label.clone(),
                        pos.clone(),
                    ));
                }
                self.note_pos.push((label.clone(), pos));
                self.defs.notes.insert(label, (body, bytes));
            }
        }
    }

    /// Returns the text of a placeholder that this block parser made.
    pub(super) fn own_pending(&mut self, index: usize) -> Option<&mut PendingInline> {
        self.pending.inlines.get_mut(split_index(index).1)
    }
}
