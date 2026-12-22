//! The rules that find the start and the end of a block from one line.

use super::lists::{definition, marker};
use crate::reader::attrs;
use weavon_core::CompatMode;

pub(super) fn heading(line: &str) -> Option<(usize, &str)> {
    let first = line.as_bytes().first()?;
    if !matches!(first, b'=' | b'#') {
        return None;
    }
    let count = line.bytes().take_while(|byte| byte == first).count();
    let title = weavon_core::shared::str_from(line, count)
        .strip_prefix(' ')?
        .trim();
    (!title.is_empty()).then_some((count - 1, title))
}

pub(super) fn attribute_line(text: &str) -> Option<&str> {
    let value = text.strip_prefix('[')?.strip_suffix(']')?;
    (!value.starts_with('[') && !value.contains(']')).then_some(value)
}

pub(super) fn title_line(text: &str) -> Option<&str> {
    let value = text.strip_prefix('.')?;
    value
        .starts_with(|ch: char| !ch.is_whitespace() && ch != '.')
        .then_some(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fence {
    Comment,
    Literal,
    Listing,
    Pass,
    Quote,
    Example,
    Sidebar,
    Open,
    Table,
}

pub(super) fn is_fence(line: &str, delimiter: char) -> bool {
    line.len() >= 4 && line.bytes().all(|ch| ch == delimiter as u8)
}

pub(super) fn fence(line: &str) -> Option<Fence> {
    let first = line.chars().next()?;
    if line == "--" {
        return Some(Fence::Open);
    }
    if matches!(first, '|' | ':' | ',' | '!')
        && weavon_core::shared::str_from(line, 1).starts_with("===")
        && weavon_core::shared::str_from(line, 1)
            .bytes()
            .all(|ch| ch == b'=')
    {
        return Some(Fence::Table);
    }
    if !first.is_ascii() || !is_fence(line, first) {
        return None;
    }
    Some(match first {
        '/' => Fence::Comment,
        '.' => Fence::Literal,
        '-' => Fence::Listing,
        '+' => Fence::Pass,
        '_' => Fence::Quote,
        '=' => Fence::Example,
        '*' => Fence::Sidebar,
        _ => return None,
    })
}

pub(super) fn take_fence<'a, 'b>(
    lines: &'a [&'b str],
    i: &mut usize,
    fence: &str,
) -> (usize, &'a [&'b str]) {
    let position = *i;
    let start = position + 1;
    let end = lines
        .get(start..)
        .unwrap_or_default()
        .iter()
        .position(|line| line.trim_end() == fence)
        .map_or(lines.len(), |end| end + start);
    *i = (end + 1).min(lines.len());
    (position, lines.get(start..end).unwrap_or_default())
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> takes only three
/// apostrophes as a rule.
pub(super) fn horizontal(line: &str, mode: CompatMode) -> bool {
    (line == "'''" || mode.is_native() && line.len() >= 3 && line.bytes().all(|ch| ch == b'\''))
        || weavon_ast::is_name!(line, "---" | "***" | "- - -" | "* * *" | "_ _ _")
}

/// Finds a line that ends a paragraph, or the text of a list item when
/// `sections` is `None`.
///
/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> continues the text
/// over the start of each block that has no blank line before it.
pub(in crate::reader) fn interrupt(line: &str, sections: Option<bool>, mode: CompatMode) -> bool {
    let text = line.trim_end();
    let native = mode.is_native();
    let fence = fence(text);
    text.trim().is_empty()
        || fence == Some(Fence::Comment)
        || attribute_line(text).is_some()
        || (native || sections.is_none()) && (marker(text).is_some() || definition(text).is_some())
        || attrs::macro_args(text, "include::").is_some_and(|(_, value)| value.is_empty())
        || native
            && (fence.is_some()
                || horizontal(text, mode)
                || code_fence(text).is_some()
                || text == "<<<"
                || sections == Some(true) && heading(text).is_some()
                || text.starts_with("[[") && text.ends_with("]]")
                || title_line(text).is_some()
                || ["image::", "video::", "audio::", "toc::"]
                    .into_iter()
                    .any(|name| attrs::macro_args(text, name).is_some()))
}

pub(super) fn admonition(style: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { style,
        "NOTE" => "Note",
        "TIP" => "Tip",
        "IMPORTANT" => "Important",
        "WARNING" => "Warning",
        "CAUTION" => "Caution",
        _ => return None,
    })
}

pub(super) fn code_fence(line: &str) -> Option<(&str, &str)> {
    let count = line.bytes().take_while(|ch| *ch == b'`').count();
    (count >= 3).then(|| {
        (
            weavon_core::shared::str_to(line, count),
            weavon_core::shared::str_from(line, count).trim(),
        )
    })
}

pub(super) fn is_comment(line: &str) -> bool {
    line == "//" || line.starts_with("// ")
}
