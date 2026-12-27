use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_plugin_kit::doc::{
    DocumentWriter, code, concat, copy, join, push_words, trim_end, words,
};
use weavon_plugin_kit::text::{self, replace};
use weavon_plugin_kit::work::{Kept, add, append, can_find_name, collect, push};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::MAX_TEXT_BYTES;

const MAX_STYLE_DEPTH: usize = 4;
const MAX_STYLES: usize = 6;
const CODE: usize = 0;
const TOKEN: usize = 1;
const STYLES: usize = 2;
const DAYS_BEFORE_10000: i64 = 2_932_897;

/// The names of the users of an export. The run keeps them to its end.
#[derive(Default)]
pub(crate) struct Names(Kept<BTreeMap<String, String>>);

impl Names {
    /// Reads the names while the run has fuel.
    pub(crate) fn read(users: impl Iterator<Item = (String, String)>) -> Self {
        let mut names = Names::default();
        for (user, name) in fueled(users) {
            if can_find_name(user.len()) {
                names.0.insert(user, name);
            }
        }
        names
    }

    pub(crate) fn get(&self, user: &str) -> Option<&str> {
        can_find_name(user.len())
            .then(|| self.0.get(user).map(String::as_str))
            .flatten()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Strong,
    Emph,
    Strike,
    Underline,
    Spoiler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Word,
    Any,
}

pub(crate) struct Syntax {
    pub(crate) styles: &'static [(&'static str, Style, Edge)],
    pub(crate) html_escaped: bool,
    pub(crate) quote: &'static str,
    pub(crate) quote_rest: Option<&'static str>,
    pub(crate) token: fn(&str, &Names) -> Option<Vec<Inline>>,
}

pub(crate) struct Message<'t> {
    pub(crate) day: &'t str,
    pub(crate) time: &'t str,
    pub(crate) author: &'t str,
    pub(crate) text: &'t str,
    pub(crate) files: Vec<(&'t str, &'t str)>,
    pub(crate) reply: bool,
}

pub(crate) fn decode(text: &str) -> Cow<'_, str> {
    const UNITS_PER_BYTE: u64 = 10;
    const UNITS_PER_BYTE_WITH_ESCAPES: u64 = 200;
    let has_fuel = |units| proceed(text.len() as u64 * units);
    let has_escape = has_fuel(UNITS_PER_BYTE) && text.contains('&');
    if !has_escape || !has_fuel(UNITS_PER_BYTE_WITH_ESCAPES) {
        return text.into();
    }
    let text = replace(text, "&lt;", "<");
    let text = replace(&text, "&gt;", ">");
    replace(&text, "&amp;", "&").into()
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn is_space(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

struct Inlines<'s> {
    syntax: &'s Syntax,
    names: &'s Names,
    marks: &'s [bool; 256],
    failed: [usize; STYLES + MAX_STYLES],
}

