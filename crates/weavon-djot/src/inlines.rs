use std::vec::Drain;

use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Format, Inline, MathType, QuoteType, SortCold as _, Target};
use weavon_core::shared::PushCold as _;
use weavon_core::shared::emoji_from_alias;

use crate::{attrs, depth_error, heading_text};

mod positions;
pub(crate) use positions::{Positions, is_position, position_key, position_text, wrapper_key};

pub(crate) const REFERENCE: &str = "\0djot-reference";
pub(crate) const NOTE: &str = "\0djot-note";

const MAX_RESERVED_TOKENS: usize = 1024;

#[derive(Clone, Copy)]
struct Opening {
    index: usize,
    slot: usize,
    previous: Option<usize>,
    start: usize,
}

struct Token {
    node: Inline,
    start: usize,
    end: usize,
}

struct Scan<'a> {
    source: &'a str,
    nodes: Vec<Token>,
    positions: Option<&'a Positions<'a>>,
    cursor: usize,
    open: Vec<Opening>,
    tops: [Option<usize>; 20],
    ticks: Option<Vec<(usize, usize)>>,
    parens: Option<Vec<(usize, usize)>>,
    limit: usize,
}

#[derive(Clone, Copy)]
struct At<'a> {
    pos: usize,
    text: &'a str,
    c: char,
    after: &'a str,
    next: Option<char>,
}

fn pos_get(map: &[(usize, usize)], key: usize) -> Option<usize> {
    let idx = map.binary_search_by_key(&key, |&(k, _)| k).ok()?;
    Some(map[idx].1)
}

pub(crate) fn parse(
    source: &str,
    limit: usize,
    positions: Option<&Positions<'_>>,
) -> Result<Vec<Inline>> {
    let mut scan = Scan {
        source,
        positions,
        cursor: 0,
        nodes: Vec::with_capacity((source.len() / 4 + 2).min(MAX_RESERVED_TOKENS)),
        open: Vec::new(),
        tops: [None; 20],
        ticks: None,
        parens: None,
        limit,
    };
    scan.run()?;
    Ok(collect(scan.nodes.drain(..), positions))
}

