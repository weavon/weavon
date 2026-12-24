use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::has_byte;

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind as TokenKind, PANDOC};

/// Appends borrowed tokens as `weavon_tagsoup::render` does.
///
/// `raw` names the open tag whose text has no escapes. It carries over to the next call.
pub(crate) fn render<'a>(
    tokens: &'a [TokenKind<'_>],
    attrs: &[BorrowedAttr<'_>],
    raw: &mut Option<&'a str>,
    out: &mut String,
) {
    let mut tokens = tokens.iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenKind::Open(name, range) => {
                let lowercase = if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
                    Cow::Owned(name.to_ascii_lowercase())
                } else {
                    Cow::Borrowed(name.as_ref())
                };
                let attributes = attrs.get(range.as_range()).unwrap_or_default();
                let empty = matches!(tokens.peek(), Some(TokenKind::Close(close)) if close == name)
                    && (PANDOC.minimize)(&lowercase);
                open_tag(name, attributes, if empty { " />" } else { ">" }, out);
                if empty {
                    tokens.next();
                } else if raw.is_none() && (PANDOC.raw)(&lowercase) {
                    *raw = Some(name);
                }
            }
            TokenKind::Close(name) => {
                if *raw == Some(name) {
                    *raw = None;
                }
                weavon_tagsoup::render_close(name, out);
            }
            TokenKind::Text(text) if raw.is_some() => out.push_str(text),
            TokenKind::Text(text) => escape(text, out),
            TokenKind::Comment(text) => weavon_tagsoup::render_comment(text, out),
        }
    }
}

fn open_tag(name: &str, attributes: &[BorrowedAttr<'_>], end: &str, out: &mut String) {
    out.push('<');
    out.push_str(name);
    for (key, value) in attributes {
        out.push(' ');
        out.push_str(key);
        if key.is_empty() || !value.is_empty() {
            out.push_str(if key.is_empty() { "\"" } else { "=\"" });
            escape(value, out);
            out.push('"');
        }
    }
    if name.starts_with('?') {
        out.push_str(" ?");
    }
    out.push_str(end);
}

fn escape(mut text: &str, out: &mut String) {
    // Without branches, the test costs the same for each byte.
    let special = |byte: u8| {
        (byte == b'&') | (byte == b'<') | (byte == b'>') | (byte == b'"') | (byte == b'\'')
    };
    // A data URI is long and needs no escape. For a long text, `memchr` is faster than the loop.
    if text.len() < 256 || b"&<>\"'".iter().any(|&byte| has_byte(text, byte)) {
        while let Some(index) = text.bytes().position(special) {
            out.push_str(text.at(..index));
            weavon_tagsoup::escape_into(text.at(index..=index), out);
            text = text.at(index + 1..);
        }
    }
    out.push_str(text);
}
