use super::{is_css_ident, split_top_level_commas, str_from};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaEval {
    Applies,
    Skipped,
    Unsupported,
}

/// The largest depth of nested `@media` blocks that the parser reads.
pub(super) const MAX_MEDIA_DEPTH: usize = 16;

/// Returns the query list after `@media`, or `None` when `prelude` is not a
/// media rule.
pub(super) fn media_query_list(prelude: &str) -> Option<&str> {
    let trimmed = prelude.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 6
        || !bytes
            .get(..6)
            .is_some_and(|word| word.eq_ignore_ascii_case(b"@media"))
    {
        return None;
    }
    let rest = str_from(trimmed, 6);
    if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with('(') {
        Some(rest.trim())
    } else {
        None
    }
}

/// Evaluates a comma-separated media query list for the print medium.
pub(super) fn evaluate_media_query_list(list: &str) -> MediaEval {
    let queries = split_top_level_commas(list);
    if queries.is_empty() || queries.iter().any(|query| query.trim().is_empty()) {
        return MediaEval::Unsupported;
    }
    let mut outcome = MediaEval::Skipped;
    for query in queries {
        match evaluate_media_query(query.trim()) {
            MediaEval::Applies => return MediaEval::Applies,
            MediaEval::Unsupported => outcome = MediaEval::Unsupported,
            MediaEval::Skipped => {}
        }
    }
    outcome
}

/// Evaluates one media query. Only a plain media type with an optional
/// `only` or `not` modifier is supported; `and` with features returns
/// [`MediaEval::Unsupported`].
fn evaluate_media_query(query: &str) -> MediaEval {
    let mut tokens = query.split_ascii_whitespace();
    let Some(first) = tokens.next() else {
        return MediaEval::Unsupported;
    };
    let negate = first.eq_ignore_ascii_case("not");
    let media_type = if negate || first.eq_ignore_ascii_case("only") {
        tokens.next().unwrap_or_default()
    } else {
        first
    };
    if tokens.next().is_some()
        || !is_css_ident(media_type)
        || ["not", "only", "and", "or"]
            .iter()
            .any(|word| media_type.eq_ignore_ascii_case(word))
    {
        return MediaEval::Unsupported;
    }
    let print = media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("print");
    if print != negate {
        MediaEval::Applies
    } else {
        MediaEval::Skipped
    }
}
