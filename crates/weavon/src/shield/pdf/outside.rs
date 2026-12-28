//! The bytes of a file outside its objects.

use weavon_cos::{is_delimiter, is_whitespace};

use super::object::{Lexer, Object};
use super::{CommentLines, Document, find_from};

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
        && after.first().is_some_and(|&b| is_whitespace(b))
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
            .is_some_and(|&b| is_whitespace(b) || is_delimiter(b))
    {
        let mut lexer = Lexer::new(bytes, at + 7, max_depth);
        if matches!(lexer.object(), Some(Object::Dict(_))) {
            return Some(lexer.tokens.pos);
        }
    }
    if let Some(after) = rest.strip_prefix(b"startxref")
        && after.first().is_some_and(|&b| is_whitespace(b))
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
