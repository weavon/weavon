use super::*;

/// Truncates `text` to at most `max_bytes` UTF-8 bytes on a char boundary.
pub(super) fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    str_to(text, cut)
}

/// Returns the position after the quoted string that starts at `open`.
pub(super) fn skip_string(bytes: &[u8], open: usize) -> usize {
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

/// Returns the position of the first `separator` at or after `from` that is
/// outside parentheses and quotes, or the end of `bytes`.
pub(super) fn find_top_level(bytes: &[u8], from: usize, separator: u8) -> usize {
    let mut i = from;
    let mut depth = 0usize;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i);
                continue;
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if b == separator && depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    i
}

/// Splits `args` on top-level commas (outside nested parentheses and quotes).
pub(super) fn split_top_level_commas(args: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(args);
    std::iter::from_fn(move || {
        let input = rest.take()?;
        let end = find_top_level(input.as_bytes(), 0, b',');
        rest = input.get(end + 1..);
        Some(str_to(input, end))
    })
}

pub(super) fn parse_css_string(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    let quote = *bytes.get(start)?;
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == quote {
            return Some((out, i + 1));
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            let esc = bytes[i];
            match esc {
                b'n' | b'r' => {
                    out.push(' ');
                    i += 1;
                }
                b't' => {
                    out.push(' ');
                    i += 1;
                }
                b'"' | b'\'' | b'\\' => {
                    out.push(esc as char);
                    i += 1;
                }
                c if c.is_ascii_hexdigit() => {
                    let hex_start = i;
                    while i < bytes.len() && i - hex_start < 6 && bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    if let Ok(code) = u32::from_str_radix(str_range(s, hex_start, i), 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
                    }
                    if bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                        i += 1;
                    }
                }
                _ => {
                    let ch = str_from(s, i).chars().next().unwrap_or('\0');
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        let ch = str_from(s, i).chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    Some((out, i))
}

pub(super) fn scan_parens(s: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = open + 1;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i);
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((str_range(s, open + 1, i), i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(super) fn is_css_ident(s: &str) -> bool {
    let start = s.strip_prefix('-').unwrap_or(s);
    start
        .as_bytes()
        .first()
        .is_some_and(|b| !b.is_ascii() || b.is_ascii_alphabetic() || matches!(b, b'_' | b'-'))
        && s.bytes()
            .all(|b| !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn split_tokens(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (idx, c) in value.char_indices() {
        match c {
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth += 1;
            }
            ')' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth = depth.saturating_sub(1);
            }
            c if c.is_ascii_whitespace() && depth == 0 => {
                if let Some(from) = start.take() {
                    out.push(str_range(value, from, idx));
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }
    if let Some(from) = start {
        out.push(str_from(value, from));
    }
    out
}

/// Strips `/* ... */` comments while preserving string literals (`"..."` and `'...'`).
pub(super) fn strip_comments(css: &str) -> std::borrow::Cow<'_, str> {
    if !css.contains("/*") {
        return std::borrow::Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let mut kept = 0;
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => i = skip_string(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str(str_range(css, kept, i));
                i = str_from(css, i + 2)
                    .find("*/")
                    .map_or(css.len(), |len| i + len + 4);
                kept = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(str_from(css, kept));
    std::borrow::Cow::Owned(out)
}

/// Scans the next top-level `prelude { body }` block, handling nested `{ ... }`
/// blocks and quoted strings.
pub(super) fn next_block(css: &str) -> Option<(&str, &str, &str)> {
    let css = css.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ';');
    let bytes = css.as_bytes();
    let mut i = 0;
    let mut open = None;
    let mut depth = 0usize;
    let mut close = bytes.len();
    while let Some(&b) = bytes.get(i) {
        match b {
            b'"' | b'\'' => {
                i = skip_string(bytes, i);
                continue;
            }
            b';' if open.is_none() => {
                let prelude = str_to(css, i).trim();
                if !prelude.is_empty() {
                    return Some((prelude, "", str_from(css, i + 1)));
                }
            }
            b'{' => {
                open = open.or(Some(i));
                depth += 1;
            }
            b'}' if depth == 1 => {
                close = i;
                break;
            }
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    let open = open?;
    let prelude = str_to(css, open);
    let body = str_range(css, open + 1, close);
    let after = if close < bytes.len() {
        str_from(css, close + 1)
    } else {
        ""
    };
    Some((prelude, body, after))
}
