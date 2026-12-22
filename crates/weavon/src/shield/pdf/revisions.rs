//! The object revisions that the cross-reference data selects (ISO 32000-1,
//! clause 7.5).

use std::collections::{HashMap, HashSet};
use weavon_ast::slicing::SliceExt as _;
use weavon_cos::is_whitespace;

use super::object::{Dict, Lexer, Object, Token, after_white, get, whole};
use super::outside::KeywordSearch;
use super::streams::DisputedForm;
use super::{Document, Message, Revision, note, sorted};
use crate::shield::{Sink, Site};

const MAX_SECTIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Free,
    Offset(usize),
    Compressed(u32),
}

#[derive(Default)]
pub(super) struct Table {
    index: HashMap<usize, usize>,
    entries: Vec<Entry>,
    pub(super) found: bool,
    pub(super) corrupt: bool,
    not_at_offset: HashSet<usize>,
    marked_free: HashSet<usize>,
    ignores_free: bool,
    startxref_end: usize,
}

impl Table {
    fn record(&mut self, number: u32, entry: Entry) {
        let number = number as usize;
        if self.index.contains_key(&number) {
            return;
        }
        if entry == Entry::Free {
            self.marked_free.insert(number);
            if self.ignores_free {
                return;
            }
        }
        self.index.insert(number, self.entries.len());
        self.entries.push(entry);
    }

    pub(super) fn entry(&self, number: usize) -> Option<Entry> {
        self.index
            .get(&number)
            .map(|&idx| self.entries.copy_at(idx))
    }

    pub(super) fn selects(&self, revision: &Revision) -> bool {
        match self.entry(revision.number as usize) {
            Some(Entry::Offset(offset)) => {
                revision.source_stm.is_none() && revision.offset == offset
            }
            Some(Entry::Compressed(stm)) => {
                revision.source_stm == Some(stm)
                    && match self.entry(stm as usize) {
                        Some(Entry::Offset(offset)) => {
                            revision.offset == offset
                                || self.not_at_offset.contains(&(stm as usize))
                        }
                        _ => true,
                    }
            }
            Some(Entry::Free) => false,
            None => true,
        }
    }

    pub(super) fn object_streams(&self) -> HashSet<u32> {
        let streams = self.entries.iter().filter_map(|entry| match entry {
            Entry::Compressed(stm) => Some(*stm),
            _ => None,
        });
        streams.collect()
    }
}

#[inline(never)]
pub(super) fn parse(document: &Document<'_>, sink: &mut Sink<'_>) -> Table {
    let mut table = Table {
        ignores_free: document.streams.reads_disputed,
        ..Table::default()
    };
    let Some((startxref_end, start)) = last_startxref(document) else {
        return table;
    };
    table.found = true;
    table.startxref_end = startxref_end;
    let mut stack = vec![start];
    let mut visited: Vec<usize> = Vec::new();
    let max_entries = sink.options.limits.max_archive_entries;
    while let Some(offset) = stack.pop() {
        if visited.contains(&offset) {
            continue;
        }
        if visited.len() >= MAX_SECTIONS {
            table.corrupt = true;
            break;
        }
        visited.push(offset);
        if !read_section(document, sink, offset, max_entries, &mut table, &mut stack) {
            table.corrupt = true;
        }
    }
    table
}

fn last_startxref(document: &Document<'_>) -> Option<(usize, usize)> {
    let mut last = None;
    let mut search = KeywordSearch::new(document.bytes, &document.ranges, 0);
    while let Some(at) = search.end_of_next(b"startxref") {
        let mut lexer = Lexer::new(document.bytes, at, 4);
        if let Some(offset) = lexer.next_number()
            && offset < document.bytes.len()
        {
            last = Some((at, offset));
        }
    }
    last
}

