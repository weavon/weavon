use std::collections::HashMap;
use weavon_ast::slicing::SliceExt as _;

use super::lex::{Dict, Lexer, Object, Token, is_white, whole};
use super::{CommentLines, Document, Message, Revision, find_from, note, sorted};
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
    found: bool,
    corrupt: bool,
    startxref_end: usize,
}

impl Table {
    fn record(&mut self, number: u32, entry: Entry) {
        self.index.entry(number as usize).or_insert_with(|| {
            let idx = self.entries.len();
            self.entries.push(entry);
            idx
        });
    }

    fn entry(&self, number: usize) -> Option<Entry> {
        self.index
            .get(&number)
            .map(|&idx| self.entries.copy_at(idx))
    }
}

pub(super) struct KeywordSearch<'r> {
    bytes: &'r [u8],
    objects: std::iter::Peekable<std::slice::Iter<'r, (usize, usize)>>,
    lines: CommentLines,
    at: usize,
}

impl<'r> KeywordSearch<'r> {
    pub(super) fn new(bytes: &'r [u8], objects: &'r [(usize, usize)], at: usize) -> Self {
        KeywordSearch {
            bytes,
            objects: objects.iter().peekable(),
            lines: CommentLines::default(),
            at,
        }
    }

    #[inline(never)]
    pub(super) fn end_of_next(&mut self, keyword: &[u8]) -> Option<usize> {
        loop {
            let offset = find_from(self.bytes, self.at, keyword)?;
            self.at = offset + keyword.len();
            while let Some(&(_, end)) = self.objects.next_if(|&&(_, end)| end <= offset) {
                self.lines.skip_to(end);
            }
            let in_object = self
                .objects
                .peek()
                .is_some_and(|&&(start, _)| start <= offset);
            if !in_object && !self.lines.contains(self.bytes, offset) {
                return Some(self.at);
            }
        }
    }
}

#[inline(never)]
pub(super) fn parse(document: &Document<'_>, sink: &mut Sink<'_>) -> Table {
    let mut table = Table::default();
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

fn skip_white(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).copied().is_some_and(is_white) {
        at += 1;
    }
    at
}

