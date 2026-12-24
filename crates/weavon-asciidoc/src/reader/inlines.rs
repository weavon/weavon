use std::cmp::Reverse;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Inline, Pandoc, QuoteType, Target};
use weavon_core::{Extension, shared};

use super::{State, attrs};
use weavon_core::shared::{PushCold as _, ascii_words_to_inlines as plain_text};

mod cost;
mod macros;

use super::trace::Word;
pub(super) use cost::block_cost;
use cost::inline_cost;
use macros::MACROS;
pub(super) use macros::image;

pub(super) const REFERENCE: &str = "asciidoc-reference";
pub(super) const NOTE: &str = "asciidoc-note";

const DELIMITERS: &[(&str, &str)] = &[
    ("+++", "+++"),
    ("++", "++"),
    ("+", "+"),
    ("**", "**"),
    ("*", "*"),
    ("__", "__"),
    ("_", "_"),
    ("``", "``"),
    ("`", "`"),
    ("##", "##"),
    ("#", "#"),
    ("~", "~"),
    ("^", "^"),
    ("\"`", "`\""),
    ("'`", "`'"),
    ("<<", ">>"),
];

// The scan adds offsets in descending order.
struct Positions<T>(Vec<(usize, T)>);

impl<T> Default for Positions<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Positions<T> {
    fn push(&mut self, offset: usize, value: T) {
        self.0.push((offset, value));
    }

    fn get(&self, offset: usize) -> Option<&T> {
        let index = self
            .0
            .binary_search_by_key(&Reverse(offset), |&(offset, _)| Reverse(offset))
            .ok()?;
        Some(&self.0[index].1)
    }
}

const ENDS_RUN: u8 = 1;
const DELIMITER: u8 = 2;
const INDEXED: u8 = 4;

static CLASSES: [u8; 256] = {
    let mut classes = [0; 256];
    let groups: [(&[u8], u8); 4] = [
        (b" \t\n\x0c\r", ENDS_RUN),
        (b"[{", ENDS_RUN | INDEXED),
        (b"\\&(=-.", ENDS_RUN),
        (b":@]}", INDEXED),
    ];
    let mut group = 0;
    while group < groups.len() {
        let (bytes, class) = groups[group];
        let mut i = 0;
        while i < bytes.len() {
            classes[bytes[i] as usize] = class;
            i += 1;
        }
        group += 1;
    }
    let mut kind = 0;
    while kind < DELIMITERS.len() {
        let (opener, closer) = DELIMITERS[kind];
        classes[opener.as_bytes()[0] as usize] = ENDS_RUN | DELIMITER;
        classes[closer.as_bytes()[0] as usize] = ENDS_RUN | DELIMITER;
        kind += 1;
    }
    classes
};

fn is(byte: u8, class: u8) -> bool {
    CLASSES[usize::from(byte)] & class != 0
}

fn begins(text: &str, mark: &str) -> bool {
    text.as_bytes().first() == mark.as_bytes().first() && text.starts_with(mark)
}

fn first_from(descending: &[usize], from: usize) -> Option<usize> {
    let count = descending.partition_point(|&offset| offset >= from);
    descending.get(..count)?.last().copied()
}

