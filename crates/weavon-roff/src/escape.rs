use std::borrow::Cow;
use std::sync::Arc;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Inline};
use weavon_core::{Context, Error, SourcePos, Sources};

#[derive(Clone)]
pub(crate) struct Line<'a> {
    pub text: Cow<'a, str>,
    pub source: Arc<str>,
    pub number: u32,
    /// The source line has text, but its escapes give none.
    pub vanished: bool,
}

impl Line<'_> {
    pub(crate) fn expand(&mut self, text: String) {
        self.vanished |= text.is_empty() && !self.text.is_empty();
        self.text = Cow::Owned(text);
    }

    pub(crate) fn into_owned(self) -> Line<'static> {
        Line {
            text: Cow::Owned(self.text.into_owned()),
            source: self.source,
            number: self.number,
            vanished: self.vanished,
        }
    }

    pub(crate) fn pos(&self, column: u32) -> SourcePos {
        SourcePos::new(&*self.source, self.number, column)
    }

    pub(crate) fn error(&self, message: &str) -> Error {
        crate::parse_err_fmt(format_args!("{}: {message}", self.pos(1)))
    }

    pub(crate) fn request(&self, man: bool) -> (&str, &str) {
        if let Some(rest) = self.text.strip_prefix('.').or_else(|| {
            if man {
                self.text.strip_prefix('\'')
            } else {
                None
            }
        }) {
            let rest = rest.trim_start_matches([' ', '\t']);
            let (name, args) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
            (name, args.trim_start_matches([' ', '\t']))
        } else {
            ("", &self.text)
        }
    }
}

pub(crate) fn input_size(sources: &Sources, ctx: &Context) -> Result<usize> {
    let size = sources
        .0
        .iter()
        .fold(0usize, |size, src| size.saturating_add(src.text.len()));
    if size as u64 > ctx.limits.max_input_size {
        return Err(crate::BoxError::from(Error::Parse(
            weavon_core::shared::text_from("The roff input exceeds the size limit."),
        )));
    }
    Ok(size)
}

pub(crate) fn source_lines(sources: &Sources) -> Vec<Line<'_>> {
    let mut lines = Vec::<Line<'_>>::new();
    for source in &sources.0 {
        if let Some(last) = lines.last() {
            lines.push(Line {
                text: Cow::Borrowed(""),
                source: last.source.clone(),
                number: last.number,
                vanished: false,
            });
        }
        lines.extend(scan(&source.name, &source.text));
    }
    lines
}

fn line_number(index: usize) -> u32 {
    u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX)
}

struct Physical<'a> {
    text: &'a str,
    continues: bool,
}

fn without_comment(line: &str) -> Physical<'_> {
    let mut rest = line;
    while let Some((_, tail)) = rest.split_once('\\') {
        let mut chars = tail.chars();
        let continues = match chars.next() {
            Some('"') => false,
            Some('#') | None => true,
            _ => {
                rest = chars.as_str();
                continue;
            }
        };
        return Physical {
            text: weavon_core::shared::str_to(line, line.len() - tail.len() - 1),
            continues,
        };
    }
    Physical {
        text: line,
        continues: false,
    }
}

pub(crate) fn scan<'a>(source: &str, text: &'a str) -> Vec<Line<'a>> {
    let mut lines = Vec::new();
    let mut logical = Cow::Borrowed("");
    let mut start = 1;
    let mut pending = false;
    let source: Arc<str> = Arc::from(source);
    for (index, physical) in text.lines().enumerate() {
        if !pending {
            start = line_number(index);
        }
        // Keep comment requests out of the parser.
        if logical.is_empty() && physical.starts_with(".\\\"") {
            continue;
        }
        let Physical { text, continues } = without_comment(physical);
        if logical.is_empty() {
            logical = Cow::Borrowed(text);
        } else {
            logical.to_mut().push_str(text);
        }
        pending = continues;
        if !continues {
            lines.push(Line {
                text: std::mem::take(&mut logical),
                source: source.clone(),
                number: start,
                vanished: false,
            });
        }
    }
    if !logical.is_empty() {
        lines.push(Line {
            text: logical,
            source,
            number: start,
            vanished: false,
        });
    }
    lines
}