impl Scan<'_> {
    fn literal(&mut self, text: impl AsRef<str>) {
        self.literal_str(text.as_ref());
    }

    #[inline(never)]
    fn literal_str(&mut self, text: &str) {
        self.emit(
            Inline::Str(weavon_core::shared::text_from(text)),
            self.cursor,
        );
    }

    fn emit(&mut self, node: Inline, start: usize) {
        self.nodes.push(Token {
            node,
            start,
            end: usize::MAX,
        });
    }

    fn trim_space(&mut self) {
        while self
            .nodes
            .last()
            .is_some_and(|last| matches!(last.node, Inline::Space))
        {
            self.nodes.pop();
        }
    }

    fn finish(&mut self, end: usize) {
        if let Some(node) = self.nodes.last_mut()
            && node.end == usize::MAX
        {
            node.end = end;
        }
    }

    fn push(&mut self, slot: usize, start: usize, literal: &str) -> Result<()> {
        if self.open.len() >= self.limit {
            return Err(depth_error());
        }
        let index = self.nodes.len();
        self.literal(literal);
        let previous = self.tops[slot].replace(self.open.len());
        self.open.push(Opening {
            index,
            slot,
            previous,
            start,
        });
        Ok(())
    }

    fn pop(&mut self, index: usize) -> Option<(Opening, Vec<Inline>)> {
        let opening = *self.open.get(index)?;
        while self.open.len() > index {
            let item = self.open.pop()?;
            *self.tops.at_mut(item.slot) = item.previous;
        }
        let children = collect(self.nodes.drain(opening.index + 1..), self.positions);
        self.nodes.pop();
        Some((opening, children))
    }

    fn run(&mut self) -> Result<()> {
        let bytes = self.source.as_bytes();
        let mut pos = 0;
        while let Some(&byte) = bytes.get(pos) {
            self.finish(pos);
            self.cursor = pos;
            if !SPECIAL[usize::from(byte)] {
                let rest = bytes.get(pos..).unwrap_or_default();
                let width = rest
                    .iter()
                    .position(|&byte| SPECIAL[usize::from(byte)])
                    .unwrap_or(rest.len());
                self.literal(self.source.get(pos..pos + width).unwrap_or_default());
                pos += width;
                continue;
            }
            if matches!(byte, b' ' | b'\t') {
                pos = self.space_at(pos);
                continue;
            }
            let text = self.source.get(pos..).unwrap_or_default();
            let after = text.get(1..).unwrap_or_default();
            let at = At {
                pos,
                text,
                c: char::from(byte),
                after,
                next: after.chars().next(),
            };
            let next = match byte {
                b'\\' => self.line_break_or_escape_at(at),
                b'`' | b'$' => self.verbatim_at(at),
                b'[' | b'!' => self.open_bracket_at(at)?,
                b']' => self.close_bracket_at(at),
                b'{' => self.brace_at(at)?,
                b'<' => self.autolink_at(at),
                b':' => self.symbol_at(at),
                _ => self.delimiter_at(at)?,
            };
            pos = match next {
                Some(next) => next,
                None => self.plain_char_at(at),
            };
        }
        self.finish(pos);
        Ok(())
    }

    fn space_at(&mut self, pos: usize) -> usize {
        let plain = self.positions.is_none();
        if let Some(last) = self.nodes.last_mut()
            && (matches!(last.node, Inline::Space)
                || plain && matches!(last.node, Inline::LineBreak | Inline::SoftBreak))
        {
            last.end = usize::MAX;
        } else {
            self.emit(Inline::Space, self.cursor);
        }
        let rest = self.source.as_bytes().get(pos..).unwrap_or_default();
        pos + rest
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count()
    }

    fn before(&self, pos: usize) -> Option<char> {
        weavon_core::shared::str_to(self.source, pos)
            .chars()
            .next_back()
    }

    fn line_break_or_escape_at(&mut self, at: At<'_>) -> Option<usize> {
        let At {
            pos, after, next, ..
        } = at;
        if next.is_some_and(|c| matches!(c, ' ' | '\t' | '\n')) {
            let rest = after.trim_start_matches([' ', '\t']);
            if let Some(rest) = rest.strip_prefix('\n') {
                if self.positions.is_none() {
                    self.trim_space();
                }
                self.emit(Inline::LineBreak, self.cursor);
                return Some(self.source.len() - rest.len());
            }
        }
        if let Some(escaped) = next {
            let node = match escaped {
                ' ' => Some(Inline::Str(weavon_core::shared::text_from("\u{a0}"))),
                c if c.is_ascii_punctuation() => {
                    Some(Inline::Str(weavon_core::shared::text_owned(c.to_string())))
                }
                _ => None,
            };
            if let Some(node) = node {
                self.emit(node, self.cursor);
                return Some(pos + 1 + escaped.len_utf8());
            }
        }
        None
    }

    fn verbatim_at(&mut self, at: At<'_>) -> Option<usize> {
        let At {
            mut pos, text, c, ..
        } = at;
        let dollars = if text.starts_with("$$`") {
            2
        } else if text.starts_with("$`") {
            1
        } else {
            0
        };
        if c != '`' && dollars == 0 {
            return None;
        }
        let start = pos + dollars;
        let width = weavon_core::shared::str_from(self.source, start)
            .bytes()
            .take_while(|b| *b == b'`')
            .count();
        let source = self.source;
        let ticks = self.ticks.get_or_insert_with(|| code_spans(source));
        let close = pos_get(ticks, start);
        let end = close.unwrap_or(self.source.len());
        let payload = weavon_core::shared::str_range(self.source, start + width, end);
        let payload = if payload.starts_with(' ')
            && payload.ends_with(' ')
            && payload.len() >= 2
            && (payload.trim_matches(' ').starts_with('`')
                || payload.trim_matches(' ').ends_with('`'))
        {
            weavon_core::shared::str_range(payload, 1, payload.len() - 1)
        } else {
            payload
        };
        pos = close.map_or(end, |end| end + width);
        let node = if dollars > 0 {
            Inline::Math(
                if dollars == 1 {
                    MathType::InlineMath
                } else {
                    MathType::DisplayMath
                },
                weavon_core::shared::text_from(payload),
            )
        } else if let Some(raw) = weavon_core::shared::str_from(self.source, pos).strip_prefix("{=")
            && let Some((format, remainder)) =
                bounded_suffix(raw, '}', |c| c.is_whitespace() || c == '{')
            && !format.is_empty()
        {
            pos = self.source.len() - remainder.len();
            Inline::raw_inline(
                Format(weavon_core::shared::text_from(format)),
                weavon_core::shared::text_from(payload),
            )
        } else {
            Inline::code(Attr::default(), weavon_core::shared::text_from(payload))
        };
        self.emit(node, self.cursor);
        Some(pos)
    }

    fn open_bracket_at(&mut self, at: At<'_>) -> Result<Option<usize>> {
        let At { pos, text, c, .. } = at;
        if c != '[' && !text.starts_with("![") {
            return Ok(None);
        }
        let image = c == '!';
        let width = if image { 2 } else { 1 };
        self.push(
            if image { 17 } else { 16 },
            pos,
            weavon_core::shared::str_to(text, width),
        )?;
        Ok(Some(pos + width))
    }

    fn close_bracket_at(&mut self, at: At<'_>) -> Option<usize> {
        let At { pos, after, .. } = at;
        let index = self.tops[16].max(self.tops[17])?;
        let opening = self.open.copy_at(index);
        let label_start = opening.start + if opening.slot == 17 { 2 } else { 1 };
        let label = weavon_core::shared::str_range(self.source, label_start, pos);
        if label.starts_with('^')
            && !weavon_core::shared::str_from(label, 1)
                .contains(|c: char| c.is_whitespace() || matches!(c, '[' | ']'))
        {
            self.pop(index);
            self.emit(
                Inline::raw_inline(
                    Format(weavon_core::shared::text_from(NOTE)),
                    weavon_core::shared::text_from(weavon_core::shared::str_from(label, 1)),
                ),
                opening.start,
            );
        } else if after.starts_with('(')
            && let Some(end) = {
                let source = self.source;
                let parens = self.parens.get_or_insert_with(|| parentheses(source));
                pos_get(parens, pos + 1)
            }
        {
            let url = destination(weavon_core::shared::str_range(self.source, pos + 2, end));
            if let Some((_, children)) = self.pop(index) {
                self.link(opening, children, url, None);
                return Some(end + 1);
            }
        } else if let Some((key, rest)) = after
            .strip_prefix('[')
            .and_then(|text| bounded_suffix(text, ']', |c| matches!(c, '[' | '\n')))
        {
            if let Some((_, children)) = self.pop(index) {
                let key = if key.is_empty() {
                    heading_text(&children)
                } else {
                    weavon_core::shared::text_from(key)
                };
                self.link(opening, children, String::new(), Some(key.into_string()));
                return Some(self.source.len() - rest.len());
            }
        } else if after.starts_with('{')
            && attrs::parse(after).is_some()
            && let Some((_, children)) = self.pop(index)
        {
            self.emit(Inline::span(Attr::default(), children), opening.start);
        } else {
            while self.open.len() > index {
                if let Some(item) = self.open.pop() {
                    *self.tops.at_mut(item.slot) = item.previous;
                }
            }
            self.literal("]");
        }
        Some(pos + 1)
    }

    fn brace_at(&mut self, at: At<'_>) -> Result<Option<usize>> {
        let At {
            pos, text, next, ..
        } = at;
        if let Some((attr, rest)) = attrs::parse(text) {
            self.apply_attribute(attr);
            return Ok(Some(self.source.len() - rest.len()));
        }
        if let Some(marker) = next.and_then(marker_slot) {
            let literal = match next {
                Some('\'') => "’",
                Some('"') => "“",
                _ => weavon_core::shared::str_to(text, 2),
            };
            self.push(explicit_slot(marker), pos, literal)?;
            return Ok(Some(pos + 2));
        }
        Ok(None)
    }

    fn delimiter_at(&mut self, at: At<'_>) -> Result<Option<usize>> {
        let At {
            pos, text, c, next, ..
        } = at;
        let Some(marker) = marker_slot(c) else {
            return Ok(None);
        };
        let prev = self.before(pos);
        let explicit_end = next == Some('}');
        let close = prev.is_some_and(|c| !c.is_whitespace())
            && !(c == '\'' && next.is_some_and(char::is_alphanumeric));
        let quote = matches!(c, '\'' | '"');
        let opening = if quote {
            // Pandoc does not close a quotation that has an open mark in it.
            let last = self.open.len().checked_sub(1);
            last.filter(|&i| {
                let slot = self.open.at(i).slot;
                slot == marker && (close || explicit_end)
                    || slot == explicit_slot(marker) && explicit_end
            })
        } else if explicit_end {
            self.tops.at(explicit_slot(marker)).or(self.tops[marker])
        } else if close {
            self.tops[marker].filter(|&i| self.open.at(i).start + 1 < pos)
        } else {
            None
        };
        if let Some(index) = opening
            && let Some((opening, children)) = self.pop(index)
        {
            self.emit(delimited(c, children), opening.start);
            return Ok(Some(pos + if explicit_end { 2 } else { 1 }));
        }
        let opens = match c {
            '"' => !explicit_end,
            '\'' => {
                !explicit_end
                    && prev.is_none_or(|c| {
                        c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '{')
                    })
            }
            _ => next.is_some_and(|c| !c.is_whitespace()),
        };
        if opens && !matches!(c, '+' | '=' | '-') {
            self.push(
                marker,
                pos,
                if c == '\'' {
                    "’"
                } else if c == '"' {
                    "“"
                } else {
                    weavon_core::shared::str_to(text, 1)
                },
            )?;
            return Ok(Some(pos + 1));
        }
        Ok(None)
    }

    fn autolink_at(&mut self, at: At<'_>) -> Option<usize> {
        let after = at.after;
        let (link, rest) = bounded_suffix(after, '>', |c| c.is_whitespace() || c == '<')?;
        let class = if link.split_once(':').is_some_and(|(scheme, _)| {
            !scheme.is_empty()
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        }) {
            "uri"
        } else if link
            .split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        {
            "email"
        } else {
            return None;
        };
        let target = if class == "email" {
            weavon_data::concat2("mailto:", link)
        } else {
            link.into()
        };
        self.emit(
            Inline::link(
                Attr::new("", vec![weavon_core::shared::text_from(class)], vec![]),
                vec![Inline::Str(weavon_core::shared::text_from(link))],
                Target::new(target, ""),
            ),
            self.cursor,
        );
        Some(self.source.len() - rest.len())
    }

    fn symbol_at(&mut self, at: At<'_>) -> Option<usize> {
        let after = at.after;
        let (name, rest) = bounded_suffix(after, ':', |c| {
            !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '+')
        })?;
        if name.is_empty() {
            return None;
        }
        let pos = self.source.len() - rest.len();
        let mut rest = rest;
        let mut attr = Attr::default();
        while let Some((next, tail)) = attrs::parse(rest) {
            attrs::merge(&mut attr, next);
            rest = tail;
        }
        let payload = if let Some(emoji) = emoji_from_alias(name) {
            attrs::merge(
                &mut attr,
                Attr::new(
                    "",
                    vec![weavon_core::shared::text_from("emoji")],
                    vec![(
                        weavon_core::shared::text_from("data-emoji"),
                        weavon_core::shared::text_from(name),
                    )],
                ),
            );
            emoji
        } else {
            attr.classes.push(weavon_core::shared::text_from("symbol"));
            name
        };
        self.emit(
            Inline::span(
                attr,
                vec![Inline::Str(weavon_core::shared::text_from(payload))],
            ),
            self.cursor,
        );
        self.finish(pos);
        Some(self.source.len() - rest.len())
    }

    fn plain_char_at(&mut self, at: At<'_>) -> usize {
        let At {
            pos,
            text,
            c,
            after,
            ..
        } = at;
        match c {
            '\n' => {
                if self.positions.is_none()
                    || !self.before(pos).is_some_and(|c| matches!(c, ' ' | '\t'))
                {
                    self.trim_space();
                }
                self.emit(Inline::SoftBreak, self.cursor);
                pos + c.len_utf8()
            }
            '\'' => {
                self.literal("’");
                pos + if after.starts_with('}') { 2 } else { 1 }
            }
            '"' => {
                self.literal(if after.starts_with('}') { "”" } else { "“" });
                pos + c.len_utf8()
            }
            '.' if text.starts_with("...") => {
                self.literal("…");
                pos + 3
            }
            '-' if text.starts_with("--") => {
                let count = text.bytes().take_while(|b| *b == b'-').count();
                let (em, en) = if count % 3 == 0 {
                    (count / 3, 0)
                } else if count % 2 == 0 {
                    (0, count / 2)
                } else if count % 3 == 2 {
                    ((count - 2) / 3, 1)
                } else {
                    ((count - 4) / 3, 2)
                };
                self.literal(weavon_data::concat2(&"—".repeat(em), &"–".repeat(en)));
                pos + count
            }
            _ => {
                self.literal(weavon_core::shared::str_to(text, 1));
                pos + 1
            }
        }
    }

    fn apply_attribute(&mut self, attr: Attr) {
        if let Some(opening) = self.open.last().copied()
            && opening.index + 1 == self.nodes.len()
        {
            if matches!(opening.slot, 16 | 17) {
                if let Some(last) = self.nodes.last_mut() {
                    last.end = usize::MAX;
                }
                return;
            }
            self.open.pop();
            *self.tops.at_mut(opening.slot) = opening.previous;
        }
        if attr.is_empty()
            || self
                .nodes
                .last()
                .is_some_and(|last| matches!(last.node, Inline::Space))
        {
            return;
        }
        if let Some(last) = self.nodes.pop() {
            let Token { node, start, end } = self.attribute_word(last);
            self.nodes.push(Token {
                node: attrs::inline(attr, node, self.positions.is_some_and(|p| p.exact)),
                start,
                end,
            });
        }
    }

    fn attribute_word(&mut self, last: Token) -> Token {
        if !matches!(last.node, Inline::Str(_)) {
            return last;
        }
        let floor = self.open.last().map_or(0, |opening| opening.index + 1);
        let len = self.nodes.len();
        let start = self
            .nodes
            .get(floor..)
            .unwrap_or_default()
            .iter()
            .rposition(|token| !matches!(token.node, Inline::Str(_)))
            .map_or(floor, |index| floor + index + 1);
        if start == len {
            return last;
        }
        let first = self.nodes.at(start).start;
        let mut text = String::new();
        for token in self.nodes.drain(start..).chain(std::iter::once(last)) {
            if let Inline::Str(s) = token.node {
                text.push_str(&s);
            }
        }
        Token {
            node: Inline::Str(weavon_core::shared::text_owned(text)),
            start: first,
            end: self.cursor,
        }
    }

    fn link(
        &mut self,
        opening: Opening,
        children: Vec<Inline>,
        url: String,
        reference: Option<String>,
    ) {
        let mut attr = Attr::default();
        if let Some(reference) = reference {
            attr.attributes.push((
                weavon_core::shared::text_from(REFERENCE),
                weavon_core::shared::text_owned(reference),
            ));
        }
        let target = Target::new(url, "");
        let node = if opening.slot == 17 {
            Inline::image(attr, children, target)
        } else {
            Inline::link(attr, children, target)
        };
        self.emit(node, opening.start);
    }
}