#[derive(Default)]
struct Index {
    closing: [Positions<usize>; DELIMITERS.len()],
    brackets: Positions<usize>,
    closers: Vec<usize>,
    attribute_ends: Positions<usize>,
    macros: Positions<(&'static str, usize)>,
    macro_or_address_starts: Vec<usize>,
}

impl Index {
    fn new(text: &str) -> Self {
        let mut index = Self::default();
        // Keep enough closing positions to skip matches that overlap the opener.
        let mut next = [[None; 4]; DELIMITERS.len()];
        let mut bracket_stack = Vec::new();
        let mut attribute_end = None;
        let bytes = text.as_bytes();
        for (offset, &byte) in bytes.iter().enumerate().rev() {
            if !is(byte, DELIMITER | INDEXED) {
                continue;
            }
            match byte {
                b':' => {
                    let macros = MACROS.iter().find_map(|&name| {
                        let start = (offset + 1).checked_sub(name.trim_end_matches('/').len())?;
                        let tail = weavon_core::shared::str_from(text, start);
                        tail.starts_with(name).then_some((start, name))
                    });
                    if let Some((start, name)) = macros {
                        index.macro_or_address_starts.push(start);
                        let tail = &bytes[offset + 1..];
                        if let Some(rel) = tail.iter().position(|&b| {
                            matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'[')
                        }) && tail[rel] == b'['
                        {
                            index.macros.push(start, (name, offset + 1 + rel));
                        }
                    }
                }
                b'@' => {
                    let local = weavon_core::shared::str_to(text, offset);
                    index
                        .macro_or_address_starts
                        .push(local.trim_end_matches(email_char).len());
                }
                b']' => {
                    bracket_stack.push(offset);
                    index.closers.push(offset);
                }
                b'}' => attribute_end = Some(offset),
                b'{' => {
                    if let Some(end) = attribute_end.take() {
                        index.attribute_ends.push(offset, end);
                    }
                }
                b'[' => {
                    if let Some(end) = bracket_stack.pop() {
                        index.brackets.push(offset, end);
                    }
                }
                _ => index.delimiter(text, offset, byte, &mut next),
            }
        }
        index
    }