#[derive(Clone, Copy)]
pub(crate) struct Arg<'a> {
    pub text: &'a str,
    pub quoted: bool,
    pub offset: usize,
}

pub(crate) fn args(mut input: &str) -> Vec<Arg<'_>> {
    let length = input.len();
    let mut out = Vec::new();
    while !input.is_empty() {
        input = input.trim_start_matches([' ', '\t']);
        if input.is_empty() {
            break;
        }
        let offset = length - input.len();
        let quoted = input.starts_with('"');
        if quoted {
            input = weavon_core::shared::str_from(input, 1);
        }
        let mut bytes = input.bytes().enumerate();
        let mut end = input.len();
        let mut tail = end;
        while let Some((i, byte)) = bytes.next() {
            if byte == b'\\' {
                bytes.next();
                continue;
            }
            if (quoted && byte == b'"') || (!quoted && matches!(byte, b' ' | b'\t')) {
                end = i;
                tail = i + 1;
                break;
            }
        }
        out.push(Arg {
            text: weavon_core::shared::str_to(input, end),
            quoted,
            offset,
        });
        input = weavon_core::shared::str_from(input, tail);
    }
    out
}

pub(crate) fn name(input: &str) -> (&str, &str) {
    if let Some(rest) = input.strip_prefix('[') {
        return rest.split_once(']').unwrap_or((rest, ""));
    }
    let (count, input) = input.strip_prefix('(').map_or((1, input), |rest| (2, rest));
    let end = input
        .char_indices()
        .nth(count)
        .map_or(input.len(), |(i, _)| i);
    input.split_at(end)
}

/// Returns the character of a groff character name, or U+FFFD for a name that
/// Pandoc does not know.
fn glyph(name: &str) -> char {
    /// The common names and the names that the writer does not use.
    const TABLE: &str = concat!(
        "em — en – hy ‐ lq “ rq ” oq ‘ cq ’ aq ' bu · dq \" rs \\ at @ lB [ rB ] ha ^ ",
        "ti ~ ga ` +- ± -h ℏ 3d ∴ Do $ a^ ^ a~ ~ ba | braceex ⎪ braceleftex ⎪ bv ⎪ ",
        "di ÷ eq = eu € is ∫ lC { mu × no ¬ or | pl + rC } ru _ sh # sl / sr √ ul _ ",
        "~~ ≈",
    );
    let mut parts = TABLE.split(' ');
    while let (Some(known), Some(glyph)) = (parts.next(), parts.next()) {
        if known == name {
            return glyph.chars().next().unwrap_or('\u{fffd}');
        }
    }
    // A code has four digits or more, so `ua` is a name.
    name.strip_prefix('u')
        .filter(|hex| hex.len() >= 4 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .and_then(char::from_u32)
        .or_else(|| crate::writer::glyphs::glyph_from_name(name))
        .unwrap_or('\u{fffd}')
}

pub(crate) fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    append_words(&mut out, text, false);
    out
}

pub(crate) fn append_words(out: &mut Vec<Inline>, text: &str, space: bool) {
    let mut words = text.split_ascii_whitespace();
    let Some(first) = words.next() else {
        return;
    };
    if space {
        separate(out);
    }
    push_str(out, first);
    for word in words {
        out.push(Inline::Space);
        out.push(Inline::Str(weavon_core::shared::text_from(word)));
    }
}

pub(crate) fn separate(out: &mut Vec<Inline>) {
    if !matches!(out.last(), None | Some(Inline::Space | Inline::LineBreak)) {
        out.push(Inline::Space);
    }
}

