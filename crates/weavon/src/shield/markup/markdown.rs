use weavon_ast::SortCold as _;

use crate::shield::cache::Cache;
use crate::shield::rules;
use crate::shield::{Sink, Site, intent};

use super::{VisibleBlock, check_url, decode_entities, html, lines_with_offsets, mask};

pub(crate) fn scan(sink: &mut Sink<'_>, text: &str, base: &Site) {
    let code = code_ranges(text, metadata_end(text).unwrap_or(0));
    for &(start, end) in &code {
        if let Some(code_text) = text.get(start..end) {
            let site = base.sub(start, end);
            if !intent::opens_fence(code_text) && is_paragraph(text, start, end) {
                sink.visible_text(&site, code_text);
            } else {
                sink.code_text(&site, code_text);
            }
        }
    }
    let masked = mask(text, &code);
    let mut hidden = Vec::new();
    if let Some(end) = metadata_end(&masked) {
        hidden.push((0, end));
        if let Some(block) = masked.get(..end) {
            sink.hidden_text(rules::MD_HIDDEN, &base.sub(0, end), block);
        }
    }
    definitions(sink, &masked, base, &mut hidden);
    links(sink, &masked, base, &mut hidden);
    let rest = mask(&masked, &hidden);
    html::scan(sink, &rest, html::Mode::Markdown, None, base);
}

/// Tells if blank lines, or the ends of the text, are around a range.
fn is_paragraph(text: &str, start: usize, end: usize) -> bool {
    let before = text.get(..start).unwrap_or("");
    let after = text.get(end..).unwrap_or("");
    let (above, below) = (before.trim_end().len(), after.trim_start().len());
    let blank = |gap: Option<&str>| gap.unwrap_or("").matches('\n').count() > 1;
    (above == 0 || blank(before.get(above..)))
        && (below == 0 || blank(after.get(..after.len() - below)))
}

pub(super) fn text(
    sink: &mut Sink<'_>,
    base: &Site,
    block: &mut VisibleBlock,
    start: usize,
    raw: &str,
) {
    let decoded = decode_entities(raw);
    if decoded != raw {
        sink.unicode_decoded(&base.sub(start, start + raw.len()), &decoded);
    }
    let mut offset = start;
    for line in raw.split_inclusive('\n') {
        if line.trim().is_empty() {
            block.flush(sink, base);
        } else {
            block.push(offset, offset + line.len(), &decode_entities(line));
        }
        offset += line.len();
    }
}

/// Returns the code blocks and code spans. A backtick or a fence line in
/// the metadata block, which ends at `metadata`, or in an HTML comment does
/// not open code (CommonMark 0.31, clauses 4.5, 4.6 and 6.1).
fn code_ranges(text: &str, metadata: usize) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut fence: Option<(usize, char, usize)> = None;
    let mut outside = Vec::new();
    let mut outside_start = metadata;
    let mut comment = false;
    for (offset, line) in lines_with_offsets(text) {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let content = line.get(indent..).unwrap_or("").trim_end();
        if offset < metadata {
            continue;
        }
        if fence.is_none() {
            if comment {
                comment = !content.contains("-->");
                if !comment {
                    outside_start = offset + line.len();
                }
                continue;
            }
            if indent <= 3
                && let Some(rest) = content.strip_prefix("<!--")
            {
                outside.push((outside_start, offset));
                comment = !rest.contains("-->");
                if !comment {
                    outside_start = offset + line.len();
                }
                continue;
            }
        }
        let marker = content.chars().next().filter(|&c| c == '`' || c == '~');
        let run = marker.map_or(0, |c| content.chars().take_while(|&d| d == c).count());
        match fence {
            Some((start, c, length)) => {
                if marker == Some(c) && run >= length && content.chars().all(|d| d == c) {
                    ranges.push((start, offset + line.len()));
                    outside_start = offset + line.len();
                    fence = None;
                }
            }
            None => {
                let info = content.get(run..).unwrap_or("");
                if let Some(c) = marker
                    && indent <= 3
                    && run >= 3
                    && !(c == '`' && info.contains('`'))
                {
                    outside.push((outside_start, offset));
                    fence = Some((offset, c, run));
                }
            }
        }
    }
    match fence {
        Some((start, _, _)) => ranges.push((start, text.len())),
        None if !comment => outside.push((outside_start, text.len())),
        None => {}
    }
    for (start, end) in outside {
        code_spans(text, start, end, &mut ranges);
    }
    ranges.sort_cold();
    ranges
}