    fn delimiter(
        &mut self,
        text: &str,
        offset: usize,
        byte: u8,
        next: &mut [[Option<usize>; 4]; DELIMITERS.len()],
    ) {
        let (head, tail) = text.split_at(offset);
        if head.ends_with('\\') && !head.ends_with("\\\\") {
            return;
        }
        let before = head.chars().next_back();
        for (kind, &(opener, delimiter)) in DELIMITERS.iter().enumerate() {
            let match_open = opener.as_bytes()[0] == byte;
            let match_close = delimiter.as_bytes()[0] == byte;
            if !match_open && !match_close {
                continue;
            }
            if match_open
                && tail.starts_with(opener)
                && let Some(end) = next
                    .copy_at(kind)
                    .iter()
                    .flatten()
                    .copied()
                    .find(|end| *end > offset + opener.len())
            {
                self.closing[kind].push(offset, end);
            }
            if !match_close || !tail.starts_with(delimiter) {
                continue;
            }
            let has_boundary = !weavon_core::shared::str_from(tail, delimiter.len())
                .starts_with(char::is_alphanumeric);
            if match delimiter.as_bytes() {
                b"+" => before != Some('+') && has_boundary,
                b"*" | b"_" | b"#" | b"`" => {
                    before.is_some_and(|ch| !ch.is_whitespace()) && has_boundary
                }
                _ => true,
            } {
                next[kind].rotate_right(1);
                next[kind][0] = Some(offset);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Cursor<'a> {
    i: usize,
    ch: char,
    tail: &'a str,
    before: Option<char>,
}

impl State<'_> {
    pub(super) fn inlines(&mut self, text: &str, depth: usize) -> Result<Vec<Inline>> {
        self.paragraph(text, depth, false)
    }

    fn attribute(&self, key: &str) -> Option<&str> {
        self.attributes
            .get(key)
            .map(String::as_str)
            .or_else(|| weavon_data::cold::lookup(weavon_data::cold::ASCIIDOC_ATTRS, key))
    }

    fn inline_range(
        &mut self,
        text: &str,
        index: &Index,
        start: usize,
        end: usize,
        depth: usize,
        hard: bool,
    ) -> Result<Vec<Inline>> {
        self.depth(depth)?;
        let mut output = Vec::with_capacity(((end - start) / 5).min(128));
        let mut i = start;
        let mut word = Word {
            step: start,
            ..Word::default()
        };
        let mut stop = start;
        while i < end {
            self.follow_word(
                &mut word,
                weavon_core::shared::str_to(text, end),
                &output,
                i,
            );
            if stop < i {
                stop = first_from(&index.macro_or_address_starts, i)
                    .unwrap_or(end)
                    .min(end);
            }
            let run = text.as_bytes().get(i..stop).map_or(0, |bytes| {
                let mark = bytes.iter().position(|&byte| is(byte, ENDS_RUN));
                mark.unwrap_or(bytes.len())
            });
            if run > 0 {
                push_text(
                    &mut output,
                    weavon_core::shared::str_range(text, i, i + run),
                );
                i += run;
                continue;
            }
            let tail = weavon_core::shared::str_range(text, i, end);
            let Some(ch) = tail.chars().next() else { break };
            let head = weavon_core::shared::str_range(text, start, i);
            let before = head.chars().next_back();
            if tail.starts_with("+\n")
                && match before {
                    None => self.context.compat_mode().is_compat(),
                    Some('+') => head.ends_with("\n+++"),
                    Some(ch) => ch.is_whitespace(),
                }
            {
                if matches!(output.last(), Some(Inline::Space | Inline::SoftBreak)) {
                    output.pop();
                }
                self.mark_break(weavon_core::shared::str_to(tail, 2));
                output.push(Inline::LineBreak);
                i += 2;
                continue;
            }
            if tail.starts_with(" -- ") {
                push_text(&mut output, "\u{2009}—\u{2009}");
                i += 4;
                continue;
            }
            let at = Cursor {
                i,
                ch,
                tail,
                before,
            };
            i = if let Some(next) = self.line_end(at, hard, &mut output) {
                next
            } else if let Some(next) = self.markup_at(text, index, at, end, depth, &mut output)? {
                next
            } else {
                let next = typography_at(at, &mut output);
                if let Some(link @ Inline::Link(_)) = output.last() {
                    self.mark_inline(link, weavon_core::shared::str_range(text, i, next));
                }
                next
            };
        }
        self.follow_word(
            &mut word,
            weavon_core::shared::str_to(text, end),
            &output,
            i,
        );
        if matches!(output.last(), Some(Inline::Space | Inline::SoftBreak)) {
            output.pop();
        }
        Ok(output)
    }

    fn line_end(&mut self, at: Cursor<'_>, hard: bool, output: &mut Vec<Inline>) -> Option<usize> {
        let Cursor {
            i,
            ch,
            tail,
            before,
        } = at;
        if ch == '\n' {
            let hard = hard || self.verse;
            let east_asian = self
                .options
                .extensions
                .contains(Extension::EastAsianLineBreaks)
                && before.is_some_and(wide)
                && weavon_core::shared::str_from(tail, 1)
                    .chars()
                    .next()
                    .is_some_and(wide);
            if matches!(output.last(), Some(Inline::Space)) {
                output.pop();
            }
            if hard {
                self.mark_break(weavon_core::shared::str_to(tail, 1));
            }
            if !east_asian || hard {
                output.push(if hard {
                    Inline::LineBreak
                } else {
                    Inline::SoftBreak
                });
            }
        } else if ch.is_ascii_whitespace() {
            if !matches!(
                output.last(),
                None | Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
            ) {
                output.push(Inline::Space);
            }
        } else {
            return None;
        }
        Some(i + ch.len_utf8())
    }

    fn markup_at(
        &mut self,
        text: &str,
        index: &Index,
        at: Cursor<'_>,
        end: usize,
        depth: usize,
        output: &mut Vec<Inline>,
    ) -> Result<Option<usize>> {
        let Cursor {
            i,
            ch,
            tail,
            before,
        } = at;
        if ch == '\\'
            && let Some(escaped) = weavon_core::shared::str_from(tail, 1)
                .chars()
                .next()
                .filter(|ch| {
                    matches!(
                        ch,
                        '*' | '_'
                            | '#'
                            | '['
                            | ']'
                            | '{'
                            | '}'
                            | '\\'
                            | '\''
                            | '"'
                            | '`'
                            | '+'
                            | '~'
                            | '^'
                            | '|'
                    )
                })
        {
            push_char(output, escaped);
            return Ok(Some(i + escaped.len_utf8() + ch.len_utf8()));
        }
        if ch == '{'
            && let Some(close) = index.attribute_ends.get(i).filter(|close| **close < end)
            && let Some(length) = self
                .attribute(weavon_core::shared::str_range(text, i + 1, *close))
                .map(str::len)
        {
            self.charge(length as u64)?;
            let value = self
                .attribute(weavon_core::shared::str_range(text, i + 1, *close))
                .unwrap_or_default();
            for ch in value.chars() {
                if ch == ' ' {
                    output.push(Inline::Space);
                } else {
                    push_char(output, ch);
                }
            }
            return Ok(Some(close + 1));
        }
        if ch == '&'
            && let Some((entity, length)) = entity(tail)
        {
            push_char(output, entity);
            return Ok(Some(i + length));
        }
        if ch == '<'
            && let Some((url, length)) = angle_link(tail)
        {
            self.mark(NodeKind::Link, weavon_core::shared::str_to(tail, length));
            output.push(auto_link(url));
            return Ok(Some(i + length));
        }
        if ch == '['
            && tail.starts_with("[[")
            && let Some(close) = index
                .brackets
                .get(i)
                .or_else(|| {
                    let nested = index.brackets.get(i + 1)?;
                    weavon_core::shared::str_range(text, i, end)
                        .starts_with("[[[")
                        .then_some(nested)
                })
                .filter(|close| **close < end)
            && let Some(value) =
                weavon_core::shared::str_range(text, i + 2, *close).strip_suffix(']')
        {
            let (id, label) = value.split_once(',').unwrap_or((value, value));
            self.anchor_label(id, label, depth)?;
            self.mark(
                NodeKind::Span,
                weavon_core::shared::str_range(text, i, *close + 1),
            );
            output.push(Inline::span(Attr::new(id, vec![], vec![]), vec![]));
            return Ok(Some(close + 1));
        }
        let found = if ch.is_ascii_alphabetic() {
            self.inline_macro(text, index, i, end, depth)?
        } else if ch == '[' || u8::try_from(ch).is_ok_and(|byte| is(byte, DELIMITER)) {
            self.delimited(text, index, i, end, depth, before)?
        } else {
            None
        };
        Ok(found.map(|(next, inlines)| {
            push_merged(output, inlines);
            next
        }))
    }

    fn delimited(
        &mut self,
        text: &str,
        index: &Index,
        start: usize,
        end: usize,
        depth: usize,
        before: Option<char>,
    ) -> Result<Option<(usize, Vec<Inline>)>> {
        let style = (weavon_core::shared::str_range(text, start, end).starts_with('['))
            .then(|| index.brackets.get(start).copied())
            .flatten()
            .filter(|close| {
                close + 1 < end
                    && weavon_core::shared::str_range(text, *close + 1, end)
                        .starts_with(['#', '_', '*', '`', '~', '^'])
            });
        let i = style.map_or(start, |close| close + 1);
        let tail = weavon_core::shared::str_range(text, i, end);
        for (kind, &(opener, delimiter)) in DELIMITERS.iter().enumerate() {
            if !begins(tail, opener) {
                continue;
            }
            let inner = i + opener.len();
            let Some(close) = index
                .closing
                .at(kind)
                .get(i)
                .copied()
                .filter(|close| *close > inner && *close + delimiter.len() <= end)
            else {
                continue;
            };
            let value = weavon_core::shared::str_range(text, inner, close);
            if value.starts_with(delimiter) && delimiter.starts_with(['*', '_', '#', '`']) {
                continue;
            }
            let spaced =
                value.starts_with(char::is_whitespace) || value.ends_with(char::is_whitespace);
            let constrained = weavon_ast::is_name!(delimiter, "*" | "_" | "#" | "`");
            if constrained && style.is_none() && before.is_some_and(char::is_alphanumeric)
                || spaced && constrained
                || value.starts_with(char::is_whitespace) && matches!(delimiter, "`\"" | "`'")
            {
                continue;
            }
            if delimiter == "+" {
                if before.is_some_and(|ch| ch.is_alphanumeric() || ch == '+')
                    || value.starts_with(char::is_whitespace)
                {
                    continue;
                }
                let after_run = value.trim_start_matches('+');
                if value.starts_with("++")
                    && (after_run.starts_with(char::is_whitespace) || after_run.contains('+'))
                    || value.contains('\n')
                {
                    continue;
                }
            }
            if matches!(delimiter, "~" | "^")
                && value.bytes().any(|byte| byte.is_ascii_whitespace())
            {
                continue;
            }
            let next = close + delimiter.len();
            let mode = self.context.compat_mode();
            let attributes = style.map(|close| {
                let mut parsed = attrs::Attributes::default();
                parsed.parse(weavon_core::shared::str_range(text, start + 1, close), mode);
                if !parsed.style().is_empty() {
                    parsed
                        .attr
                        .classes
                        .insert(0, weavon_core::shared::text_from(parsed.style()));
                }
                if delimiter.starts_with('#') && parsed.attr.classes.is_empty() {
                    parsed.add_classes("mark");
                }
                parsed.finish()
            });
            let wrapper = if delimiter.starts_with('#') {
                None
            } else {
                attributes.clone()
            };
            let nodes = weavon_ast::match_name! { delimiter,
                "+" | "++" => plain_text(value),
                "+++" => html_inlines(self.html(value, depth, true)?),
                "`" | "``" => {
                    let mono = self.start_mono();
                    let parsed = self.inline_range(text, index, inner, close, depth + 1, false)?;
                    let whole = matches!(*parsed, [Inline::Str(_)]);
                    self.end_mono(mono, whole.then_some(weavon_core::shared::str_range(text, i, next)));
                    monospace(parsed)
                },
                ">>" => {
                    let link = match value.split_once(',') {
                        Some((id, "")) => link(id, Vec::new()),
                        Some((id, label)) => self.xref(id, label, depth + 1)?,
                        None => self.xref(value, "", depth + 1)?,
                    };
                    self.mark(NodeKind::Link, weavon_core::shared::str_range(text, i, next));
                    vec![link]
                },
                _ => {
                    let contents =
                        self.inline_range(text, index, inner, close, depth + 1, false)?;
                    let node = match delimiter {
                        "*" | "**" => Inline::Strong(contents),
                        "_" | "__" => Inline::Emph(contents),
                        "~" => Inline::Subscript(contents),
                        "^" => Inline::Superscript(contents),
                        "`\"" => Inline::Quoted(QuoteType::DoubleQuote, contents),
                        "`'" => Inline::Quoted(QuoteType::SingleQuote, contents),
                        _ => Inline::span(
                            attributes.unwrap_or_else(|| attrs::classed("mark")),
                            contents,
                        ),
                    };
                    self.mark_inline(&node, weavon_core::shared::str_range(text, i, next));
                    vec![node]
                }
            };
            let mut nodes = if let Some(mut wrapper) = wrapper {
                wrapper.attributes.insert_at(
                    0,
                    (
                        weavon_core::shared::text_from("wrapper"),
                        weavon_core::shared::text_from("1"),
                    ),
                );
                self.mark(
                    NodeKind::Span,
                    weavon_core::shared::str_range(text, start, next),
                );
                vec![Inline::span(wrapper, nodes)]
            } else {
                nodes
            };
            if delimiter == "+"
                && value.ends_with(char::is_whitespace)
                && !weavon_core::shared::str_range(text, next, end).starts_with(char::is_whitespace)
            {
                nodes.push(Inline::Space);
            }
            return Ok(Some((next, nodes)));
        }
        Ok(None)
    }

    pub(super) fn paragraph(
        &mut self,
        text: &str,
        depth: usize,
        hard: bool,
    ) -> Result<Vec<Inline>> {
        let text = text.trim();
        if !hard
            && !self.verse
            && self.trace.is_none()
            && !self
                .options
                .extensions
                .contains(Extension::EastAsianLineBreaks)
            && let Some(inlines) = plain_paragraph(text)
        {
            self.depth(depth)?;
            return Ok(inlines);
        }
        self.inline_range(text, &Index::new(text), 0, text.len(), depth, hard)
    }

    pub(super) fn resolve(&mut self, document: &mut Pandoc) -> Result<()> {
        let headings = std::mem::take(&mut self.headings);
        let mut stack = Vec::new();
        let mut order = Vec::new();
        for (index, (level, ..)) in headings.iter().enumerate() {
            while stack.last().is_some_and(|(previous, _)| previous >= level) {
                if let Some((_, previous)) = stack.pop() {
                    order.push(previous);
                }
            }
            stack.push((*level, index));
        }
        order.extend(stack.into_iter().rev().map(|(_, index)| index));
        let mut ids = vec![String::new(); headings.len()];
        for i in order {
            let (_, base, generated, separator) = headings.at(i);
            *ids.at_mut(i) = if *generated {
                self.unique_id(base, separator)
            } else {
                base.clone()
            };
        }
        weavon_ast::walk::walk_blocks_mut(document, |block| {
            if let Block::Header(b) = block
                && let Some(index) = b.1.id.strip_prefix('\0').and_then(weavon_data::parse_usize)
                && let Some(id) = ids.get_mut(index)
            {
                let (_, attr, title) = &mut **b;
                if !id.is_empty() {
                    self.define(weavon_data::concat2(REFERENCE, id), title.clone());
                }
                attr.id = std::mem::take(id).into();
            }
        });
        let mut result = Ok(());
        weavon_ast::walk::walk_inlines_mut(document, |inline| {
            if result.is_ok() {
                result = self.resolve_inline(inline, 0);
            }
        });
        result
    }

    fn resolve_inline(&mut self, inline: &mut Inline, depth: usize) -> Result<()> {
        self.depth(depth)?;
        let Inline::RawInline(b) = inline else {
            return Ok(());
        };
        let (format, key) = &mut **b;
        let note = format.0 == NOTE;
        if !note && format.0 != REFERENCE {
            return Ok(());
        }
        let name = weavon_data::concat2(&format.0, key);
        let key = std::mem::take(key);
        let index = self.definitions.get(&name).copied().unwrap_or(usize::MAX);
        let content = self.contents.get_mut(index).and_then(Option::take);
        let copy = if let Some((content, cost)) = content {
            self.charge(cost)?;
            let mut copy = content.clone();
            self.resolve_copy(&mut copy, depth + 1)?;
            *self.contents.at_mut(index) = Some((content, cost));
            copy
        } else if note {
            self.charge(128)?;
            Vec::new()
        } else {
            vec![Inline::Str(key.clone())]
        };
        *inline = if note {
            Inline::Note(vec![Block::Para(copy)])
        } else {
            link(&key, copy)
        };
        Ok(())
    }

    fn resolve_copy(&mut self, inlines: &mut Vec<Inline>, depth: usize) -> Result<()> {
        let mut result = Ok(());
        weavon_ast::walk::walk_inlines_mut(inlines, |inline| {
            if result.is_ok() {
                result = self.resolve_inline(inline, depth);
            }
        });
        result
    }

    pub(super) fn define(&mut self, name: String, content: Vec<Inline>) {
        let cost = inline_cost(&content);
        self.definitions.insert(name, self.contents.len());
        self.contents.push(Some((content, cost)));
    }

    fn unique_id(&mut self, base: &str, separator: &str) -> String {
        if !self.ids.contains_key(base) {
            self.ids.insert(base.into(), 2);
            return base.into();
        }
        let mut count = self.ids.get(base).copied().unwrap_or(2);
        loop {
            let id = weavon_data::concat3(base, separator, &weavon_data::usize_str(count));
            count += 1;
            if !self.ids.contains_key(&id) {
                self.ids.insert(base.into(), count);
                self.ids.insert(id.clone(), 2);
                return id;
            }
        }
    }
}

fn plain_paragraph(text: &str) -> Option<Vec<Inline>> {
    let bytes = text.as_bytes();
    if bytes.iter().any(|&b| {
        is(b, ENDS_RUN | DELIMITER | INDEXED)
            && !matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')
    }) {
        return None;
    }
    let mut output = Vec::with_capacity((bytes.len() / 5).min(128));
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
            i += 1;
        }
        if i > start {
            output.push(Inline::Str(weavon_core::shared::text_from(
                weavon_core::shared::str_range(text, start, i),
            )));
            continue;
        }
        if bytes[i] == b'\n' {
            if matches!(output.last(), Some(Inline::Space)) {
                output.pop();
            }
            output.push(Inline::SoftBreak);
        } else if !matches!(
            output.last(),
            None | Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
        ) {
            output.push(Inline::Space);
        }
        i += 1;
    }
    if matches!(output.last(), Some(Inline::Space | Inline::SoftBreak)) {
        output.pop();
    }
    Some(output)
}