impl Inlines<'_> {
    fn plain(&self, text: &str, out: &mut Vec<Inline>) {
        push_words(out, &self.syntax.text(text));
    }

    fn close(
        &mut self,
        text: &str,
        from: usize,
        needle: &str,
        slot: usize,
        accept: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        if self.failed.get(slot).is_some_and(|&failed| from >= failed) {
            return None;
        }
        let mut at = from;
        let mut places = std::iter::from_fn(|| {
            let place = at + text::find(text.get(at..)?, needle)?;
            at = place + needle.len();
            Some(place)
        });
        let found = places.find(|&place| place > from && accept(place));
        if found.is_none()
            && let Some(failed) = self.failed.get_mut(slot)
        {
            *failed = (*failed).min(from);
        }
        found
    }

    /// The position of the `>` that ends the token at `at`. In escaped
    /// text, `<` starts only tokens, and a token can hold spaces. In other
    /// text, a token ends before the next space or `<`.
    fn token_end(&mut self, text: &str, at: usize) -> Option<usize> {
        if self.syntax.html_escaped {
            return self.close(text, at + 1, ">", TOKEN, |_| true);
        }
        let rest = text.get(at + 1..)?;
        let end = text::find_char(rest, |c| c == '>' || c == '<' || c.is_whitespace())?;
        rest[end..].starts_with('>').then_some(at + 1 + end)
    }

    fn style(&mut self, text: &str, at: usize, depth: usize) -> Option<(Inline, usize)> {
        if depth >= MAX_STYLE_DEPTH {
            return None;
        }
        let syntax = self.syntax;
        let before = text.get(..at)?.chars().next_back();
        for (slot, &(delimiter, style, edge)) in syntax.styles.iter().enumerate() {
            let rest = text.get(at..)?;
            if !rest.starts_with(delimiter) {
                continue;
            }
            let bound = edge == Edge::Word;
            let start = at + delimiter.len();
            if is_space(text.get(start..)?.chars().next()) || (bound && is_word(before)) {
                continue;
            }
            let accept = |end: usize| {
                let inner = text.get(..end).and_then(|inner| inner.chars().next_back());
                let after = text
                    .get(end + delimiter.len()..)
                    .and_then(|after| after.chars().next());
                !is_space(inner) && !(bound && is_word(after))
            };
            let Some(end) = self.close(text, start, delimiter, STYLES + slot, accept) else {
                continue;
            };
            let mut inner = Inlines {
                syntax,
                names: self.names,
                marks: self.marks,
                failed: [usize::MAX; STYLES + MAX_STYLES],
            };
            let content = inner.parse(text.get(start..end)?, depth + 1);
            let inline = match style {
                Style::Strong => Inline::Strong(content),
                Style::Emph => Inline::Emph(content),
                Style::Strike => Inline::Strikeout(content),
                Style::Underline => Inline::Underline(content),
                Style::Spoiler => {
                    Inline::span(Attr::new("", vec!["spoiler".into()], vec![]), content)
                }
            };
            return Some((inline, end + delimiter.len()));
        }
        None
    }

    fn parse(&mut self, text: &str, depth: usize) -> Vec<Inline> {
        let mut out = Vec::new();
        let bytes = text.as_bytes();
        let (mut plain, mut at) = (0, 0);
        while let Some(rest) = bytes.get(at..).filter(|_| proceed(0))
            && let Some(skip) = text::position(rest, |&byte| self.marks[usize::from(byte)])
        {
            at += skip;
            let found = match bytes.get(at) {
                Some(b'`') => self
                    .close(text, at + 1, "`", CODE, |_| true)
                    .and_then(|end| {
                        let content = self.syntax.text(text.get(at + 1..end)?);
                        Some((code(&content), end + 1))
                    })
                    .map(|(inline, end)| (vec![inline], end)),
                Some(b'<') => self.token_end(text, at).and_then(|end| {
                    let token = (self.syntax.token)(text.get(at + 1..end)?, self.names)?;
                    Some((token, end + 1))
                }),
                _ => self
                    .style(text, at, depth)
                    .map(|(inline, end)| (vec![inline], end)),
            };
            match found {
                Some((inlines, end)) => {
                    self.plain(text.get(plain..at).unwrap_or_default(), &mut out);
                    // A failure stops the run, so no caller has to know it.
                    let _ = append(&mut out, inlines);
                    (plain, at) = (end, end);
                }
                None => at += 1,
            }
        }
        self.plain(text.get(plain..).unwrap_or_default(), &mut out);
        trim_end(&mut out);
        out
    }
}

impl Syntax {
    pub(crate) const fn check(&self) {
        assert!(self.styles.len() <= MAX_STYLES, "too many styles");
        let mut at = 1;
        while at < self.styles.len() {
            let (longer, shorter) = (self.styles[at - 1].0, self.styles[at].0);
            assert!(
                longer.len() >= shorter.len(),
                "a shorter delimiter comes first"
            );
            at += 1;
        }
    }