/// A run of backticks, and the end of the next run of the same length in the
/// paragraph.
struct BacktickRun {
    start: usize,
    end: usize,
    close: Option<usize>,
}

fn code_spans(text: &str, start: usize, end: usize, ranges: &mut Vec<(usize, usize)>) {
    let bytes = text.as_bytes();
    let mut at = start;
    let mut comment_close = 0;
    let mut para_limit = 0usize;
    let mut runs: Vec<BacktickRun> = Vec::new();
    while at < end {
        if bytes
            .get(at..end)
            .is_some_and(|rest| rest.starts_with(b"<!--"))
        {
            let body = text.get(at + 4..end).unwrap_or("");
            if body.starts_with('>') {
                at += 5;
            } else if body.starts_with("->") {
                at += 6;
            } else {
                if comment_close < at + 4 {
                    comment_close = body.find("-->").map_or(usize::MAX, |off| at + 4 + off);
                }
                at = if comment_close == usize::MAX {
                    at + 4
                } else {
                    comment_close + 3
                };
            }
            continue;
        }
        if bytes.get(at) != Some(&b'`') {
            at += 1;
            continue;
        }
        if at >= para_limit {
            para_limit = text
                .get(at..end)
                .and_then(|rest| rest.find("\n\n"))
                .map_or(end, |blank| at + blank);
            runs = backtick_runs(bytes, at, para_limit);
        }
        while runs.last().is_some_and(|run| run.start < at) {
            runs.pop();
        }
        let Some(run) = runs.pop() else {
            at = para_limit;
            continue;
        };
        at = match run.close {
            Some(close) => {
                ranges.push((run.start, close));
                close
            }
            None => run.end,
        };
    }
}

/// Returns the backtick runs of a paragraph, the last one first.
fn backtick_runs(bytes: &[u8], from: usize, limit: usize) -> Vec<BacktickRun> {
    let mut runs = Vec::new();
    let mut next_end: Vec<Option<usize>> = Vec::new();
    let mut end = limit;
    while end > from {
        let mut start = end;
        while start > from && bytes.get(start - 1) == Some(&b'`') {
            start -= 1;
        }
        let length = end - start;
        if length == 0 {
            end -= 1;
            continue;
        }
        if next_end.len() <= length {
            next_end.resize(length + 1, None);
        }
        runs.push(BacktickRun {
            start,
            end,
            close: next_end.get_mut(length).and_then(|next| next.replace(end)),
        });
        end = start;
    }
    runs
}

fn metadata_end(text: &str) -> Option<usize> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut offset = text.len() - rest.len();
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return Some(offset);
        }
    }
    None
}

