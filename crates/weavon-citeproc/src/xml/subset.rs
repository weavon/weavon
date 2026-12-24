//! The internal subset of a document type declaration.

use std::collections::HashSet;

use super::{is_name_char, skip_space};

#[cfg(test)]
thread_local! {
    /// The bytes that the reader of the internal subset looks at.
    pub(super) static SUBSET_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts bytes that the reader of the internal subset looks at.
fn step(_bytes: usize) {
    #[cfg(test)]
    SUBSET_STEPS.with(|steps| steps.set(steps.get() + _bytes));
}

/// The byte offset and the contexts of an error in a document type declaration.
pub(super) type SubsetError = (usize, &'static [&'static str]);

/// Returns the text after `PUBLIC "ID" "URI"` or `SYSTEM "URI"`.
pub(super) fn after_external_id(text: &str) -> Option<&str> {
    let (literals, mut rest) = match text.strip_prefix("PUBLIC") {
        Some(rest) => (2, rest),
        None => (1, text.strip_prefix("SYSTEM")?),
    };
    for _ in 0..literals {
        rest = skip_space(rest);
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest = rest.get(1..)?.split_once(quote)?.1;
    }
    Some(rest)
}

/// Reads the internal subset of a document type declaration, which starts at
/// byte `start` of `text`. Returns its entities and the offset after its `]`.
/// The grammar comes from oracle matrices (`tests/replay/parse-errors.txt`,
/// cases `dtd-*`):
///
/// - `<!ENTITY NAME "VALUE">` defines an entity. Another form is markup that
///   defines nothing.
/// - `<!--` skips through the next `-->`. When the rest of the subset is an
///   error on this path, it is markup.
/// - Other markup `<...>` skips to its `>`, over quoted strings. A `<` or a
///   `]` before that `>` is an error.
/// - Other text skips to the next `<` or `]`. A `>` in it is an error.
///
/// Oracle: each error shows the position of the first item of the subset.
pub(super) fn parse_subset(
    text: &str,
    start: usize,
) -> Result<(Vec<(String, String)>, usize), SubsetError> {
    let mut entities = Vec::new();
    // The comments that can still be markup, with the number of entities
    // before each.
    let mut comments: Vec<(usize, usize)> = Vec::new();
    // A second path to an item fails as the first path did.
    let mut seen = HashSet::new();
    // The start and the result of the last search for `-->`.
    let mut search: Option<(usize, Option<usize>)> = None;
    let mut first_item = None;
    let mut at = start;
    loop {
        let found = text.get(at..).and_then(|rest| rest.find(['<', ']', '>']));
        step(found.unwrap_or(text.len() - at));
        let first = *first_item.get_or_insert(found.map_or(start, |found| at + found));
        let item = found.map_or(text.len(), |found| at + found);
        let rest = text.get(item..).unwrap_or("");
        let mut end = if rest.is_empty() || !seen.insert(item) {
            None
        } else if rest.starts_with(']') {
            return Ok((entities, item + 1));
        } else if let Some(comment) = rest.strip_prefix("<!--") {
            let from = item + "<!--".len();
            if search.is_none_or(|(start, end)| from < start || end.is_some_and(|end| end < from)) {
                let found = comment.find("-->");
                step(found.unwrap_or(comment.len()));
                search = Some((from, found.map(|found| from + found)));
            }
            comments.push((item, entities.len()));
            search.and_then(|(_, end)| Some(end? + "-->".len()))
        } else if rest.starts_with('<') {
            entities.extend(entity(rest));
            markup_end(text, item + 1)
        } else {
            None
        };
        at = loop {
            if let Some(end) = end {
                break end;
            }
            let (comment, known) = comments.pop().ok_or((first, &["DOCTYPE"][..]))?;
            entities.truncate(known);
            end = markup_end(text, comment + 1);
        };
    }
}

/// The offset after the `>` that ends the markup around `at`, over quoted
/// strings. `None` for a `<` or a `]` before the `>`, an unclosed quote, or
/// no `>`.
fn markup_end(text: &str, mut at: usize) -> Option<usize> {
    loop {
        let index = at + text.get(at..)?.find(['"', '\'', '>', '<', ']'])?;
        step(index + 1 - at);
        at = index + 1;
        match text.as_bytes().get(index) {
            Some(b'>') => return Some(at),
            Some(&quote @ (b'"' | b'\'')) => {
                let close = text.get(at..)?.find(char::from(quote))? + 1;
                step(close);
                at += close;
            }
            _ => return None,
        }
    }
}

/// Reads the entity of `<!ENTITY NAME "VALUE" >` at the start of `text`.
fn entity(text: &str) -> Option<(String, String)> {
    let rest = skip_space(text.strip_prefix("<!ENTITY")?);
    let (name, rest) = rest.split_at(rest.find(|c| !is_name_char(c))?);
    let rest = skip_space(rest);
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (value, tail) = rest.get(1..)?.split_once(quote)?;
    (!name.is_empty() && skip_space(tail).starts_with('>'))
        .then(|| (name.to_owned(), value.to_owned()))
}
