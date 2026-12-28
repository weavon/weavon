use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Attr, Block, Inline};
use weavon_core::shared::is_haskell_alphanum;

use crate::inlines::wrapper_key;

pub(crate) fn merge(target: &mut Attr, other: Attr) {
    if !other.id.is_empty() {
        target.id = other.id;
    }
    target.classes.extend(other.classes);
    for (key, value) in other.attributes {
        if let Some((_, old)) = target.attributes.iter_mut().find(|(k, _)| *k == key) {
            *old = value;
        } else {
            target.attributes.push((key, value));
        }
    }
}

pub(crate) fn block(attr: Attr, block: Block, exact: bool) -> Block {
    if attr.is_empty() {
        return block;
    }
    let mut block = block;
    let old = match &mut block {
        Block::CodeBlock(b) => &mut b.0,
        Block::Header(b) => &mut b.1,
        Block::Div(b) => &mut b.0,
        Block::Figure(b) => &mut b.0,
        Block::Table(table) => {
            merge(&mut table.attr, attr);
            return block;
        }
        _ => return Block::div(wrapper(attr, exact), vec![block]),
    };
    let mut attr = attr;
    merge(&mut attr, std::mem::take(old));
    *old = attr;
    block
}

fn wrapper(mut attr: Attr, exact: bool) -> Attr {
    let key = wrapper_key(exact);
    if attr.get(key).is_some() {
        return attr;
    }
    attr.attributes.insert_at(
        0,
        (
            weavon_core::shared::text_from(key),
            weavon_core::shared::text_from("1"),
        ),
    );
    attr
}

pub(crate) fn inline(attr: Attr, mut inline: Inline, exact: bool) -> Inline {
    if attr.is_empty() {
        return inline;
    }
    let old = match &mut inline {
        Inline::Code(b) => &mut b.0,
        Inline::Image(b) | Inline::Link(b) => &mut b.0,
        Inline::Span(b) => &mut b.0,
        _ => return Inline::span(wrapper(attr, exact), vec![inline]),
    };
    merge(old, attr);
    inline
}

#[cfg(test)]
std::thread_local! {
    static PARSE_STATS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
pub(crate) fn take_parse_stats() -> (usize, usize) {
    PARSE_STATS.with(|stats| stats.replace((0, 0)))
}

pub(crate) fn parse(mut text: &str) -> Option<(Attr, &str)> {
    #[cfg(test)]
    PARSE_STATS.with(|stats| {
        let (calls, bytes) = stats.get();
        stats.set((calls + 1, bytes + text.len()));
    });
    text = text.strip_prefix('{')?;
    let mut attr = Attr::default();
    loop {
        text = text.trim_start();
        if let Some(rest) = text.strip_prefix('}') {
            return Some((attr, rest));
        }
        if let Some(comment) = text.strip_prefix('%') {
            let end = comment.find(['%', '}'])?;
            let rest = weavon_core::shared::str_from(comment, end);
            text = rest.strip_prefix('%').unwrap_or(rest);
            continue;
        }
        let first = text.as_bytes().first().copied()?;
        if matches!(first, b'#' | b'.') {
            let body = weavon_core::shared::str_from(text, 1);
            let end = body
                .find(|c: char| c.is_whitespace() || matches!(c, '}' | '{' | '=' | '"'))
                .unwrap_or(body.len());
            if end == 0 {
                return None;
            }
            let name = weavon_core::shared::text_from(weavon_core::shared::str_to(body, end));
            if first == b'#' {
                attr.id = name;
            } else {
                attr.classes.push(name);
            }
            text = body.get(end..).unwrap_or_default();
            continue;
        }
        let end = text.find(|c: char| c.is_whitespace() || matches!(c, '=' | '}' | '{'))?;
        let key = weavon_core::shared::str_to(text, end);
        if key.is_empty()
            || !key
                .chars()
                .all(|c| is_haskell_alphanum(c) || matches!(c, '_' | '-' | ':'))
        {
            return None;
        }
        let body = weavon_core::shared::str_from(text, end).strip_prefix('=')?;
        let value;
        if let Some(body) = body.strip_prefix('"') {
            let mut chars = body.chars();
            let mut result = String::new();
            let mut in_space = false;
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => {
                        in_space = false;
                        result.push(chars.next().unwrap_or('\\'));
                    }
                    ' ' | '\t' | '\n' | '\r' => {
                        if !in_space {
                            result.push(' ');
                            in_space = true;
                        }
                    }
                    c => {
                        in_space = false;
                        result.push(c);
                    }
                }
            }
            text = chars.as_str();
            value = result;
        } else {
            let end = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':')))
                .unwrap_or(body.len());
            if end == 0 {
                return None;
            }
            value = body.get(..end).unwrap_or_default().into();
            text = body.get(end..).unwrap_or_default();
        }
        attr.attributes.push((
            weavon_core::shared::text_from(key),
            weavon_core::shared::text_owned(value),
        ));
    }
}