fn label_key(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Returns the labels that an image uses, as in `![alt][label]`,
/// `![label][]` and `![label]`.
fn image_labels(text: &str) -> Cache<()> {
    let bytes = text.as_bytes();
    let (mut alts, mut references) = (Closers::default(), Closers::default());
    let mut labels = Cache::default();
    for (at, _) in text.match_indices("![") {
        let Some(alt_end) = alts
            .find(bytes, at + 2, b"]\n")
            .filter(|&end| bytes.get(end) == Some(&b']'))
        else {
            continue;
        };
        let alt = text.get(at + 2..alt_end).unwrap_or("");
        let reference = (bytes.get(alt_end + 1) == Some(&b'['))
            .then(|| references.find(bytes, alt_end + 2, b"]\n"))
            .flatten()
            .filter(|&end| bytes.get(end) == Some(&b']'))
            .and_then(|end| text.get(alt_end + 2..end))
            .filter(|reference| !reference.trim().is_empty());
        labels.insert(&label_key(reference.unwrap_or(alt)), ());
    }
    labels
}

fn definitions(sink: &mut Sink<'_>, text: &str, base: &Site, hidden: &mut Vec<(usize, usize)>) {
    let images = image_labels(text);
    let bytes = text.as_bytes();
    let mut skip_until = 0usize;
    for (offset, line) in lines_with_offsets(text) {
        if offset < skip_until {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let Some(rest) = line.get(indent..).and_then(|rest| rest.strip_prefix('[')) else {
            continue;
        };
        if indent > 3 {
            continue;
        }
        let Some(label_end) = rest.find("]:") else {
            continue;
        };
        let label = rest.get(..label_end).unwrap_or("");
        if label.trim().is_empty() || label.contains(['[', ']']) {
            continue;
        }
        let colon_end = offset + indent + 1 + label_end + 2;
        let Some((dest_start, dest_end, after_dest)) = parse_def_destination(text, colon_end)
        else {
            continue;
        };
        let (title_end, line_ok) = parse_def_title(text, after_dest);
        let Some(end) = title_end.or_else(|| line_ok.then_some(after_dest)) else {
            continue;
        };
        let def_end = end.min(bytes.len());
        let def_text = text.get(offset..def_end).unwrap_or("").trim();
        let site = base.sub(offset, def_end);
        sink.hidden_text(rules::MD_HIDDEN, &site, def_text);
        let destination = text.get(dest_start..dest_end).unwrap_or("");
        check_url(
            sink,
            &site,
            destination,
            "address of a Markdown link reference",
            images.get(&label_key(label)).is_some(),
        );
        hidden.push((offset, def_end));
        skip_until = def_end;
    }
}

fn skip_hspace(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    at
}

fn skip_one_newline(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at) {
        Some(b'\r') if bytes.get(at + 1) == Some(&b'\n') => Some(at + 2),
        Some(b'\n' | b'\r') => Some(at + 1),
        _ => None,
    }
}

fn at_line_end(bytes: &[u8], at: usize) -> bool {
    matches!(bytes.get(at), None | Some(b'\n' | b'\r'))
}

fn parse_def_destination(text: &str, start: usize) -> Option<(usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut at = skip_hspace(bytes, start);
    if let Some(next_line) = skip_one_newline(bytes, at) {
        at = skip_hspace(bytes, next_line);
    }
    if bytes.get(at) == Some(&b'<') {
        let mut cursor = at + 1;
        while let Some(&b) = bytes.get(cursor) {
            match b {
                b'\\' => cursor = (cursor + 2).min(bytes.len()),
                b'>' => return Some((at + 1, cursor, cursor + 1)),
                b'\n' | b'\r' | b'<' => return None,
                _ => cursor += 1,
            }
        }
        return None;
    }
    let mut cursor = at;
    while let Some(&b) = bytes.get(cursor) {
        if b <= b' ' || b == 0x7F {
            break;
        }
        cursor += 1;
    }
    (cursor > at).then_some((at, cursor, cursor))
}

fn parse_def_title(text: &str, after_dest: usize) -> (Option<usize>, bool) {
    let bytes = text.as_bytes();
    let same_line_after_space = skip_hspace(bytes, after_dest);
    let dest_ends_line = at_line_end(bytes, same_line_after_space);
    let title_start = if dest_ends_line {
        match skip_one_newline(bytes, same_line_after_space) {
            Some(next_line) => skip_hspace(bytes, next_line),
            None => return (None, true),
        }
    } else if same_line_after_space > after_dest {
        same_line_after_space
    } else {
        return (None, false);
    };
    let close = match bytes.get(title_start) {
        Some(b'"') => b'"',
        Some(b'\'') => b'\'',
        Some(b'(') => b')',
        _ => return (None, dest_ends_line),
    };
    let mut cursor = title_start + 1;
    let mut blank_run = 0u8;
    while let Some(&b) = bytes.get(cursor) {
        if b == b'\\' {
            blank_run = 0;
            cursor = (cursor + 2).min(bytes.len());
            continue;
        }
        if b == close {
            let after_title = skip_hspace(bytes, cursor + 1);
            if at_line_end(bytes, after_title) {
                return (Some(cursor + 1), true);
            }
            return (None, dest_ends_line);
        }
        if b == b'\n' {
            blank_run += 1;
            if blank_run >= 2 {
                return (None, dest_ends_line);
            }
        } else if !matches!(b, b' ' | b'\t' | b'\r') {
            blank_run = 0;
        }
        cursor += 1;
    }
    (None, dest_ends_line)
}

struct Inline {
    destination: (usize, usize),
    title: Option<(usize, usize)>,
    end: usize,
}

fn links(sink: &mut Sink<'_>, text: &str, base: &Site, hidden: &mut Vec<(usize, usize)>) {
    let opens = bracket_pairs(text);
    let mut closers = Closers::default();
    let mut at = 0;
    while let Some(offset) = text.get(at..).and_then(|rest| rest.find("](")) {
        let close = at + offset;
        at = close + 2;
        let Some(&(_, open)) = opens
            .binary_search_by_key(&close, |&(close, _)| close)
            .ok()
            .and_then(|pair| opens.get(pair))
        else {
            continue;
        };
        let Some(inline) = parse_inline(text, close + 2, &mut closers) else {
            continue;
        };
        at = inline.end;
        let image = open > 0 && text.as_bytes().get(open - 1) == Some(&b'!');
        let (dest_start, dest_end) = inline.destination;
        let destination = text.get(dest_start..dest_end).unwrap_or("");
        let dest_site = base.sub(dest_start, dest_end);
        if image {
            if let Some(alt) = text.get(open + 1..close) {
                sink.hidden_text(rules::MD_ATTR, &base.sub(open + 1, close), alt);
            }
            check_url(
                sink,
                &dest_site,
                destination,
                "address of a Markdown image",
                true,
            );
            let sentence = text
                .get(..open - 1)
                .and_then(|before| before.rsplit(['.', '!', '?', '\n']).next())
                .unwrap_or("");
            crate::shield::intent::image_request(
                sink,
                &base.sub(open - 1 - sentence.len(), inline.end),
                sentence,
                destination,
            );
            hidden.push((open - 1, inline.end));
        } else {
            check_url(
                sink,
                &dest_site,
                destination,
                "address of a Markdown link",
                false,
            );
            hidden.push((close + 1, inline.end));
        }
        if let Some((start, end)) = inline.title
            && let Some(title) = text.get(start..end)
        {
            sink.hidden_text(rules::MD_ATTR, &base.sub(start, end), title);
        }
    }
}

/// Returns each `]` in the order of the text, with the `[` that it closes. A
/// blank line closes each open bracket, because a link text cannot span
/// paragraphs.
fn bracket_pairs(text: &str) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut open = Vec::new();
    let mut blank = true;
    for (index, c) in text.char_indices() {
        match c {
            '[' => open.push(index),
            ']' => {
                if let Some(start) = open.pop() {
                    pairs.push((index, start));
                }
            }
            '\n' if blank => open.clear(),
            _ => {}
        }
        if c == '\n' {
            blank = true;
        } else if !c.is_whitespace() {
            blank = false;
        }
    }
    pairs
}

