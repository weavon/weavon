use weavon_core::Text;
use weavon_core::shared::has_byte;

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind as TokenKind, PANDOC};

const MEMCHR_MIN_LEN: usize = 256;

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
                let mut lowercase = Text::from(name.as_ref());
                lowercase.make_ascii_lowercase();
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
    let special = |byte: u8| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'');
    if text.len() < MEMCHR_MIN_LEN || b"&<>\"'".iter().any(|&byte| has_byte(text, byte)) {
        while let Some(index) = text.bytes().position(special) {
            let (plain, rest) = text.split_at(index);
            let (escaped, rest) = rest.split_at(1);
            out.push_str(plain);
            weavon_tagsoup::escape_into(escaped, out);
            text = rest;
        }
    }
    out.push_str(text);
}