fn link(key: &str, label: Vec<Inline>) -> Inline {
    Inline::link(
        attrs::classed("cross-reference"),
        label,
        Target::new(weavon_data::concat2("#", key), ""),
    )
}

fn typography_at(at: Cursor<'_>, output: &mut Vec<Inline>) -> usize {
    let Cursor {
        i,
        ch,
        tail,
        before,
    } = at;
    if ch.is_ascii_alphanumeric() {
        if !before.is_some_and(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '@'))
            && has_scheme(tail)
        {
            let end = tail
                .find(|ch: char| {
                    ch.is_ascii_whitespace() || matches!(ch, '<' | '>' | '[' | '"' | '`')
                })
                .unwrap_or(tail.len());
            let url = weavon_core::shared::str_to(tail, end)
                .trim_end_matches([',', '.', ';', ':', ')', '!', '?']);
            output.push(auto_link(url));
            return i + url.len();
        }
        let scheme = if tail.starts_with("mailto:") { 7 } else { 0 };
        if (scheme > 0 || before.is_none_or(|ch| !email_char(ch)))
            && let Some(email) = email(weavon_core::shared::str_from(tail, scheme))
        {
            let email = weavon_core::shared::str_to(tail, scheme + email.len());
            output.push(auto_link(email));
            return i + email.len();
        }
        push_char(output, ch);
        return i + 1;
    }
    if let Some(&(token, replacement)) = [
        ("(C)", '©'),
        ("(R)", '®'),
        ("(TM)", '™'),
        ("=>", '⇒'),
        ("->", '→'),
        ("<=", '⇐'),
        ("<-", '←'),
    ]
    .iter()
    .find(|(token, _)| tail.starts_with(token))
    {
        push_char(output, replacement);
        return i + token.len();
    }
    let skip = if tail.starts_with("...") {
        push_char(output, '…');
        2
    } else if tail.starts_with("--")
        && !tail.starts_with("---")
        && before.is_some_and(char::is_alphanumeric)
        && weavon_core::shared::str_from(tail, 2).starts_with(char::is_alphanumeric)
    {
        push_char(output, '—');
        push_char(output, '\u{200b}');
        1
    } else if ch == '\'' {
        push_char(output, '’');
        0
    } else {
        push_char(output, ch);
        0
    };
    i + skip + ch.len_utf8()
}

