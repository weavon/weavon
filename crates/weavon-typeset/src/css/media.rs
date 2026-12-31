use super::str_from;
pub(super) use weavon_core::shared::css_media::{
    PrintMediaEval as MediaEval, evaluate_print_media_query_list as evaluate_media_query_list,
};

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