    fn text<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.html_escaped {
            decode(text)
        } else {
            text.into()
        }
    }

    fn marks(&self) -> [bool; 256] {
        let mut marks = [false; 256];
        let starts = self
            .styles
            .iter()
            .filter_map(|(delimiter, ..)| delimiter.bytes().next());
        for byte in starts.chain(*b"`<") {
            marks[usize::from(byte)] = true;
        }
        marks
    }

    fn inlines(&self, text: &str, names: &Names) -> Vec<Inline> {
        /// The measured fuel to find the spaces at the end of a line.
        const UNITS_PER_BYTE: u64 = 120;
        let marks = self.marks();
        let mut out = Vec::new();
        for (at, line) in text::lines(text).enumerate() {
            if !proceed(line.len() as u64 * UNITS_PER_BYTE) {
                break;
            }
            if at > 0 {
                add(&mut out, Inline::LineBreak);
            }
            let mut parse = Inlines {
                syntax: self,
                names,
                marks: &marks,
                failed: [usize::MAX; STYLES + MAX_STYLES],
            };
            let _ = append(&mut out, parse.parse(line.trim_end(), 0));
        }
        out
    }

    fn paragraphs(&self, text: &str, names: &Names, out: &mut Vec<Block>, rest_quote: bool) {
        const UNITS_PER_JOINED_LINE: u64 = 100;
        /// To find the spaces at the ends of a line.
        const UNITS_PER_BYTE: u64 = 120;
        let mut lines: Vec<&str> = Vec::new();
        let mut quoted: Vec<&str> = Vec::new();
        let flush = |lines: &mut Vec<&str>, quoted: bool, out: &mut Vec<Block>| {
            if lines.is_empty() {
                return;
            }
            if !proceed(lines.len() as u64 * UNITS_PER_JOINED_LINE) {
                return;
            }
            let para = Block::Para(self.inlines(&join(lines, "\n"), names));
            lines.clear();
            let para = if quoted {
                Block::BlockQuote(vec![para])
            } else {
                para
            };
            add(out, para);
        };
        let mut rest = text;
        while !rest.is_empty() && proceed(0) {
            let (line, tail) = text::split_once(rest, "\n").unwrap_or((rest, ""));
            rest = tail;
            if !proceed(line.len() as u64 * UNITS_PER_BYTE) {
                return;
            }
            let quote_rest = self.quote_rest.filter(|_| rest_quote);
            if let Some(all) = quote_rest.and_then(|start| line.strip_prefix(start)) {
                flush(&mut lines, false, out);
                flush(&mut quoted, true, out);
                if !proceed(rest.len() as u64 * UNITS_PER_BYTE) {
                    return;
                }
                let text = concat(&[all.trim_start(), "\n", rest]);
                let mut inner = Vec::new();
                self.paragraphs(text.trim_end(), names, &mut inner, false);
                add(out, Block::BlockQuote(inner));
                return;
            }
            if let Some(line) = line.strip_prefix(self.quote) {
                flush(&mut lines, false, out);
                add(&mut quoted, line.strip_prefix(' ').unwrap_or(line));
            } else if line.trim().is_empty() {
                flush(&mut lines, false, out);
                flush(&mut quoted, true, out);
            } else {
                flush(&mut quoted, true, out);
                add(&mut lines, line);
            }
        }
        flush(&mut lines, false, out);
        flush(&mut quoted, true, out);
    }

    fn blocks(&self, text: &str, names: &Names, out: &mut Vec<Block>) {
        let Ok(parts) = collect(text::split(text, "```").map(Ok)) else {
            return;
        };
        for (at, part) in fueled(&parts).enumerate() {
            const UNITS_PER_LINE_BREAK: usize = 100;
            let fenced = at % 2 == 1;
            if fenced && at + 1 < parts.len() {
                if !proceed((part.len() * UNITS_PER_LINE_BREAK) as u64) {
                    return;
                }
                let body = part
                    .strip_prefix('\n')
                    .unwrap_or(part)
                    .trim_end_matches('\n');
                let body = self.text(body);
                add(out, Block::code_block(Attr::default(), copy(&body).into()));
            } else if fenced {
                self.paragraphs(&concat(&["```", part]), names, out, true);
            } else {
                self.paragraphs(part, names, out, true);
            }
        }
    }
}

