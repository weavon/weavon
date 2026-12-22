//! Subtitle cues in the WebVTT and SubRip formats.
//!
//! A cue is a `Div` with the class `cue` and the attributes `start` and
//! `end`. Both readers make this form, and both writers read it.

use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Text};
use weavon_core::shared::{named_entity, numeric_entity, text_from, text_owned, words_to_inlines};
use weavon_core::{Context, Diagnostic, Error, Result, Source, Sources};

use crate::lines::{Lines, MAX_REPORTS, Skipped, check_open};

mod write;
pub(crate) use write::write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Syntax {
    WebVtt,
    SubRip,
}

struct Cue<'a> {
    start: u64,
    end: u64,
    id: &'a str,
    settings: String,
    lines: Vec<&'a str>,
}

pub(crate) fn read(syntax: Syntax, sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    let mut doc = Pandoc::default();
    for source in &sources.0 {
        read_source(syntax, source, context, &mut doc)?;
    }
    Ok(doc)
}

fn read_source(
    syntax: Syntax,
    source: &Source,
    context: &mut Context,
    doc: &mut Pandoc,
) -> Result<()> {
    if source.text.trim().is_empty() {
        return Ok(());
    }
    let mut lines = Lines::new(&source.text);
    let mut skipped = Skipped::new(&source.name);
    if syntax == Syntax::WebVtt {
        read_header(&mut lines, &mut doc.meta, context)?;
    }
    let mut inverted = 0;
    let mut cue: Option<Cue<'_>> = None;
    let mut outside: Vec<(&str, u32)> = Vec::new();
    while let Some(line) = lines.next() {
        context.check_deadline()?;
        let has_bad_times = syntax == Syntax::SubRip
            && line.contains("-->")
            && cue.as_ref().is_some_and(Cue::ends_in_index);
        if let Some((start, end, settings)) = timing(line) {
            if end < start && inverted < MAX_REPORTS {
                inverted += 1;
                warn_inverted(&source.name, lines.number, context);
            }
            let mut id = outside.pop().map_or("", |(line, _)| line);
            if let Some(mut done) = cue.take() {
                if syntax == Syntax::SubRip && done.ends_in_index() {
                    done.lines.pop();
                }
                doc.blocks.push(done.into_block(syntax, context)?);
            }
            if syntax == Syntax::SubRip && !is_index(id) {
                skip(id, lines.number.saturating_sub(1), &mut skipped, context);
                id = "";
            }
            skip_all(&mut outside, syntax, &mut skipped, context);
            cue = Some(Cue {
                start,
                end,
                id: if syntax == Syntax::WebVtt { id } else { "" },
                settings,
                lines: Vec::new(),
            });
        } else if syntax == Syntax::WebVtt && line.is_empty() {
            if let Some(done) = cue.take() {
                doc.blocks.push(done.into_block(syntax, context)?);
            }
            skip_all(&mut outside, syntax, &mut skipped, context);
        } else if has_bad_times {
            if let Some(mut done) = cue.take() {
                done.lines.pop();
                doc.blocks.push(done.into_block(syntax, context)?);
            }
            outside.push((line, lines.number));
        } else if let Some(open) = &mut cue {
            open.lines.push(line);
        } else {
            outside.push((line, lines.number));
        }
    }
    skip_all(&mut outside, syntax, &mut skipped, context);
    if let Some(done) = cue {
        doc.blocks.push(done.into_block(syntax, context)?);
    }
    Ok(())
}

fn warn_inverted(source: &str, number: u32, context: &mut Context) {
    let mut message = String::new();
    weavon_data::push_wrap_u64(&mut message, "The cue at line ", number.into(), "");
    if !source.is_empty() {
        weavon_data::push2(&mut message, " of ", source);
    }
    message.push_str(" ends before it starts.");
    context.emit_diagnostic(Diagnostic::warning("W_CUE_TIMES", message));
}