pub(crate) fn push_str(out: &mut Vec<Inline>, text: &str) {
    if let Some(Inline::Str(last)) = out.last_mut() {
        last.push_str(text);
    } else {
        out.push(Inline::Str(weavon_core::shared::text_from(text)));
    }
}

pub(crate) fn decode(text: &str, man: bool) -> String {
    let mut out = String::with_capacity(text.len());
    decode_into(&mut out, text, man);
    out
}

pub(crate) fn decode_into(out: &mut String, mut text: &str, man: bool) {
    while let Some((before, rest)) = text.split_once('\\') {
        out.push_str(before);
        let (tail, action) = escape(rest, man);
        if let Action::Char(ch) = action {
            out.push(ch);
        }
        text = tail;
    }
    out.push_str(text);
}

pub(crate) enum Action<'a> {
    Skip,
    Char(char),
    Font(&'a str),
}

pub(crate) fn escape(rest: &str, man: bool) -> (&str, Action<'_>) {
    use Action::{Char, Font, Skip};
    let Some(ch) = rest.chars().next() else {
        return ("", Skip);
    };
    let tail = weavon_core::shared::str_from(rest, ch.len_utf8());
    match ch {
        '(' | '[' => {
            let (symbol, tail) = name(rest);
            (tail, Char(glyph(symbol)))
        }
        'C' => match quoted_name(tail) {
            Ok((symbol, rest)) => (rest, Char(glyph(symbol))),
            Err(_) => (rest, Char('\\')),
        },
        '*' if !man => (tail, Skip),
        'f' | 'm' | 'M' | '*' | 'n' => {
            let (arg, tail) = name(tail);
            (tail, if ch == 'f' && man { Font(arg) } else { Skip })
        }
        's' => {
            let tail = tail.trim_start_matches(['+', '-']);
            let (_, tail) = name(tail);
            (tail, Skip)
        }
        'h' | 'v' | 'w' | 'X' | 'A' | 'B' | 'o' | 'z' | 'N' => {
            let mut chars = tail.chars();
            let Some(delimiter) = chars.next() else {
                return ("", Skip);
            };
            if ch == 'z' {
                return (chars.as_str(), Char(delimiter));
            }
            let (arg, tail) = chars.as_str().split_once(delimiter).unwrap_or(("", ""));
            let action = if ch == 'N' {
                weavon_data::parse_u32(arg)
                    .and_then(char::from_u32)
                    .map_or(Skip, Char)
            } else {
                Skip
            };
            (tail, action)
        }
        '-' | '.' | '!' | '/' => (tail, Char(ch)),
        ' ' | '0' | '|' | '^' => (tail, Char(' ')),
        '~' => (tail, Char('\u{a0}')),
        't' => (tail, Char('\t')),
        'e' | '\\' => (tail, Char('\\')),
        '&' | ':' | 'c' | '%' | '{' | '}' | 'u' | 'd' => (tail, Skip),
        _ => (tail, Char(ch)),
    }
}

fn quoted_name(tail: &str) -> std::result::Result<(&str, &str), &str> {
    let name = tail.strip_prefix('\'').ok_or(tail)?;
    match name.split_once('\'') {
        Some(("", _)) => Err(name),
        Some(pair) => Ok(pair),
        None => Err(""),
    }
}

#[cold]
fn character_error(line: &Line<'_>, at: &str) -> Error {
    let prefix = weavon_core::shared::str_to(&line.text, line.text.len() - at.len());
    let column = prefix.chars().count() + 1;
    let ch = at.chars().next().unwrap_or('\n');
    let source = if line.source.is_empty() {
        String::new()
    } else {
        weavon_data::debug_str_suffix(&line.source, " ")
    };
    let excerpt = if line.source.is_empty() {
        weavon_data::concat5("\n", &line.text, "\n", &" ".repeat(column - 1), "^")
    } else {
        String::new()
    };
    crate::parse_err_fmt(format_args!(
        "Error at {source}(line {}, column {column}):\nunexpected {ch:?}{excerpt}",
        line.number
    ))
}

