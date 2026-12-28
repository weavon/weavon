use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{PushCold as _, text_from};

mod resolve;

pub fn source_directory(source: &str) -> &str {
    source.rsplit_once('/').map_or(
        "",
        |(directory, _)| {
            if directory.is_empty() { "/" } else { directory }
        },
    )
}

pub fn rebase_target(target: Text, directory: &str) -> Text {
    if directory.is_empty()
        || target.is_empty()
        || target.starts_with(['#', '/'])
        || target
            .split('/')
            .next()
            .is_some_and(|head| head.contains(':'))
    {
        return target;
    }
    let dir = directory.trim_end_matches('/');
    let mut out = Text::with_capacity(dir.len() + 1 + target.len());
    out.push_str_cold(dir);
    out.push_cold('/');
    out.push_str_cold(&target);
    out
}

/// Normalizes a reference label into `out`: lowercase, with runs of white space as one space.
pub fn normalize_key_into(label: &str, out: &mut Text) {
    out.clear();
    if label.is_ascii() {
        let mut buf = [0u8; 128];
        let mut n = 0usize;
        let mut has_output = false;
        let mut need_space = false;
        for &b in label.as_bytes() {
            if b <= b' ' && matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) {
                if has_output {
                    need_space = true;
                }
            } else {
                if need_space {
                    if n == buf.len() {
                        if let Ok(s) = std::str::from_utf8(&buf[..n]) {
                            out.push_str(s);
                        }
                        n = 0;
                    }
                    *buf.at_mut(n) = b' ';
                    n += 1;
                    need_space = false;
                }
                if n == buf.len() {
                    if let Ok(s) = std::str::from_utf8(&buf[..n]) {
                        out.push_str(s);
                    }
                    n = 0;
                }
                *buf.at_mut(n) = b.to_ascii_lowercase();
                n += 1;
                has_output = true;
            }
        }
        if n > 0
            && let Ok(s) = std::str::from_utf8(buf.at(..n))
        {
            out.push_str(s);
        }
        return;
    }
    let mut need_space = false;
    for c in label.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                need_space = true;
            }
        } else {
            if need_space {
                out.push(' ');
                need_space = false;
            }
            if c.is_ascii() {
                out.push(c.to_ascii_lowercase());
            } else {
                for lc in c.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
}

/// Normalizes a reference label: lowercase, with runs of white space as one space.
pub fn normalize_key(label: &str) -> Text {
    let mut out = Text::with_capacity(label.len());
    normalize_key_into(label, &mut out);
    out
}

/// Escapes the characters of a URL that Pandoc escapes, borrowing when unchanged.
pub fn escape_uri_cow(url: &str) -> Cow<'_, str> {
    let needs_escape = url.chars().any(|c| {
        c.is_whitespace() || matches!(c, '<' | '>' | '|' | '"' | '{' | '}' | '[' | ']' | '^' | '`')
    });
    if !needs_escape {
        return Cow::Borrowed(url);
    }
    Cow::Owned(escape_uri(url).into_string())
}

/// Escapes the characters of a URL that Pandoc escapes.
pub fn escape_uri(url: &str) -> Text {
    let needs_escape = url.chars().any(|c| {
        c.is_whitespace() || matches!(c, '<' | '>' | '|' | '"' | '{' | '}' | '[' | ']' | '^' | '`')
    });
    if !needs_escape {
        return text_from(url);
    }
    let mut out = Text::with_capacity(url.len() + 8);
    for c in url.chars() {
        if c.is_whitespace()
            || matches!(c, '<' | '>' | '|' | '"' | '{' | '}' | '[' | ']' | '^' | '`')
        {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push_cold('%');
                out.push_cold(char::from(HEX[usize::from(b >> 4)]));
                out.push_cold(char::from(HEX[usize::from(b & 0x0f)]));
            }
        } else {
            out.push_cold(c);
        }
    }
    out
}