fn read_header(lines: &mut Lines<'_>, meta: &mut Meta, context: &Context) -> Result<()> {
    let title = lines
        .next()
        .and_then(|line| line.strip_prefix("WEBVTT"))
        .filter(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
        .ok_or_else(|| Error::Parse("The first line of a WebVTT file is not WEBVTT.".into()))?;
    let title = title.trim();
    set_meta_if_absent(meta, "title", title.strip_prefix("- ").unwrap_or(title));
    // A timing line after the signature starts a cue, so the header ends there.
    while lines.peek().is_some_and(|line| timing(line).is_none()) {
        context.check_deadline()?;
        let Some(line) = lines.next().filter(|line| !line.is_empty()) else {
            break;
        };
        if let Some(("Language", lang)) = line.split_once(':') {
            set_meta_if_absent(meta, "lang", lang);
        }
    }
    Ok(())
}

pub(crate) fn set_meta_if_absent(meta: &mut Meta, key: &str, value: &str) {
    if !value.trim().is_empty() && !meta.0.contains_key(key) {
        meta.insert(key, MetaValue::MetaInlines(words_to_inlines(value)));
    }
}

fn skip_all(
    outside: &mut Vec<(&str, u32)>,
    syntax: Syntax,
    skipped: &mut Skipped<'_>,
    context: &mut Context,
) {
    let is_metadata = syntax == Syntax::WebVtt
        && outside.first().is_some_and(|(line, _)| {
            let word = line.split([' ', '\t']).next().unwrap_or_default();
            matches!(word, "NOTE" | "STYLE" | "REGION")
        });
    for (line, number) in outside.drain(..) {
        if !is_metadata {
            skip(line, number, skipped, context);
        }
    }
}

fn skip(line: &str, number: u32, skipped: &mut Skipped<'_>, context: &mut Context) {
    if !line.trim().is_empty() {
        skipped.report(line, number, context);
    }
}

fn is_index(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit())
}

/// Reads `START --> END SETTINGS`.
fn timing(line: &str) -> Option<(u64, u64, String)> {
    let (start, rest) = line.split_once("-->")?;
    let rest = rest.trim_start();
    let (end, rest) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
    Some((timestamp(start)?, timestamp(end)?, settings(rest)))
}

/// Returns the milliseconds of `HH:MM:SS.mmm`. The hours are optional, and a
/// comma can come before the milliseconds.
fn timestamp(text: &str) -> Option<u64> {
    let text = text.trim();
    let (clock, fraction) = text.split_once(['.', ',']).unwrap_or((text, ""));
    let millis = match fraction.len() {
        0 if clock.len() == text.len() => 0,
        length @ 1..=3 => digits(fraction)? * [100, 10, 1].get(length - 1)?,
        _ => return None,
    };
    let (clock, seconds) = clock.rsplit_once(':')?;
    let (hours, minutes) = clock.rsplit_once(':').unwrap_or(("0", clock));
    let part = |text: &str| digits(text).filter(|&value| value < 60 && text.len() <= 2);
    digits(hours)?
        .checked_mul(60)?
        .checked_add(part(minutes)?)?
        .checked_mul(60)?
        .checked_add(part(seconds)?)?
        .checked_mul(1000)?
        .checked_add(millis)
}

fn digits(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| weavon_data::parse_u64(text))
        .flatten()
}

fn push_timestamp(out: &mut String, millis: u64, decimal: char) {
    weavon_data::push_u64_padded(out, millis / 3_600_000, 2);
    out.push(':');
    weavon_data::push_u64_padded(out, millis / 60_000 % 60, 2);
    out.push(':');
    weavon_data::push_u64_padded(out, millis / 1000 % 60, 2);
    out.push(decimal);
    weavon_data::push_u64_padded(out, millis % 1000, 3);
}