fn read_section(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    offset: usize,
    max_entries: usize,
    table: &mut Table,
    stack: &mut Vec<usize>,
) -> bool {
    let at = skip_white(document.bytes, offset);
    if document.bytes.get(at..at + 4) == Some(b"xref")
        && document.bytes.get(at + 4).copied().is_some_and(is_white)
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
    let mut seen = 0usize;
    loop {
        match lexer.token() {
            Some(Token::Keyword("trailer")) => break,
            Some(Token::Object(Object::Number(first))) => {
                let (Some(first), Some(count)) = (
                    whole(first).and_then(|n| u32::try_from(n).ok()),
                    lexer.next_float().and_then(whole),
                ) else {
                    return false;
                };
                if seen.saturating_add(count) > max_entries {
                    return false;
                }
                seen += count;
                for index in 0..count {
                    let (Some(entry_offset), Some(_), Some(Token::Keyword(flag))) =
                        (lexer.next_float(), lexer.next_float(), lexer.token())
                    else {
                        return false;
                    };
                    let Some(number) = first.checked_add(u32::try_from(index).unwrap_or(u32::MAX))
                    else {
                        return false;
                    };
                    let entry = match flag {
                        "n" => {
                            let Some(off) = whole(entry_offset) else {
                                return false;
                            };
                            Entry::Offset(skip_white(document.bytes, off))
                        }
                        "f" => Entry::Free,
                        _ => return false,
                    };
                    table.record(number, entry);
                }
            }
            _ => return false,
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

    let number = |object: &Object| document.resolve(object).number().and_then(whole);
    let [w0, w1, w2] = document.array(dict, "W") else {
        return false;
    };
    let (Some(w0), Some(w1), Some(w2)) = (number(w0), number(w1), number(w2)) else {
        return false;
    };
    let row_len = w0.saturating_add(w1).saturating_add(w2);
    if row_len == 0 || w0 > 8 || w1 > 8 || w2 > 8 {
        return false;
    }
    let size = document.whole(dict, "Size").unwrap_or(0);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    match document.value(dict, "Index").and_then(Object::array) {
        Some(items) => {
            for [first, count] in items.as_chunks::<2>().0 {
                if let (Some(first), Some(count)) = (number(first), number(count)) {
                    ranges.push((first, count));
                }
            }
        }
        None => ranges.push((0, size)),
    }
    let Some(data) = document.stream_data(sink, &object, &Site::part("xref")) else {
        return false;
    };
    let mut cursor = 0usize;
    let mut seen = 0usize;
    for (first, count) in ranges {
        if seen.saturating_add(count) > max_entries {
            return false;
        }
        seen += count;
        let Ok(first) = u32::try_from(first) else {
            return false;
        };
        for index in 0..count {
            let Some(row) = data.get(cursor..cursor + row_len) else {
                return false;
            };
            cursor += row_len;
            let field_type = if w0 == 0 { 1 } else { read_be(&row[..w0]) };
            let field1 = read_be(&row[w0..w0 + w1]);
            let Some(number) = first.checked_add(u32::try_from(index).unwrap_or(u32::MAX)) else {
                return false;
            };
            let entry = match field_type {
                0 => Entry::Free,
                1 => Entry::Offset(skip_white(
                    document.bytes,
                    usize::try_from(field1).unwrap_or(usize::MAX),
                )),
                2 => {
                    let Ok(stm) = u32::try_from(field1) else {
                        return false;
                    };
                    Entry::Compressed(stm)
                }
                _ => continue,
            };
            table.record(number, entry);
        }
    }
    true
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

fn read_be(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte))
}

#[inline(never)]
pub(super) fn apply(document: &mut Document<'_>, sink: &mut Sink<'_>, direct_replacements: usize) {
    let table = parse(document, sink);
    if !table.found {
        // The header of a later object stream identifies the object it replaces.
        let ambiguous_dict = document
            .older
            .at(..direct_replacements)
            .iter()
            .any(|&index| matches!(document.revisions.at(index).object, Object::Dict(_)));
        if ambiguous_dict {
            note(sink, Message::AmbiguousDictionary);
        }
        return;
    }
    let mut by_offset = HashMap::new();
    for (index, revision) in document.revisions.iter().enumerate() {
        if revision.source_stm.is_none() {
            by_offset.insert(revision.offset, index);
        }
    }
    let max_objects = sink.options.limits.max_archive_entries;
    for (number, entry_idx) in sorted(&table.index) {
        let Entry::Offset(off) = table.entries.copy_at(entry_idx) else {
            continue;
        };
        let already = by_offset
            .get(&off)
            .is_some_and(|&idx| document.revisions.at(idx).number as usize == number);
        if already {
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
            continue;
        };
        if document.revisions.len() >= max_objects {
            document.room.full = true;
            break;
        }
        by_offset.insert(off, document.revisions.len());
        document.revisions.push(Revision {
            number: num_u32,
            offset: off,
            source_stm: None,
            object,
        });
    }
    document.current.clear();
    document.older.clear();
    for (index, revision) in document.revisions.iter().enumerate() {
        let number = revision.number as usize;
        let selected = match table.entry(number) {
            Some(Entry::Offset(off)) => by_offset.get(&off) == Some(&index),
            Some(Entry::Compressed(stm)) => revision.source_stm == Some(stm),
            Some(Entry::Free) => false,
            None => true,
        };
        if selected {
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
    if table.corrupt && !document.older.is_empty() {
        note(sink, Message::CorruptXref);
    }
}

fn has_trailer_after(document: &Document<'_>, after: usize) -> bool {
    KeywordSearch::new(document.bytes, &document.ranges, after)
        .end_of_next(b"trailer")
        .is_some()
}

#[inline(never)]
pub(super) fn trailing_gaps(
    document: &Document<'_>,
    archive: Option<std::ops::Range<usize>>,
) -> Vec<(usize, usize)> {
    let bytes = document.bytes;
    let archive = archive.unwrap_or(bytes.len()..bytes.len());
    let in_range = |pos: usize| {
        document
            .ranges
            .binary_search_by(|&(start, end)| {
                if pos < start {
                    std::cmp::Ordering::Greater
                } else if pos >= end {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    };
    let mut search = 0;
    let mut first_eof = None;
    while let Some(found) = find_from(bytes, search, b"%%EOF") {
        search = found + 5;
        if (found >= archive.start && found < archive.end) || in_range(found) {
            continue;
        }
        first_eof = Some(found + 5);
        break;
    }
    let Some(mut at) = first_eof else {
        return Vec::new();
    };
    let mut gaps = Vec::new();
    let mut gap_start: Option<usize> = None;
    let mut range_idx = 0;
    let close = |gaps: &mut Vec<(usize, usize)>, gap_start: &mut Option<usize>, end: usize| {
        if let Some(start) = gap_start.take()
            && start < end
        {
            gaps.push((start, end));
        }
    };
    while at < bytes.len() {
        if at >= archive.start && at < archive.end {
            close(&mut gaps, &mut gap_start, at);
            at = archive.end;
            continue;
        }
        while document
            .ranges
            .get(range_idx)
            .is_some_and(|&(_, end)| end <= at)
        {
            range_idx += 1;
        }
        if let Some(&(start, end)) = document.ranges.get(range_idx)
            && start <= at
        {
            close(&mut gaps, &mut gap_start, at);
            at = end;
            continue;
        }
        if bytes
            .get(at..)
            .is_some_and(|rest| rest.starts_with(b"%%EOF"))
        {
            close(&mut gaps, &mut gap_start, at);
            at += 5;
            continue;
        }
        if gap_start.is_none() {
            if bytes[at].is_ascii_whitespace() {
                at += 1;
                continue;
            }
            if bytes[at] == b'%' {
                at = skip_line(bytes, at);
                continue;
            }
            if let Some(next) = skip_pdf_footer_keyword(bytes, at, document.max_depth) {
                at = next;
                continue;
            }
            gap_start = Some(at);
        }
        at += 1;
    }
    close(&mut gaps, &mut gap_start, bytes.len());
    gaps
}

fn skip_line(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && !matches!(bytes[at], b'\r' | b'\n') {
        at += 1;
    }
    at
}

fn skip_pdf_footer_keyword(bytes: &[u8], at: usize, max_depth: usize) -> Option<usize> {
    let rest = bytes.get(at..)?;
    if let Some(after) = rest.strip_prefix(b"xref")
        && after.first().is_some_and(|&b| is_white(b))
    {
        let mut cursor = at + 4;
        while cursor < bytes.len() {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let line_end = skip_line(bytes, cursor);
            let line = bytes.get(cursor..line_end).unwrap_or(&[]);
            if is_xref_line(line) {
                cursor = line_end;
            } else {
                break;
            }
        }
        return Some(cursor);
    }
    if let Some(after) = rest.strip_prefix(b"trailer")
        && after
            .first()
            .is_some_and(|&b| is_white(b) || super::lex::is_delimiter(b))
    {
        let mut lexer = Lexer::new(bytes, at + 7, max_depth);
        if matches!(lexer.object(), Some(Object::Dict(_))) {
            return Some(lexer.at);
        }
    }
    if let Some(after) = rest.strip_prefix(b"startxref")
        && after.first().is_some_and(|&b| is_white(b))
    {
        let mut cursor = at + 9;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let digits_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor > digits_start {
            return Some(cursor);
        }
    }
    None
}

fn is_xref_line(line: &[u8]) -> bool {
    let mut parts = line
        .split(|&b| b.is_ascii_whitespace())
        .filter(|t| !t.is_empty());
    let digits = |part: &[u8]| part.iter().all(u8::is_ascii_digit);
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(first), Some(count), None, None) => digits(first) && digits(count),
        (Some(off), Some(gen_num), Some(flag), None) => {
            digits(off) && digits(gen_num) && matches!(flag, b"f" | b"n")
        }
        _ => false,
    }
}