fn cut(text: &str) -> std::borrow::Cow<'_, str> {
    if text.len() <= MAX_TEXT_BYTES {
        return text.into();
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    concat(&[text.get(..end).unwrap_or_default(), "\u{2026}"]).into()
}

pub(crate) struct Chat<'d, 'w> {
    doc: &'d mut DocumentWriter<'w>,
    syntax: &'static Syntax,
    day: String,
}

impl<'d, 'w> Chat<'d, 'w> {
    pub(crate) fn new(doc: &'d mut DocumentWriter<'w>, syntax: &'static Syntax) -> Self {
        Chat {
            doc,
            syntax,
            day: String::new(),
        }
    }

    pub(crate) fn conversation(
        &mut self,
        id: &str,
        name: &str,
        about: &str,
    ) -> Result<(), Failure> {
        self.day.clear();
        let attr = Attr::new(id, vec![], vec![]);
        self.doc.block(Block::header(1, attr, words(name)))?;
        if text::trim(about).is_empty() {
            return Ok(());
        }
        self.doc
            .block(Block::Para(self.syntax.inlines(about, &Names::default())))
    }

    pub(crate) fn message(&mut self, message: &Message<'_>, names: &Names) -> Result<(), Failure> {
        if message.day != self.day {
            self.day = message.day.to_owned();
            self.doc
                .block(Block::header(2, Attr::default(), words(message.day)))?;
        }
        let mut head = Vec::new();
        if !message.author.is_empty() {
            head.push(Inline::Strong(words(message.author)));
            head.push(Inline::Space);
        }
        head.extend(words(message.time));
        let mut blocks = Kept::new(vec![Block::Plain(head)]);
        self.syntax.blocks(&cut(message.text), names, &mut blocks);
        for (name, url) in fueled(&message.files) {
            let target = Target::new(copy(url), "");
            let link = Inline::link(Attr::default(), words(name), target);
            push(&mut blocks, Block::Plain(vec![link]))?;
        }
        let mut classes = vec!["message".into()];
        if message.reply {
            classes.push("reply".into());
        }
        let time = format!("{} {}", message.day, message.time);
        let attr = Attr::new("", classes, vec![("time".into(), time.into())]);
        self.doc.block(Block::div(attr, Kept::into_inner(blocks)))
    }
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub(crate) fn utc(seconds: i64) -> Option<(String, String)> {
    let mut days = seconds.div_euclid(86_400);
    let second = seconds.rem_euclid(86_400);
    if !(0..DAYS_BEFORE_10000).contains(&days) {
        return None;
    }
    let mut year = 1970;
    loop {
        let length = if is_leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let february = if is_leap(year) { 29 } else { 28 };
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let day = format!("{year:04}-{month:02}-{:02}", days + 1);
    let time = format!("{:02}:{:02}", second / 3600, second % 3600 / 60);
    Some((day, time))
}

#[cfg(test)]
mod tests {
    use super::utc;

    #[test]
    fn seconds_give_the_utc_day_and_time() {
        let day_time = |seconds| utc(seconds).map(|(day, time)| format!("{day} {time}"));
        assert_eq!(day_time(0).as_deref(), Some("1970-01-01 00:00"));
        assert_eq!(day_time(951_782_400).as_deref(), Some("2000-02-29 00:00"));
        assert_eq!(day_time(1_798_761_599).as_deref(), Some("2026-12-31 23:59"));
        assert_eq!(day_time(-1), None);
    }
}
