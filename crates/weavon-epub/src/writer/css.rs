//! Moves the files that a stylesheet names into the package of a native book.

use weavon_core::{Context, LogMessage};

use super::resources::{Resources, fetch, font_file};
use crate::CrateResult as Result;
use crate::path;

/// Stops a stylesheet that imports itself.
const MAX_IMPORTS: usize = 8;

/// Returns the stylesheet with URLs that the package holds. `source` is the
/// path of the stylesheet, and `fonts` has the paths of the embedded fonts.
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
        while let Some(at) = rest.find(['/', '"', '\'', '@', 'u', 'U']) {
            let (before, tail) = rest.split_at(at);
            out.push_str(before);
            let after_name = out.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
            if !after_name && let Some((url, end)) = url_function(tail) {
                match self.url(url, source)? {
                    Some(url) => weavon_data::push3(&mut out, "url(\"", &url, "\")"),
                    None => out.push_str("none"),
                }
                rest = end;
            } else if let Some((url, media, end)) = import(tail) {
                self.import(url, media, source, depth, &mut out)?;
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

    fn url(&mut self, url: &str, source: &str) -> Result<Option<String>> {
        let font = url.strip_prefix("../fonts/").map(path::decode);
        if let Some(name) = font
            && self.fonts.iter().any(|font| path::basename(font) == name)
        {
            return Ok(Some(weavon_data::concat2("../fonts/", &font_file(&name))));
        }
        if url.starts_with('#') || url.starts_with("data:") {
            return Ok(Some(url.to_owned()));
        }
        self.resources
            .package(&relative_to(source, url), self.context)
    }

    /// Writes the imported stylesheet in place of the rule.
    fn import(
        &mut self,
        url: &str,
        media: &str,
        source: &str,
        depth: usize,
        out: &mut String,
    ) -> Result<()> {
        let file = relative_to(source, url);
        let css = if depth < MAX_IMPORTS {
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

/// Returns the path of a file that the stylesheet `source` names.
fn relative_to(source: &str, url: &str) -> String {
    if path::external(url) || url.starts_with('/') {
        return url.to_owned();
    }
    let url = url.split(['?', '#']).next().unwrap_or(url);
    path::join(path::parent(source), url)
}

/// Splits `url(...)` at the start of the text into the URL and the rest.
fn url_function(text: &str) -> Option<(&str, &str)> {
    let start = text.get(..4)?;
    if !start.eq_ignore_ascii_case("url(") {
        return None;
    }
    let (url, end) = text.get(4..)?.split_once(')')?;
    match quoted(text.get(4..)?.trim_start()) {
        Some((url, end)) => Some((url, end.trim_start().strip_prefix(')')?)),
        None => Some((url.trim(), end)),
    }
}

/// Splits an `@import` rule into the URL, the media query and the rest.
fn import(text: &str) -> Option<(&str, &str, &str)> {
    if !text.get(..7)?.eq_ignore_ascii_case("@import") {
        return None;
    }
    let rule = text.get(7..)?.trim_start();
    let (url, end) = url_function(rule).or_else(|| quoted(rule))?;
    let (media, end) = end.split_once(';').unwrap_or((end, ""));
    Some((url, media.trim(), end))
}

/// Splits a string in quotation marks into its content and the rest.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text.get(1..)?.split_once(quote)
}

/// Returns the length of the comment, the string or the character at the
/// start of the text.
fn skip_length(text: &str) -> usize {
    let rest = if let Some(comment) = text.strip_prefix("/*") {
        comment.split_once("*/").map_or("", |(_, rest)| rest)
    } else if let Some((_, rest)) = quoted(text) {
        rest
    } else {
        text.get(1..).unwrap_or_default()
    };
    text.len() - rest.len()
}