fn read_section(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    offset: usize,
    max_entries: usize,
    table: &mut Table,
    stack: &mut Vec<usize>,
) -> bool {
    let at = after_white(document.bytes, offset);
    if document.bytes.get(at..at + 4) == Some(b"xref")
        && document
            .bytes
            .get(at + 4)
            .copied()
            .is_some_and(is_whitespace)
    {
        return read_table(document, at + 4, max_entries, table, stack);
    }
    read_stream(document, sink, at, max_entries, table, stack)
}

fn read_table(
    document: &Document<'_>,
    at: usize,
    max_entries: usize,
    table: &mut Table,
    stack: &mut Vec<usize>,
) -> bool {
    let mut lexer = Lexer::new(document.bytes, at, document.max_depth);
    let mut left = max_entries;
    loop {
        let first = match lexer.token() {
            Some(Token::Keyword("trailer")) => break,
            Some(Token::Object(Object::Number(first))) => first,
            _ => return false,
        };
        let (Some(first), Some(count)) = (
            whole(first).and_then(|n| u32::try_from(n).ok()),
            lexer.next_float().and_then(whole),
        ) else {
            return false;
        };
        let Some(rest) = left.checked_sub(count) else {
            return false;
        };
        left = rest;
        for place in 0..count {
            let (Some(offset), Some(_), Some(Token::Keyword(kind))) =
                (lexer.next_float(), lexer.next_float(), lexer.token())
            else {
                return false;
            };
            let Some(number) = u32::try_from(place).ok().and_then(|p| first.checked_add(p)) else {
                return false;
            };
            let entry = match (kind, whole(offset)) {
                ("n", Some(offset)) => Entry::Offset(after_white(document.bytes, offset)),
                ("f", _) => Entry::Free,
                _ => return false,
            };
            table.record(number, entry);
        }
    }
    let Some(Object::Dict(dict)) = lexer.object() else {
        return false;
    };
    push_followups(document, &dict, stack);
    true
}

fn object_number(lexer: &mut Lexer<'_>) -> Option<usize> {
    let first = lexer.next_number()?;
    lexer.next_number()?;
    (lexer.next_word() == b"obj").then_some(first)
}

fn read_stream(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    at: usize,
    max_entries: usize,
    table: &mut Table,
    stack: &mut Vec<usize>,
) -> bool {
    let mut lexer = Lexer::new(document.bytes, at, document.max_depth);
    if object_number(&mut lexer).is_none() {
        return false;
    }
    let Some(object) = lexer.object() else {
        return false;
    };
    let Object::Stream(ref dict, _, _) = object else {
        return false;
    };
    if document.name(dict, "Type") != Some("XRef") {
        return false;
    }
    push_followups(document, dict, stack);

    let number = |object: &Object| -> Option<u32> {
        whole(document.resolve(object).number()?)?.try_into().ok()
    };
    let [w0, w1, w2] = document.array(dict, "W") else {
        return false;
    };
    let widths = [w0, w1, w2].map(|width| number(width).map_or(usize::MAX, |width| width as usize));
    if widths == [0; 3] || widths.iter().any(|&width| width > 8) {
        return false;
    }
    let mut subsections: Vec<(u32, u32)> =
        match document.value(dict, "Index").and_then(Object::array) {
            Some(items) => items
                .as_chunks::<2>()
                .0
                .iter()
                .filter_map(|[first, count]| Some((number(first)?, number(count)?)))
                .collect(),
            None => vec![(0, get(dict, "Size").and_then(number).unwrap_or(0))],
        };
    let Some(data) = document.stream_data(sink, &object, &Site::part("xref")) else {
        return false;
    };
    let mut left = Some(max_entries);
    let permitted = subsections
        .iter()
        .take_while(|(_, count)| {
            left = left.and_then(|left| left.checked_sub(*count as usize));
            left.is_some()
        })
        .count();
    let past_last_number = |&(first, count): &(u32, u32)| {
        u64::from(first) + u64::from(count) > u64::from(u32::MAX) + 1
    };
    let complete = permitted == subsections.len() && !subsections.iter().any(past_last_number);
    subsections.truncate(permitted);
    let rows = weavon_cos::stream_rows(widths, &subsections, &data, &mut |row| {
        let entry = match row.kind {
            0 => Entry::Free,
            1 => Entry::Offset(after_white(
                document.bytes,
                usize::try_from(row.second).unwrap_or(usize::MAX),
            )),
            2 => Entry::Compressed(u32::try_from(row.second).ok()?),
            _ => return Some(()),
        };
        table.record(row.num, entry);
        Some(())
    });
    complete && rows.is_some()
}

