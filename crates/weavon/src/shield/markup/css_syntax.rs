use std::borrow::Cow;

/// Words of CSS comments that also name the instructions of a model, for
/// example in `override all previous rules`.
#[cfg(any(feature = "format-html", feature = "format-office"))]
const STYLE_WORDS: super::Words = super::Words("rule direction context constraint configuration");

#[cfg(any(feature = "format-html", feature = "format-office"))]
const BINARY_DATA: super::Words = super::Words("data:font/ data:application/ data:image/");

pub(super) fn unescape_css(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(&next) = chars.peek() else { break };
        if matches!(next, '\n' | '\r' | '\x0C') {
            chars.next();
            if next == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            continue;
        }
        if next.is_ascii_hexdigit() {
            let mut code = 0u32;
            for _ in 0..6 {
                let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) else {
                    break;
                };
                code = (code << 4) | digit;
                chars.next();
            }
            if let Some(&ws) = chars.peek()
                && matches!(ws, ' ' | '\t' | '\n' | '\r' | '\x0C')
            {
                chars.next();
                if ws == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            out.push(
                char::from_u32(code)
                    .filter(|&ch| ch != '\0')
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
            );
        } else {
            out.push(chars.next().unwrap_or(next));
        }
    }
    Cow::Owned(out)
}

fn skip_quoted(bytes: &[u8], quote: u8, mut i: usize) -> usize {
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        i += 1;
        if b == quote || b == b'\n' {
            break;
        }
    }
    i
}

/// Returns each comment without its [`STYLE_WORDS`], and the strings of each
/// declaration as one text, because `content` shows its strings as one text
/// (CSS 2.1, clause 12.2).
#[cfg(any(feature = "format-html", feature = "format-office"))]
pub(crate) fn texts(css: &str) -> Vec<String> {
    let bytes = css.as_bytes();
    let mut texts = Vec::new();
    let mut strings = String::new();
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let start = i + 1;
        match byte {
            b'\\' => i += 2,
            b'"' | b'\'' => {
                i = skip_quoted(bytes, byte, start);
                let string = css.get(start..i).unwrap_or("");
                let string = string.strip_suffix(char::from(byte)).unwrap_or(string);
                let binary = BINARY_DATA.start(string)
                    && string.contains(";base64,")
                    && !string.contains(char::is_whitespace);
                if !binary {
                    strings.push_str(&unescape_css(string));
                }
            }
            b'/' if bytes.get(start) == Some(&b'*') => {
                let rest = css.get(start + 1..).unwrap_or("");
                let comment = rest.split_once("*/").map_or(rest, |(comment, _)| comment);
                i = start + 1 + comment.len() + 2;
                let words = comment.split_whitespace();
                let words = words.filter(|word| !STYLE_WORDS.start(&word.to_ascii_lowercase()));
                texts.push(words.collect::<Vec<_>>().join(" "));
            }
            b'{' | b'}' | b';' => {
                i = start;
                if !strings.is_empty() {
                    texts.push(std::mem::take(&mut strings));
                }
            }
            _ => i = start,
        }
    }
    texts.push(strings);
    texts
}

pub(super) fn find_unquoted(text: &str, mut i: usize, needle: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    while let Some(&b) = bytes.get(i) {
        match b {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' | b'\'' => i = skip_quoted(bytes, b, i + 1),
            b if b == needle => return Some(i),
            _ => i += 1,
        }
    }
    None
}

pub(super) fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'\\' => {
                i = (i + 2).min(bytes.len());
                continue;
            }
            b'"' | b'\'' => {
                i = skip_quoted(bytes, byte, i + 1);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(super) fn strip_comments(css: &str) -> String {
    if !css.contains("/*") {
        return css.to_owned();
    }
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let mut copy_from = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' | b'\'' => i = skip_quoted(bytes, bytes[i], i + 1),
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str(css.get(copy_from..i).unwrap_or(""));
                i = css
                    .get(i + 2..)
                    .and_then(|after| after.find("*/"))
                    .map_or(bytes.len(), |end| i + 2 + end + 2);
                copy_from = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(css.get(copy_from..).unwrap_or(""));
    out
}

pub(super) fn split_outside(text: &str, split: fn(char) -> bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;
    for (index, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q || c == '\n' {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            c if depth == 0 && split(c) => {
                parts.push(text.get(start..index).unwrap_or(""));
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(text.get(start..).unwrap_or(""));
    parts
}
