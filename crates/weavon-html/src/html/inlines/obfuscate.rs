use std::borrow::Cow;

use weavon_ast::Attr;

use crate::shared::escape_attribute;

#[inline(never)]
pub(super) fn escape_js_body(text: &str, harden: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let rest = &text[i..];
        let Some(c) = rest.chars().next() else {
            break;
        };
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' if bytes.get(i + 1) == Some(&b'/') => {
                out.push_str("<\\/");
                i += 2;
                continue;
            }
            '<' if harden && bytes.get(i..i + 4).is_some_and(|s| s == b"<!--") => {
                out.push_str("<\\!--");
                i += 4;
                continue;
            }
            '<' if harden
                && bytes
                    .get(i..i + 7)
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"<script")) =>
            {
                out.push_str("<\\script");
                i += 7;
                continue;
            }
            '-' if harden && bytes.get(i..i + 3).is_some_and(|s| s == b"-->") => {
                out.push_str("--\\>");
                i += 3;
                continue;
            }
            '\u{2028}' if harden => out.push_str("\\u2028"),
            '\u{2029}' if harden => out.push_str("\\u2029"),
            _ => out.push(c),
        }
        i += c.len_utf8();
    }
    out
}

#[inline(never)]
pub(super) fn format_js_email_attrs(
    attr: &Attr,
    id: Option<&str>,
    harden: bool,
) -> (String, String) {
    let mut class_suffix = String::new();
    for class in &attr.classes {
        class_suffix.push(' ');
        if harden {
            class_suffix.push_str(&escape_js_attr_value(class, true));
        } else {
            class_suffix.push_str(class);
        }
    }
    let mut attributes = String::new();
    let mut push_attr = |key: &str, value: &str| {
        if harden && !is_valid_html_attr_name(key) {
            return;
        }
        attributes.push(' ');
        attributes.push_str(key);
        attributes.push_str("=\"");
        attributes.push_str(&escape_js_attr_value(value, harden));
        attributes.push('"');
    };
    if let Some(id) = id {
        push_attr("id", id);
    }
    for (key, value) in &attr.attributes {
        push_attr(key, value);
    }
    (class_suffix, attributes)
}

#[inline(never)]
fn escape_js_attr_value(value: &str, harden: bool) -> String {
    let escaped = escape_attribute(value, false);
    let mut out = String::with_capacity(escaped.len());
    for c in escaped.chars() {
        match c {
            '\\' => out.push_str("&#92;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\u{2028}' if harden => out.push_str("&#x2028;"),
            '\u{2029}' if harden => out.push_str("&#x2029;"),
            _ => out.push(c),
        }
    }
    out
}

#[inline(never)]
fn is_valid_html_attr_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            !b.is_ascii_control()
                && !b.is_ascii_whitespace()
                && !matches!(b, b'"' | b'\'' | b'>' | b'<' | b'/' | b'=' | b'\\')
        })
        && !name.contains(['\u{2028}', '\u{2029}'])
}

#[inline(never)]
pub(super) fn escape_ascii_tag_prefix<'a>(
    text: &'a str,
    needle: &[u8],
    replacement: &str,
) -> Cow<'a, str> {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    while let Some(rel) = text[i..].find('<') {
        let pos = i + rel;
        if bytes
            .get(pos..pos + needle.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle))
        {
            if out.is_empty() {
                out.reserve(text.len() + 8);
            }
            out.push_str(&text[last..pos]);
            out.push_str(replacement);
            i = pos + needle.len();
            last = i;
        } else {
            i = pos + 1;
        }
    }
    if out.is_empty() {
        Cow::Borrowed(text)
    } else {
        out.push_str(&text[last..]);
        Cow::Owned(out)
    }
}

pub(super) fn obfuscate_markup(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() * 4);
    let mut rest = xml;
    while !rest.is_empty() {
        let (part, after) = if rest.starts_with('<') {
            let end = rest.find('>').map_or(rest.len(), |i| i + 1);
            let (tag, after) = rest.split_at(end);
            out.push_str(tag);
            (None, after)
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let (text, after) = rest.split_at(end);
            (Some(text), after)
        };
        if let Some(text) = part {
            out.push_str(&obfuscate(&decode_references(text)));
        }
        rest = after;
    }
    out
}

fn decode_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        let (before, reference) = rest.split_at(start);
        out.push_str(before);
        let decoded = reference.find(';').and_then(|end| {
            let name = reference.get(1..end)?;
            let c = weavon_ast::match_name! { name,
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => name.strip_prefix('#')?.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, end + 1))
        });
        match decoded {
            Some((c, length)) => {
                out.push(c);
                rest = reference.get(length..).unwrap_or_default();
            }
            None => {
                out.push('&');
                rest = reference.get(1..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

pub(in crate::html) fn obfuscate(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 6);
    for c in text.chars() {
        let code = u32::from(c);
        if code % 2 == 1 {
            out.push_str("&#x");
            let mut buf = [0u8; 8];
            let mut n = code;
            let mut len = 0;
            loop {
                buf[len] = b"0123456789abcdef"[(n & 0xf) as usize];
                len += 1;
                n >>= 4;
                if n == 0 {
                    break;
                }
            }
            while len > 0 {
                len -= 1;
                out.push(char::from(buf[len]));
            }
            out.push(';');
        } else {
            out.push_str("&#");
            let mut buf = [0u8; 10];
            let mut n = code;
            let mut len = 0;
            loop {
                buf[len] = b'0' + (n % 10) as u8;
                len += 1;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            while len > 0 {
                len -= 1;
                out.push(char::from(buf[len]));
            }
            out.push(';');
        }
    }
    out
}
