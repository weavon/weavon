//! Print-medium evaluation for HTML `media` attributes and CSS `@media` rules.

use crate::shared::str_to;

/// Truncates `text` to at most `max_bytes` UTF-8 bytes on a char boundary.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    str_to(text, cut)
}

/// Result of evaluating a CSS media query list for print output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintMediaEval {
    Applies,
    Skipped,
    Unsupported,
}

/// Evaluates a comma-separated media query list for the print medium.
pub fn evaluate_print_media_query_list(list: &str) -> PrintMediaEval {
    if list.trim().is_empty() {
        return PrintMediaEval::Applies;
    }
    let mut outcome = PrintMediaEval::Skipped;
    for query in split_top_level_commas(list) {
        match evaluate_media_query(query.trim()) {
            PrintMediaEval::Applies => return PrintMediaEval::Applies,
            PrintMediaEval::Unsupported => outcome = PrintMediaEval::Unsupported,
            PrintMediaEval::Skipped => {}
        }
    }
    outcome
}

fn evaluate_media_query(query: &str) -> PrintMediaEval {
    let mut tokens = query.split_ascii_whitespace();
    let Some(first) = tokens.next() else {
        return PrintMediaEval::Unsupported;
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
        return PrintMediaEval::Unsupported;
    }
    let print = media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("print");
    if print != negate {
        PrintMediaEval::Applies
    } else {
        PrintMediaEval::Skipped
    }
}

/// Returns `true` when `s` is a plain CSS identifier.
pub fn is_css_ident(s: &str) -> bool {
    let start = s.strip_prefix('-').unwrap_or(s);
    start
        .as_bytes()
        .first()
        .is_some_and(|b| !b.is_ascii() || b.is_ascii_alphabetic() || matches!(b, b'_' | b'-'))
        && s.bytes()
            .all(|b| !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Returns the position after the quoted string that starts at `open`.
pub fn skip_string(bytes: &[u8], open: usize) -> usize {
    let quote = bytes.get(open);
    let mut i = open + 1;
    while let Some(b) = bytes.get(i) {
        i += 1;
        if Some(b) == quote {
            break;
        }
        if *b == b'\\' && i < bytes.len() {
            i += 1;
        }
    }
    i
}

fn find_top_level_comma(bytes: &[u8]) -> usize {
    let mut i = 0;
    let mut depth = 0usize;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i);
                continue;
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    i
}

fn split_top_level_commas(args: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(args);
    std::iter::from_fn(move || {
        let input = rest.take()?;
        let end = find_top_level_comma(input.as_bytes());
        rest = input.get(end + 1..);
        Some(str_to(input, end))
    })
}
