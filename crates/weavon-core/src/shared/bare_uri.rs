//! Bare URIs in the text of a document. Each Pandoc reader that links a bare
//! URI finds its end by the same rules.

use weavon_ast::ucd;

use super::{is_haskell_space, is_uri_scheme};

/// The longest known scheme has 30 characters.
const SCHEME_LIMIT: usize = 32;

/// Returns the length of the bare URI at the start of `text`, or `None` when
/// `text` does not start with a known scheme and a colon.
///
/// White space, `<` and `>` end a URI. Oracle: the part after `scheme:` does
/// not start with `*`, `_` or `]`. A mark is a run of commas, one of the ASCII
/// signs below, or a character past ASCII that is no letter and no number. It
/// belongs to the URI when a character that is no mark comes next, or when it
/// closes an ASCII bracket around such characters only.
///
/// For example, the URI in `ssh://example.org/a_(b)).` is
/// `ssh://example.org/a_(b)`.
pub fn bare_uri_len(text: &str) -> Option<usize> {
    let scheme = text
        .bytes()
        .take(SCHEME_LIMIT)
        .take_while(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b))
        .count();
    let (scheme, rest) = text.split_at_checked(scheme)?;
    let rest = rest.strip_prefix(':')?;
    let end = rest
        .find(|c: char| is_haskell_space(c) || matches!(c, '<' | '>'))
        .unwrap_or(rest.len());
    let len = uri_len(rest.get(..end)?);
    (len > 0 && is_uri_scheme(scheme)).then_some(scheme.len() + 1 + len)
}

/// Returns the length of the part of a bare URI after `scheme:` in `text`.
fn uri_len(text: &str) -> usize {
    if text.starts_with(['*', '_', ']']) {
        return 0;
    }
    let is_mark = |c: char| {
        if c.is_ascii() {
            ".,;:!?\"'()[]{}*^`|~".contains(c)
        } else {
            !ucd::general_category_15_1(c).is_alphanumeric()
        }
    };
    let mut last_mark = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !is_mark(c) {
            continue;
        }
        while c == ',' && chars.next_if(|&(_, next)| next == c).is_some() {}
        let closes = last_mark.is_some_and(|(at, open)| {
            matches!((open, c), ('(', ')') | ('[', ']') | ('{', '}')) && start > at + 1
        });
        if !closes && chars.peek().is_none_or(|&(_, next)| is_mark(next)) {
            return start;
        }
        last_mark = Some((start, c));
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Pandoc oracle gave each expected URI, from
    /// `markdown+autolink_bare_uris` and from `rst`.
    #[test]
    fn a_bare_uri_ends_where_pandoc_ends_it() {
        for (text, uri) in [
            ("http://example.org/x]", "http://example.org/x"),
            ("http://example.org/x'", "http://example.org/x"),
            ("http://example.org/x}.", "http://example.org/x"),
            ("http://example.org/x* y", "http://example.org/x"),
            ("http://example.org/x's", "http://example.org/x's"),
            ("http://example.org/x_(y))", "http://example.org/x_(y)"),
            ("http://example.org/{v}/x", "http://example.org/{v}/x"),
            ("http://example.org/<v>/x", "http://example.org/"),
            ("http://example.org/a,,b", "http://example.org/a,,b"),
            ("http://example.org/語。", "http://example.org/語"),
            ("http://example.org/x\u{a0}y", "http://example.org/x"),
            (
                "ssh://git@example.org/x.git.",
                "ssh://git@example.org/x.git",
            ),
            ("doi:10.1000/182)", "doi:10.1000/182"),
            ("view-source:x", "view-source:x"),
            ("HTTP://A", "HTTP://A"),
            ("http://", "http://"),
        ] {
            assert_eq!(bare_uri_len(text), Some(uri.len()), "{text}");
        }
        for text in [
            "",
            "http",
            "http:",
            "http: x",
            "http:.",
            "http:]",
            "http:*x",
            "foo:x",
            "Note: x",
            "x.http://a",
            ":x",
        ] {
            assert_eq!(bare_uri_len(text), None, "{text}");
        }
    }
}
