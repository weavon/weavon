//! The internal subset of a document type declaration.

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

/// The place and the contexts of an error in a document type declaration.
pub(super) type SubsetError = (usize, &'static [&'static str]);

/// Reads the internal subset of a document type declaration from byte `at`
/// of `body` (the text between `<!DOCTYPE` and the final `>`). The
/// grammar comes from oracle matrices (`tests/replay/parse-errors.txt`, cases `dtd-*`):
///
/// - `<!ENTITY NAME "VALUE">` defines an entity. After the name, another
///   form is skipped as markup and defines nothing. A missing name is an
///   error.
/// - `<!--` skips through the next `-->`; with no `-->`, it is markup.
/// - Other markup `<...>` skips to its `>`, over quoted strings. A `<` or a
///   `]` before that `>` is an error.
/// - Other text skips to the next `<` or `]`; a `>` in it is an error.
///
/// The upstream parser is recursive, so each error shows the position of
/// the first markup item of the subset, or the place of the error when text
/// comes before any markup. Text after the closing `]` shows its own position.
pub(super) fn parse_subset(body: &str, start: usize) -> Result<Vec<(String, String)>, SubsetError> {
    const DOCTYPE: &[&str] = &["DOCTYPE"];
    let mut first_markup: Option<usize> = None;
    let mut at = start;
    let mut entities = Vec::new();
    // A search for `-->` that failed once fails at each later position too.
    let mut no_comment_end = false;
    loop {
        let rest = body.get(at..).unwrap_or("");
        let fail = (first_markup.unwrap_or(at), DOCTYPE);
        match rest.as_bytes().first() {
            None => return Err(fail),
            Some(b']') => {
                let tail = rest.get(1..).unwrap_or("");
                let after = at + 1 + (tail.len() - tail.trim_start().len());
                return if after == body.len() {
                    Ok(entities)
                } else {
                    Err((after, &["DOCTYPE", "'>'"]))
                };
            }
            Some(b'<') => {
                first_markup.get_or_insert(at);
                let fail = (first_markup.unwrap_or(at), DOCTYPE);
                let comment_end = match rest.strip_prefix("<!--") {
                    Some(comment) if !no_comment_end => {
                        let end = comment.find("-->");
                        no_comment_end = end.is_none();
                        step(end.unwrap_or(comment.len()));
                        end.map(|end| 4 + end + 3)
                    }
                    _ => None,
                };
                let length = match (comment_end, rest.strip_prefix("<!ENTITY")) {
                    (Some(length), _) => length,
                    (None, Some(declaration)) => {
                        let (entity, length) = entity_declaration(declaration).ok_or(fail)?;
                        if entity.is_some() {
                            entities.extend(entity);
                            length
                        } else {
                            length + skip_markup(rest.get(length..).unwrap_or("")).ok_or(fail)?
                        }
                    }
                    (None, None) => 1 + skip_markup(rest.get(1..).unwrap_or("")).ok_or(fail)?,
                };
                step(length);
                at += length;
            }
            Some(_) => {
                let length = rest.find(['<', ']', '>']).unwrap_or(rest.len());
                if rest.get(length..).is_some_and(|s| s.starts_with('>')) {
                    return Err((first_markup.unwrap_or(at + length), DOCTYPE));
                }
                step(length);
                at += length;
            }
        }
    }
}

/// The length of markup up to and including its `>`, over quoted strings.
/// `None` for a `<` or a `]` before the `>`, an unclosed quote, or no `>`.
fn skip_markup(text: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text.get(at..)?.find(['"', '\'', '>', '<', ']']) {
        let index = at + found;
        match text.as_bytes().get(index) {
            Some(b'>') => return Some(index + 1),
            Some(&quote @ (b'"' | b'\'')) => {
                let close = text.get(index + 1..)?.find(char::from(quote))?;
                at = index + 1 + close + 1;
            }
            _ => return None,
        }
    }
    None
}

/// The rest of `<!ENTITY`: the entity, if the declaration has the form
/// `NAME "VALUE" >`, and the length that was read including `<!ENTITY`.
/// `None` means that the name is missing.
fn entity_declaration(text: &str) -> Option<(Option<(String, String)>, usize)> {
    let read = |rest: &str| "<!ENTITY".len() + text.len() - rest.len();
    let rest = skip_space(text);
    let name_length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
    if name_length == 0 {
        return None;
    }
    let (name, rest) = rest.split_at_checked(name_length)?;
    let rest = skip_space(rest);
    let Some(quote) = rest.chars().next().filter(|q| matches!(q, '"' | '\'')) else {
        return Some((None, read(rest)));
    };
    let Some((value, tail)) = rest.get(1..).and_then(|s| s.split_once(quote)) else {
        return Some((None, read(rest)));
    };
    let after = skip_space(tail);
    match after.strip_prefix('>') {
        Some(end) => Some((Some((name.to_owned(), value.to_owned())), read(end))),
        None => Some((None, read(after))),
    }
}