/// Returns the WebVTT cue settings of `text`, without the names that need a
/// region of the file header.
fn settings(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let known = word.split_once(':').is_some_and(|(name, value)| {
            matches!(name, "vertical" | "line" | "position" | "size" | "align")
                && !value.is_empty()
                && !value.contains("-->")
        });
        if known {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    out
}

impl Cue<'_> {
    fn ends_in_index(&self) -> bool {
        self.lines.last().is_some_and(|line| is_index(line))
    }

    fn into_block(self, syntax: Syntax, context: &Context) -> Result<Block> {
        let max_depth = context.limits.max_nesting_depth;
        let mut blocks = Vec::new();
        for paragraph in self.lines.split(|line| line.trim().is_empty()) {
            let inlines = Payload::new(syntax, max_depth).read(&paragraph.join("\n"))?;
            if !inlines.is_empty() {
                blocks.push(Block::Para(inlines));
            }
        }
        let time = |millis| {
            let mut out = String::new();
            push_timestamp(&mut out, millis, '.');
            text_owned(out)
        };
        let mut attributes = vec![
            ("start".into(), time(self.start)),
            ("end".into(), time(self.end)),
        ];
        let id = self.id.trim();
        for (key, value) in [("cue-id", id), ("settings", self.settings.as_str())] {
            if !value.is_empty() {
                attributes.push((text_from(key), text_from(value)));
            }
        }
        let attr = Attr::new("", vec!["cue".into()], attributes);
        Ok(Block::div(attr, blocks))
    }
}

struct Open<'a> {
    name: &'a str,
    attr: Attr,
    before: Vec<Inline>,
}

struct Payload<'a> {
    syntax: Syntax,
    max_depth: usize,
    open: Vec<Open<'a>>,
    inlines: Vec<Inline>,
    word: String,
}

impl<'a> Payload<'a> {
    fn new(syntax: Syntax, max_depth: usize) -> Self {
        Payload {
            syntax,
            max_depth,
            open: Vec::new(),
            inlines: Vec::new(),
            word: String::new(),
        }
    }