pub(crate) fn prepare_lines(lines: &mut [Line<'_>], man: bool, ctx: &mut Context) -> Result<()> {
    for line in lines {
        if ctx.compat_mode().is_compat() && line.text.contains("\\C") {
            let mut rest = &*line.text;
            while let Some((_, escape)) = rest.split_once('\\') {
                if let Some(tail) = escape.strip_prefix('C') {
                    let (_, after) = quoted_name(tail)
                        .map_err(|at| character_error(line, if man { escape } else { at }))?;
                    rest = after;
                } else {
                    let mut chars = escape.chars();
                    chars.next();
                    rest = chars.as_str();
                }
            }
        }
        if !line.text.contains("\\n") {
            continue;
        }
        let skip_until = if man {
            conditional_groff_register_end(line)
        } else {
            0
        };
        let text = &line.text;
        let prefix = weavon_core::shared::str_to(text, skip_until);
        let mut out = String::with_capacity(text.len());
        out.push_str(prefix);
        let mut col = prefix.chars().count() as u32 + 1;
        let mut rest = weavon_core::shared::str_from(text, skip_until);
        let mut changed = false;
        while let Some((before, after_bs)) = rest.split_once('\\') {
            out.push_str(before);
            col = col.saturating_add(before.chars().count() as u32);
            if let Some(after_n) = after_bs.strip_prefix('n') {
                let (_, tail) = name(after_n);
                let consumed = after_bs.len() - tail.len();
                let skipped = weavon_core::shared::str_to(
                    weavon_core::shared::str_from(rest, before.len()),
                    1 + consumed,
                );
                let pos = line.pos(col.saturating_add(2));
                ctx.report(weavon_core::LogMessage::SkippedContent(
                    weavon_core::shared::text_from(skipped),
                    pos,
                ));
                col = col.saturating_add(skipped.chars().count() as u32);
                rest = tail;
                changed = true;
            } else if let Some(ch) = after_bs.chars().next() {
                out.push('\\');
                out.push(ch);
                col = col.saturating_add(2);
                rest = weavon_core::shared::str_from(after_bs, ch.len_utf8());
            } else {
                out.push('\\');
                rest = "";
            }
        }
        if changed {
            out.push_str(rest);
            line.expand(out);
        }
    }
    Ok(())
}

fn conditional_groff_register_end(line: &Line<'_>) -> usize {
    let (mac, rest) = line.request(true);
    if !matches!(mac, "if" | "ie") {
        return 0;
    }
    let cond = rest.split([' ', '\t']).next().unwrap_or("");
    let bare = cond.strip_prefix('!').unwrap_or(cond);
    if matches!(bare, "\\n(.g" | "\\n[.g]") {
        let rest_start = line.text.len().saturating_sub(rest.len());
        rest_start + cond.len()
    } else {
        0
    }
}

pub(crate) fn attr(class: &str) -> Attr {
    Attr {
        classes: vec![weavon_core::shared::text_from(class)],
        ..Attr::default()
    }
}

pub(crate) fn depth(depth: usize, limit: usize) -> Result<()> {
    if depth > limit {
        return Err(crate::BoxError::from(Error::Parse(
            weavon_core::shared::text_from("The roff nesting depth exceeds the limit."),
        )));
    }
    Ok(())
}

pub(crate) fn charge_cells(count: usize, remaining: &mut usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| crate::parse_err("The roff table exceeds the cell limit."))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::line_number;

    #[test]
    fn source_line_numbers_saturate() {
        assert_eq!(line_number(0), 1);
        assert_eq!(line_number(u32::MAX as usize - 1), u32::MAX);
        assert_eq!(line_number(u32::MAX as usize), u32::MAX);
        assert_eq!(line_number(usize::MAX), u32::MAX);
    }
}
