use std::collections::HashMap;
use weavon_ast::{SortCold as _, slicing::SliceExt as _};

use super::lex::{Dict, Lexer, Object, Token, is_white, whole};
use super::{CommentLines, Document, Outside, Revision, find_from};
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
    startxref_at: usize,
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

pub(super) fn parse(document: &Document<'_>, sink: &mut Sink<'_>) -> Table {
    let mut table = Table::default();
    let Some((startxref_at, start)) = last_startxref(document) else {
        return table;
    };
    table.found = true;
    table.startxref_at = startxref_at;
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
    let mut at = 0;
    let mut last = None;
    let mut outside = Outside {
        objects: document.ranges.iter().peekable(),
        lines: CommentLines::default(),
    };
    while let Some(found) = find_from(document.bytes, at, b"startxref") {
        at = found + 9;
        if !outside.contains(document.bytes, found) {
            continue;
        }
        let mut lexer = Lexer::new(document.bytes, at, 4);
        if let Some(Token::Object(Object::Number(value))) = lexer.token()
            && let Some(offset) = whole(value)
            && offset < document.bytes.len()
        {
            last = Some((found, offset));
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
    let mut at = offset;
    while document.bytes.get(at).copied().is_some_and(is_white) {
        at += 1;
    }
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
                let Some(Token::Object(Object::Number(count))) = lexer.token() else {
                    return false;
                };
                let (Some(first), Some(count)) = (
                    whole(first).and_then(|n| u32::try_from(n).ok()),
                    whole(count),
                ) else {
                    return false;
                };
                if seen.saturating_add(count) > max_entries {
                    return false;
                }
                seen += count;
                for index in 0..count {
                    let (
                        Some(Token::Object(Object::Number(entry_offset))),
                        Some(Token::Object(Object::Number(_))),
                        Some(Token::Keyword(flag)),
                    ) = (lexer.token(), lexer.token(), lexer.token())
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
                            Entry::Offset(off)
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

fn read_stream(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    at: usize,
    max_entries: usize,
    table: &mut Table,
    stack: &mut Vec<usize>,
) -> bool {
    let mut lexer = Lexer::new(document.bytes, at, document.max_depth);
    let (
        Some(Token::Object(Object::Number(_))),
        Some(Token::Object(Object::Number(_))),
        Some(Token::Keyword("obj")),
    ) = (lexer.token(), lexer.token(), lexer.token())
    else {
        return false;
    };
    let Some(object) = lexer.object() else {
        return false;
    };
    let Object::Stream(ref dict, _, _) = object else {
        return false;
    };
    if document.value(dict, "Type").and_then(Object::name) != Some("XRef") {
        return false;
    }
    push_followups(document, dict, stack);

    let Some(widths) = document.value(dict, "W").and_then(Object::array) else {
        return false;
    };
    if widths.len() != 3 {
        return false;
    }
    let (Some(w0), Some(w1), Some(w2)) = (
        document.resolve(&widths[0]).number().and_then(whole),
        document.resolve(&widths[1]).number().and_then(whole),
        document.resolve(&widths[2]).number().and_then(whole),
    ) else {
        return false;
    };
    let row_len = w0.saturating_add(w1).saturating_add(w2);
    if row_len == 0 || w0 > 8 || w1 > 8 || w2 > 8 {
        return false;
    }
    let size = document
        .value(dict, "Size")
        .and_then(Object::number)
        .and_then(whole)
        .unwrap_or(0);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    match document.value(dict, "Index").and_then(Object::array) {
        Some(items) => {
            for [first, count] in items.as_chunks::<2>().0 {
                if let (Some(first), Some(count)) = (
                    document.resolve(first).number().and_then(whole),
                    document.resolve(count).number().and_then(whole),
                ) {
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
                1 => Entry::Offset(usize::try_from(field1).unwrap_or(usize::MAX)),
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
        if let Some(offset) = document
            .value(dict, key)
            .and_then(Object::number)
            .and_then(whole)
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

pub(super) fn apply(document: &mut Document<'_>, sink: &mut Sink<'_>) {
    let table = parse(document, sink);
    if !table.found {
        let ambiguous_dict = document
            .older
            .iter()
            .any(|&index| matches!(document.revisions.at(index).object, Object::Dict(_)));
        if ambiguous_dict {
            sink.incomplete(
                &Site::default(),
                "The PDF defines one dictionary more than once without a cross-reference table, so the scan could not tell which revision applies.".to_owned(),
            );
        }
        return;
    }
    let mut by_offset: HashMap<usize, usize> = document
        .revisions
        .iter()
        .enumerate()
        .filter(|(_, rev)| rev.source_stm.is_none())
        .map(|(index, rev)| (rev.offset, index))
        .collect();
    let max_objects = sink.options.limits.max_archive_entries;
    let mut pairs: Vec<(usize, usize)> = table.index.iter().map(|(&n, &i)| (n, i)).collect();
    pairs.sort_cold();
    for (number, entry_idx) in pairs {
        let Entry::Offset(mut off) = table.entries.copy_at(entry_idx) else {
            continue;
        };
        while document.bytes.get(off).copied().is_some_and(is_white) {
            off += 1;
        }
        let already = by_offset
            .get(&off)
            .is_some_and(|&idx| document.revisions.at(idx).number as usize == number);
        if already || document.revisions.len() >= max_objects {
            continue;
        }
        let mut lexer = Lexer::new(document.bytes, off, document.max_depth);
        if let (
            Some(Token::Object(Object::Number(n))),
            Some(Token::Object(Object::Number(_))),
            Some(Token::Keyword("obj")),
        ) = (lexer.token(), lexer.token(), lexer.token())
            && whole(n) == Some(number)
            && let Ok(num_u32) = u32::try_from(number)
            && let Some(object) = lexer.object()
        {
            document.too_deep |= lexer.too_deep;
            let idx = document.revisions.len();
            document.revisions.push(Revision {
                number: num_u32,
                offset: off,
                source_stm: None,
                object,
            });
            by_offset.insert(off, idx);
        }
    }
    let mut grouped: Vec<(usize, usize)> = document
        .revisions
        .iter()
        .enumerate()
        .map(|(index, rev)| (rev.number as usize, index))
        .collect();
    grouped.sort_cold();
    let trailer_after_xref = has_trailer_after(document, table.startxref_at);
    document.current.clear();
    document.older.clear();
    let mut cursor = 0;
    while cursor < grouped.len() {
        let number = grouped[cursor].0;
        let start = cursor;
        while cursor < grouped.len() && grouped[cursor].0 == number {
            cursor += 1;
        }
        let chunk = &grouped[start..cursor];
        let later_update = trailer_after_xref
            .then(|| {
                chunk
                    .iter()
                    .rev()
                    .map(|&(_, idx)| idx)
                    .find(|&idx| document.revisions.at(idx).offset > table.startxref_at)
            })
            .flatten();
        let chosen = later_update.or_else(|| match table.entry(number) {
            Some(Entry::Offset(mut off)) => {
                while document.bytes.get(off).copied().is_some_and(is_white) {
                    off += 1;
                }
                by_offset
                    .get(&off)
                    .copied()
                    .filter(|&idx| document.revisions.at(idx).number as usize == number)
            }
            Some(Entry::Compressed(stm)) => chunk
                .iter()
                .rev()
                .map(|&(_, idx)| idx)
                .find(|&idx| document.revisions.at(idx).source_stm == Some(stm)),
            Some(Entry::Free) => None,
            None => chunk.last().map(|&(_, idx)| idx),
        });
        if let Some(active) = chosen {
            document.current.insert(number, active);
            for &(_, idx) in chunk {
                if idx != active {
                    document.older.push(idx);
                }
            }
        } else {
            document.older.extend(chunk.iter().map(|&(_, idx)| idx));
        }
    }
    document.older.sort_cold();
    document.order_objects();
    if table.corrupt && !document.older.is_empty() {
        sink.incomplete(
            &Site::default(),
            "The cross-reference table of the PDF is corrupt and objects appear more than once, so the scan could not tell which revision applies.".to_owned(),
        );
    }
}

fn has_trailer_after(document: &Document<'_>, after: usize) -> bool {
    let mut at = after;
    let mut outside = Outside {
        objects: document.ranges.iter().peekable(),
        lines: CommentLines::default(),
    };
    while let Some(found) = find_from(document.bytes, at, b"trailer") {
        at = found + 7;
        if outside.contains(document.bytes, found) {
            return true;
        }
    }
    false
}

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