    fn read(mut self, text: &'a str) -> Result<Vec<Inline>> {
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let after = match c {
                '<' => self.tag(rest)?,
                '{' if self.syntax == Syntax::SubRip => style_override(rest),
                '&' if self.syntax == Syntax::WebVtt => self.reference(rest),
                _ => None,
            };
            rest = after.unwrap_or_else(|| {
                self.push(c);
                rest.get(c.len_utf8()..).unwrap_or_default()
            });
        }
        while let Some(open) = self.open.pop() {
            self.close(open);
        }
        self.end_word();
        trim_end(&mut self.inlines);
        Ok(self.inlines)
    }

    fn push(&mut self, c: char) {
        match c {
            '\n' => {
                self.end_word();
                trim_end(&mut self.inlines);
                if !self.inlines.is_empty() || !self.open.is_empty() {
                    self.inlines.push(Inline::LineBreak);
                }
            }
            ' ' | '\t' => {
                self.end_word();
                let is_start = match self.inlines.last() {
                    Some(last) => matches!(last, Inline::Space | Inline::LineBreak),
                    None => self.open.last().is_none_or(|open| open.name == "v"),
                };
                if !is_start {
                    self.inlines.push(Inline::Space);
                }
            }
            _ => self.word.push(c),
        }
    }

    fn end_word(&mut self) {
        if !self.word.is_empty() {
            self.inlines.push(Inline::Str(text_from(&self.word)));
            self.word.clear();
        }
    }

    fn reference(&mut self, text: &'a str) -> Option<&'a str> {
        let (value, after) = reference(text)?;
        self.word.push_str(&value);
        Some(after)
    }

    fn tag(&mut self, text: &'a str) -> Result<Option<&'a str>> {
        let Some((body, after)) = enclosed(text, "<", ['<', '>']) else {
            return Ok(None);
        };
        let (is_end, body) = match body.strip_prefix('/') {
            Some(body) => (true, body),
            None => (false, body),
        };
        let (start, annotation) = body.split_once([' ', '\t', '\n']).unwrap_or((body, ""));
        let (name, classes) = start.split_once('.').unwrap_or((start, ""));
        let known = match self.syntax {
            Syntax::WebVtt => &["b", "i", "u", "c", "v", "lang", "ruby", "rt"][..],
            Syntax::SubRip => &["b", "i", "u", "s", "font"],
        };
        let Some(&name) = known.iter().find(|known| known.eq_ignore_ascii_case(name)) else {
            return Ok((self.syntax == Syntax::WebVtt).then_some(after));
        };
        self.end_word();
        if is_end {
            if self.open.iter().any(|open| open.name == name) {
                while let Some(open) = self.open.pop() {
                    let is_match = open.name == name;
                    self.close(open);
                    if is_match {
                        break;
                    }
                }
            }
            return Ok(Some(after));
        }
        // A voice without an end tag continues to the next voice.
        if name == "v"
            && self.open.last().is_some_and(|open| open.name == "v")
            && let Some(open) = self.open.pop()
        {
            self.close(open);
        }
        check_open(self.open.len() + 1, self.max_depth)?;
        let mut attr = Attr::default();
        if self.syntax == Syntax::WebVtt {
            let classes = classes.split('.').filter(|class| !class.is_empty());
            attr.classes = classes.map(text_from).collect();
            match name {
                "v" => attr.attributes = attribute("speaker", annotation),
                "lang" => attr.attributes = attribute("lang", annotation),
                "ruby" | "rt" => attr.classes.insert(0, text_from(name)),
                _ => {}
            }
        }
        self.open.push(Open {
            name,
            attr,
            before: std::mem::take(&mut self.inlines),
        });
        Ok(Some(after))
    }

    fn close(&mut self, open: Open<'a>) {
        self.end_word();
        let mut inner = std::mem::replace(&mut self.inlines, open.before);
        let line_break = inner.pop_if(|last| *last == Inline::LineBreak);
        if inner.is_empty() {
            self.inlines.extend(line_break);
            return;
        }
        let inner = match open.name {
            "b" => vec![Inline::Strong(inner)],
            "i" => vec![Inline::Emph(inner)],
            "u" => vec![Inline::Underline(inner)],
            "s" => vec![Inline::Strikeout(inner)],
            _ => inner,
        };
        if open.attr.is_empty() {
            self.inlines.extend(inner);
        } else {
            self.inlines.push(Inline::span(open.attr, inner));
        }
        self.inlines.extend(line_break);
    }
}

fn trim_end(inlines: &mut Vec<Inline>) {
    while matches!(inlines.last(), Some(Inline::Space | Inline::LineBreak)) {
        inlines.pop();
    }
}

fn attribute(key: &str, annotation: &str) -> Vec<(Text, Text)> {
    let mut value = String::new();
    for word in annotation.split_whitespace() {
        if !value.is_empty() {
            value.push(' ');
        }
        let mut rest = word;
        while let Some(at) = rest.find('&') {
            let (before, tail) = rest.split_at(at);
            value.push_str(before);
            rest = match reference(tail) {
                Some((text, after)) => {
                    value.push_str(&text);
                    after
                }
                None => {
                    value.push('&');
                    tail.get(1..).unwrap_or_default()
                }
            };
        }
        value.push_str(rest);
    }
    if value.is_empty() {
        return Vec::new();
    }
    vec![(text_from(key), text_owned(value))]
}

fn reference(text: &str) -> Option<(String, &str)> {
    // The longest name of HTML has 32 characters with the semicolon.
    let length = text.bytes().take(40).position(|byte| byte == b';')?;
    let (reference, after) = text.split_at_checked(length + 1)?;
    let name = reference.strip_prefix('&')?;
    let value = match name.strip_prefix('#') {
        Some(number) => {
            let number = number.strip_suffix(';')?;
            match number.strip_prefix(['x', 'X']) {
                Some(hex) => numeric_entity(hex, true),
                None => numeric_entity(number, false),
            }?
            .to_string()
        }
        None => named_entity(name)?.to_owned(),
    };
    Some((value, after))
}

fn style_override(text: &str) -> Option<&str> {
    enclosed(text, "{\\", ['{', '}']).map(|(_, after)| after)
}

fn enclosed<'a>(text: &'a str, start: &str, pair: [char; 2]) -> Option<(&'a str, &'a str)> {
    let text = text.strip_prefix(start)?;
    let (body, after) = text.split_once(pair)?;
    let end = text.get(body.len()..)?.chars().next()?;
    (Some(&end) == pair.last()).then_some((body, after))
}