/// The bytes that can start more than plain text.
static SPECIAL: [bool; 256] = {
    let mut table = [false; 256];
    let mut bytes: &[u8] = b" \t\n\\`$[]!{}_*~^+=-<:'\".";
    while let [byte, rest @ ..] = bytes {
        table[*byte as usize] = true;
        bytes = rest;
    }
    table
};

fn marker_slot(marker: char) -> Option<usize> {
    Some(match marker {
        '_' => 0,
        '*' => 1,
        '~' => 2,
        '^' => 3,
        '+' => 4,
        '-' => 5,
        '=' => 6,
        '\'' => 7,
        '"' => 18,
        _ => return None,
    })
}

fn delimited(marker: char, children: Vec<Inline>) -> Inline {
    match marker {
        '_' => Inline::Emph(children),
        '*' => Inline::Strong(children),
        '~' => Inline::Subscript(children),
        '^' => Inline::Superscript(children),
        '\'' => Inline::Quoted(QuoteType::SingleQuote, children),
        '"' => Inline::Quoted(QuoteType::DoubleQuote, children),
        _ => {
            let class = match marker {
                '-' => "deleted",
                '+' => "inserted",
                _ => "mark",
            };
            Inline::span(
                Attr::new("", vec![weavon_core::shared::text_from(class)], vec![]),
                children,
            )
        }
    }
}