fn push_merged(output: &mut Vec<Inline>, nodes: Vec<Inline>) {
    for node in nodes {
        if let Inline::Str(value) = node {
            if let Some(Inline::Str(text)) = output.last_mut() {
                text.push_str_cold(&value);
            } else {
                output.push(Inline::Str(value));
            }
        } else {
            output.push(node);
        }
    }
}

fn push_char(output: &mut Vec<Inline>, ch: char) {
    push_text(output, ch.encode_utf8(&mut [0; 4]));
}

fn push_text(output: &mut Vec<Inline>, value: &str) {
    if let Some(Inline::Str(text)) = output.last_mut() {
        text.push_str(value);
    } else {
        output.push(Inline::Str(weavon_core::shared::text_from(value)));
    }
}

fn html_inlines(blocks: Vec<Block>) -> Vec<Inline> {
    blocks
        .into_iter()
        .flat_map(|block| match block {
            Block::Plain(inlines) | Block::Para(inlines) => inlines,
            Block::RawBlock(b) => {
                let (format, text) = *b;
                vec![Inline::raw_inline(format, text)]
            }
            _ => Vec::new(),
        })
        .collect()
}

fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.as_bytes().iter().take(35).position(|ch| *ch == b';')?;
    let name = weavon_core::shared::str_range(text, 1, end);
    let value = if let Some(number) = name.strip_prefix('#') {
        let (number, radix) = number
            .strip_prefix(['x', 'X'])
            .map_or((number, 10), |value| (value, 16));
        char::from_u32(u32::from_str_radix(number, radix).ok()?)?
    } else {
        shared::named_entity(name)?.chars().next()?
    };
    Some((value, end + 1))
}