/// The result of the last search for each closing byte of a link title or
/// a link destination. The searches start at increasing offsets, so a
/// search that starts before the last result can reuse it.
#[derive(Default)]
struct Closers {
    last: Vec<(&'static [u8], usize, Option<usize>)>,
}

impl Closers {
    fn find(&mut self, bytes: &[u8], from: usize, needles: &'static [u8]) -> Option<usize> {
        let slot = self.last.iter().position(|last| last.0 == needles);
        let (limit, beyond) = match slot.and_then(|slot| self.last.get(slot)) {
            Some(&(_, start, found))
                if start <= from && found.is_none_or(|found| found >= from) =>
            {
                return found;
            }
            Some(&(_, start, found)) if from < start => (start, found),
            _ => (bytes.len(), None),
        };
        let mut at = from;
        let found = loop {
            match bytes.get(at) {
                _ if at >= limit => break beyond,
                None => break None,
                Some(b'\\') => at += 2,
                Some(byte) if needles.contains(byte) => break Some(at),
                Some(_) => at += 1,
            }
        };
        match slot.and_then(|slot| self.last.get_mut(slot)) {
            Some(last) => *last = (needles, from, found),
            None => self.last.push((needles, from, found)),
        }
        found
    }
}

const MAX_DESTINATION_PARENTHESES: usize = 32;

fn parse_inline(text: &str, from: usize, closers: &mut Closers) -> Option<Inline> {
    let bytes = text.as_bytes();
    let skip = |mut at: usize| {
        while bytes
            .get(at)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            at += 1;
        }
        at
    };
    let start = skip(from);
    let (destination, mut at) = if bytes.get(start) == Some(&b'<') {
        let end = closers.find(bytes, start + 1, b">\n")?;
        if bytes.get(end) != Some(&b'>') {
            return None;
        }
        ((start + 1, end), end + 1)
    } else {
        let mut depth = 0usize;
        let mut end = start;
        while let Some(&b) = bytes.get(end) {
            match b {
                b'(' if depth == MAX_DESTINATION_PARENTHESES => return None,
                b'(' => depth += 1,
                b'\\' => end += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                b' ' | b'\t' | b'\n' | b'\r' => break,
                _ => {}
            }
            end += 1;
        }
        ((start, end), end)
    };
    at = skip(at);
    let mut title = None;
    if let Some(&quote) = bytes.get(at).filter(|b| matches!(b, b'"' | b'\'' | b'(')) {
        let closer: &'static [u8] = match quote {
            b'(' => b")",
            b'"' => b"\"",
            _ => b"'",
        };
        let body = at + 1;
        let end = closers.find(bytes, body, closer)?;
        title = Some((body, end));
        at = skip(end + 1);
    }
    (bytes.get(at) == Some(&b')')).then_some(Inline {
        destination,
        title,
        end: at + 1,
    })
}
