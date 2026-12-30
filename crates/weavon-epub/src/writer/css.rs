use std::borrow::Cow;

use weavon_core::{Context, LogMessage};

use super::resources::{Resources, fetch, font_file};
use crate::CrateResult as Result;
use crate::path;

const MAX_IMPORT_DEPTH: usize = 8;

pub(super) fn package(
    css: &str,
    source: &str,
    fonts: &[weavon_ast::Text],
    resources: &mut Resources,
    context: &mut Context,
) -> Result<String> {
    let mut sheet = Sheet {
        fonts,
        resources,
        context,
    };
    sheet.rewrite(css, source, 0)
}

struct Sheet<'a> {
    fonts: &'a [weavon_ast::Text],
    resources: &'a mut Resources,
    context: &'a mut Context,
}

impl Sheet<'_> {
    fn rewrite(&mut self, css: &str, source: &str, depth: usize) -> Result<String> {
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(at) = rest.find(['/', '\\', '"', '\'', '@', 'u', 'U']) {
            let (before, tail) = rest.split_at(at);
            out.push_str(before);
            let after_name = out.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
            if !after_name && let Some((url, end)) = url_function(tail) {
                match self.url(&unescape(url), source)? {
                    None => out.push_str(tail.strip_suffix(end).unwrap_or(tail)),
                    Some(url) if url.is_empty() => out.push_str("none"),
                    Some(url) => weavon_data::push3(&mut out, "url(\"", &url, "\")"),
                }
                rest = end;
            } else if let Some((url, media, end)) = import(tail) {
                self.import(&unescape(url), media, source, depth, &mut out)?;
                rest = end;
            } else {
                let length = skip_length(tail);
                let (skipped, end) = tail.split_at(length);
                out.push_str(skipped);
                rest = end;
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    /// Returns `None` when the `url()` names no file, and an empty path when
    /// the file is missing.
    #[inline(never)]
    fn url(&mut self, url: &str, source: &str) -> Result<Option<String>> {
        let font = url.strip_prefix("../fonts/").map(path::decode);
        if let Some(name) = font
            && self.fonts.iter().any(|font| path::basename(font) == name)
        {
            return Ok(Some(weavon_data::concat2("../fonts/", &font_file(&name))));
        }
        if url.starts_with('#') || has_data_scheme(url) {
            return Ok(None);
        }
        self.resources
            .package(&relative_to(source, url), self.context)
            .map(Some)
    }

    #[inline(never)]
    fn import(
        &mut self,
        url: &str,
        media: &str,
        source: &str,
        depth: usize,
        out: &mut String,
    ) -> Result<()> {
        let file = relative_to(source, url);
        let css = if depth < MAX_IMPORT_DEPTH {
            fetch(&file, self.context)
                .ok()
                .and_then(|fetched| String::from_utf8(fetched.contents).ok())
        } else {
            None
        };
        let Some(css) = css else {
            self.context
                .report(LogMessage::resource_not_found(url, &file));
            return Ok(());
        };
        self.resources.charge(css.len())?;
        let css = self.rewrite(&css, &file, depth + 1)?;
        if media.is_empty() {
            out.push_str(&css);
        } else {
            weavon_data::push_slices(out, &["@media ", media, " {\n", &css, "\n}"]);
        }
        Ok(())
    }
}

fn relative_to(source: &str, url: &str) -> String {
    if path::external(url) || url.starts_with('/') {
        return url.to_owned();
    }
    let url = url.split(['?', '#']).next().unwrap_or(url);
    path::join(path::parent(source), url)
}

fn has_data_scheme(url: &str) -> bool {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme);
    scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("data"))
}

fn url_function(text: &str) -> Option<(&str, &str)> {
    let start = text.get(..4)?;
    if !start.eq_ignore_ascii_case("url(") {
        return None;
    }
    let argument = text.get(4..)?.trim_start();
    match quoted(argument) {
        Some((url, end)) => Some((url, end.trim_start().strip_prefix(')')?)),
        None => split_at_unescaped(argument, ')').map(|(url, end)| (url.trim_end(), end)),
    }
}

fn import(text: &str) -> Option<(&str, &str, &str)> {
    if !text.get(..7)?.eq_ignore_ascii_case("@import") {
        return None;
    }
    let rule = text.get(7..)?.trim_start();
    let (url, end) = url_function(rule).or_else(|| quoted(rule))?;
    let (media, end) = end.split_once(';').unwrap_or((end, ""));
    Some((url, media.trim(), end))
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    split_at_unescaped(text.get(1..)?, quote)
}

fn split_at_unescaped(text: &str, end: char) -> Option<(&str, &str)> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == end {
            return Some((text.get(..at)?, chars.as_str()));
        }
    }
    None
}

/// CSS Syntax Module Level 3, section 4.3.7, defines the escapes.
fn unescape(text: &str) -> Cow<'_, str> {
    let Some((before, mut rest)) = text.split_once('\\') else {
        return Cow::Borrowed(text);
    };
    let mut out = before.to_owned();
    loop {
        let digits = rest.bytes().take(6).take_while(u8::is_ascii_hexdigit);
        let (number, after) = rest.split_at(digits.count());
        let mut chars = after.chars();
        if let Ok(number) = u32::from_str_radix(number, 16) {
            let c = char::from_u32(number).filter(|c| *c != '\0');
            out.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
            rest = after.strip_prefix(char::is_whitespace).unwrap_or(after);
        } else {
            out.extend(chars.next().filter(|c| *c != '\n'));
            rest = chars.as_str();
        }
        let Some((before, next)) = rest.split_once('\\') else {
            out.push_str(rest);
            return Cow::Owned(out);
        };
        out.push_str(before);
        rest = next;
    }
}

fn skip_length(text: &str) -> usize {
    let rest = if let Some(comment) = text.strip_prefix("/*") {
        comment.split_once("*/").map_or("", |(_, rest)| rest)
    } else if let Some((_, rest)) = quoted(text) {
        rest
    } else {
        let mut chars = text.chars();
        if chars.next() == Some('\\') {
            chars.next();
        }
        chars.as_str()
    };
    text.len() - rest.len()
}