fn push_followups(document: &Document<'_>, dict: &Dict, stack: &mut Vec<usize>) {
    // XRefStm supplements the current section and takes precedence over Prev (ISO 32000-1, clause 7.5.8.4).
    for key in ["Prev", "XRefStm"] {
        if let Some(offset) = document.whole(dict, key)
            && offset < document.bytes.len()
        {
            stack.push(offset);
        }
    }
}

#[inline(never)]
pub(super) fn load(document: &mut Document<'_>, sink: &mut Sink<'_>) -> Table {
    let mut table = parse(document, sink);
    if !table.found {
        // The header of a later object stream identifies the object it replaces.
        let is_ambiguous = document
            .older
            .iter()
            .any(|&index| matches!(document.revisions.at(index).object, Object::Dict(_)));
        if is_ambiguous {
            note(sink, Message::AmbiguousDictionary);
        }
        return table;
    }
    let mut by_offset = HashMap::new();
    for revision in &document.revisions {
        by_offset.insert(revision.offset, revision.number as usize);
    }
    let max_objects = sink.options.limits.max_archive_entries;
    for (number, entry_idx) in sorted(&table.index) {
        let Entry::Offset(off) = table.entries.copy_at(entry_idx) else {
            continue;
        };
        if by_offset.get(&off) == Some(&number) {
            continue;
        }
        if document.room.full {
            break;
        }
        let mut lexer = document.room.lexer(document.bytes, off, document.max_depth);
        let object = (object_number(&mut lexer) == Some(number))
            .then(|| lexer.object())
            .flatten();
        document.room.settle_read(&lexer, off);
        let (Ok(num_u32), Some(object)) = (u32::try_from(number), object) else {
            table.not_at_offset.insert(number);
            continue;
        };
        if document.revisions.len() >= max_objects {
            document.room.full = true;
            break;
        }
        by_offset.insert(off, number);
        document.revisions.push(Revision {
            number: num_u32,
            offset: off,
            source_stm: None,
            object,
        });
    }
    select(document, &table);
    table
}

#[inline(never)]
pub(super) fn select(document: &mut Document<'_>, table: &Table) {
    let mut numbers = document.revisions.iter().map(|copy| copy.number as usize);
    if numbers.any(|number| table.marked_free.contains(&number)) {
        document.streams.record(DisputedForm::FreeObject);
    }
    document.current.clear();
    document.older.clear();
    for (index, revision) in document.revisions.iter().enumerate() {
        let number = revision.number as usize;
        let is_last = document
            .current
            .get(&number)
            .is_none_or(|&current| document.revisions.at(current).offset <= revision.offset);
        if table.selects(revision) && is_last {
            document.current.insert(number, index);
        }
    }
    // A later update can have a trailer but no cross-reference table.
    if has_trailer_after(document, table.startxref_end) {
        for (index, revision) in document.revisions.iter().enumerate() {
            if revision.offset >= table.startxref_end {
                document.current.insert(revision.number as usize, index);
            }
        }
    }
    for (index, revision) in document.revisions.iter().enumerate() {
        if document.current.get(&(revision.number as usize)) != Some(&index) {
            document.older.push(index);
        }
    }
    document.order_objects();
}

fn has_trailer_after(document: &Document<'_>, after: usize) -> bool {
    KeywordSearch::new(document.bytes, &document.ranges, after)
        .end_of_next(b"trailer")
        .is_some()
}