fn bounded_suffix(text: &str, close: char, invalid: impl Fn(char) -> bool) -> Option<(&str, &str)> {
    let end = text.find(|c| c == close || invalid(c))?;
    (weavon_core::shared::str_from(text, end).starts_with(close)).then(|| {
        (
            weavon_core::shared::str_to(text, end),
            weavon_core::shared::str_from(text, end + close.len_utf8()),
        )
    })
}

// Index the closing run of each backtick run once so unclosed runs do not rescan the input.
fn code_spans(source: &str) -> Vec<(usize, usize)> {
    let mut last: Vec<(usize, usize)> = Vec::new();
    let mut ticks: Vec<(usize, usize)> = Vec::new();
    let mut run_end = None;
    for (index, c) in source.char_indices().rev() {
        if c == '`' {
            run_end.get_or_insert(index + 1);
        } else if let Some(end) = run_end.take() {
            let start = index + c.len_utf8();
            let len = end - start;
            if let Some((_, prev)) = last.iter_mut().find(|(k, _)| *k == len) {
                ticks.push((start, *prev));
                *prev = start;
            } else {
                last.push((len, start));
            }
        }
    }
    if let Some(end) = run_end
        && let Some((_, prev)) = last.iter_mut().find(|(k, _)| *k == end)
    {
        ticks.push((0, *prev));
    }
    ticks.reverse();
    ticks
}