fn email_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-')
}

fn email(text: &str) -> Option<&str> {
    let local = text.find(|ch| !email_char(ch))?;
    let domain = weavon_core::shared::str_from(text, local).strip_prefix('@')?;
    let end = domain
        .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '.' | '-'))
        .unwrap_or(domain.len());
    let domain = weavon_core::shared::str_to(domain, end).trim_end_matches('.');
    let (host, top) = domain.rsplit_once('.')?;
    (!host.is_empty() && top.len() >= 2)
        .then(|| weavon_core::shared::str_to(text, local + 1 + domain.len()))
}

fn wide(ch: char) -> bool {
    matches!(ch as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}

fn strong_span(class: &str, text: String) -> Inline {
    Inline::span(
        attrs::classed(class),
        vec![Inline::Strong(vec![Inline::Str(text.into())])],
    )
}

fn angle_link(text: &str) -> Option<(&str, usize)> {
    let value = text.strip_prefix('<')?;
    let end = value.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '<' | '>'))?;
    if value.as_bytes().get(end).copied().unwrap_or(0) != b'>' {
        return None;
    }
    let value = weavon_core::shared::str_to(value, end);
    has_scheme(value).then_some((value, end + 2))
}

fn has_scheme(text: &str) -> bool {
    ["http://", "https://", "ftp://"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

fn auto_link(url: &str) -> Inline {
    let label = vec![Inline::Str(weavon_core::shared::text_from(url))];
    Inline::link(Attr::default(), label, Target::new(url, ""))
}

pub(super) fn monospace(mut inlines: Vec<Inline>) -> Vec<Inline> {
    for inline in &mut inlines {
        match inline {
            Inline::Str(text) => *inline = Inline::code(Attr::default(), std::mem::take(text)),
            Inline::Strong(children)
            | Inline::Emph(children)
            | Inline::Superscript(children)
            | Inline::Subscript(children)
            | Inline::Quoted(_, children) => *children = monospace(std::mem::take(children)),
            Inline::Link(b) => {
                let (_, children, _) = &mut **b;
                *children = monospace(std::mem::take(children))
            }
            Inline::Span(b) => {
                let (_, children) = &mut **b;
                *children = monospace(std::mem::take(children))
            }
            _ => {}
        }
    }
    inlines
}

#[cfg(test)]
mod tests {
    use super::Index;

    #[test]
    fn dense_delimiters_keep_compact_closing_positions() {
        let input = "+".repeat(100_000);
        let index = Index::new(&input);
        for (kind, advance) in [(0, 4), (1, 3)] {
            assert_eq!(index.closing[kind].get(0), Some(&advance));
            assert_eq!(index.closing[kind].get(75_000), Some(&(75_000 + advance)));
            assert_eq!(index.closing[kind].get(99_999), None);
        }
        assert!(index.closing[2].0.is_empty());
        assert!(
            index
                .closing
                .iter()
                .map(|matches| matches.0.len())
                .sum::<usize>()
                < 2 * input.len()
        );
    }
}
