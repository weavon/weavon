use super::{is_css_ident, split_tokens, split_top_level_commas, str_from};

/// The evaluation of a `@media` prelude against the PDF print medium.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaEval {
    /// The rule block applies to the PDF output.
    Applies,
    /// A media type that does not match the print medium.
    Skipped,
    /// A media feature, condition or malformed query that the subset does
    /// not evaluate. The block is skipped. A later diagnostic hook can report
    /// this variant when [`super::parse_sheet`] gets a context.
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
    let tokens = split_tokens(query);
    let mut at = 0usize;
    let mut negate = false;
    if let Some(first) = tokens.first() {
        if first.eq_ignore_ascii_case("not") {
            negate = true;
            at = 1;
        } else if first.eq_ignore_ascii_case("only") {
            at = 1;
        }
    }
    let Some(media_type) = tokens.get(at) else {
        return MediaEval::Unsupported;
    };
    if media_type.starts_with('(') || !is_css_ident(media_type) || tokens.len() != at + 1 {
        return MediaEval::Unsupported;
    }
    let matches_print =
        media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("print");
    let base = if matches_print {
        MediaEval::Applies
    } else {
        MediaEval::Skipped
    };
    if !negate {
        return base;
    }
    match base {
        MediaEval::Applies => MediaEval::Skipped,
        MediaEval::Skipped => MediaEval::Applies,
        MediaEval::Unsupported => MediaEval::Unsupported,
    }
}