// Index matching link destinations once so unmatched openings do not rescan the input.
fn parentheses(source: &str) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut stack = Vec::new();
    let mut escaped = false;
    for (index, c) in source.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '(' {
            stack.push(index);
        } else if c == ')'
            && let Some(start) = stack.pop()
        {
            pairs.push((start, index));
        }
    }
    pairs.sort_cold_by_key(|&(k, _)| k);
    pairs
}

fn destination(text: &str) -> String {
    let mut url = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let c = if c == '\\' {
            let Some(escaped) = chars.next() else { break };
            escaped
        } else {
            c
        };
        if c != '\n' && !(c == '\r' && chars.peek() == Some(&'\n')) {
            url.push(c);
        }
    }
    url
}

fn collect(tokens: Drain<'_, Token>, positions: Option<&Positions<'_>>) -> Vec<Inline> {
    let mut out = Vec::<Inline>::with_capacity(tokens.len());
    // The plain nodes after `plain` in `out` share the range from `start` to `end`.
    let (mut plain, mut start, mut end) = (0, 0, 0);
    for token in tokens {
        if matches!(token.node, Inline::Str(_) | Inline::Space) {
            if plain == out.len() {
                start = token.start;
            }
            end = token.end;
            match (
                out.get_mut(plain..).unwrap_or_default().last_mut(),
                token.node,
            ) {
                (Some(Inline::Str(last)), Inline::Str(text)) => last.push_str_cold(&text),
                (_, node) => out.push(node),
            }
            continue;
        }
        place(out.get_mut(plain..), positions, start, end);
        match (out.last_mut(), token.node) {
            (Some(Inline::Emph(last)), Inline::Emph(nodes))
            | (Some(Inline::Strong(last)), Inline::Strong(nodes))
            | (Some(Inline::Subscript(last)), Inline::Subscript(nodes))
            | (Some(Inline::Superscript(last)), Inline::Superscript(nodes)) => {
                last.extend(nodes);
            }
            (_, node) => out.push(positioned(node, positions, token.start, token.end)),
        }
        plain = out.len();
    }
    place(out.get_mut(plain..), positions, start, end);
    out
}

fn place(
    nodes: Option<&mut [Inline]>,
    positions: Option<&Positions<'_>>,
    start: usize,
    end: usize,
) {
    if positions.is_some() {
        for node in nodes.unwrap_or_default() {
            *node = positioned(
                std::mem::replace(node, Inline::Space),
                positions,
                start,
                end,
            );
        }
    }
}

fn positioned(node: Inline, positions: Option<&Positions<'_>>, start: usize, end: usize) -> Inline {
    let Some(positions) = positions else {
        return node;
    };
    if matches!(&node, Inline::RawInline(b) if b.0.0 == NOTE) {
        return node;
    }
    let Some(pos) = positions.range(start, end) else {
        return node;
    };
    attrs::inline(
        Attr::new(
            "",
            vec![],
            vec![(
                weavon_core::shared::text_from(position_key(positions.exact)),
                weavon_core::shared::text_owned(pos),
            )],
        ),
        node,
        positions.exact,
    )
}

fn explicit_slot(marker: usize) -> usize {
    if marker == 18 { 19 } else { marker + 8 }
}
