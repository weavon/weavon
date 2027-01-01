//! Embeds external resources in rendered HTML.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;

mod css;
mod data_uri;
mod fetch;
mod index;
mod render;
mod svg;

use weavon_core::{Context, Host};
use weavon_tagsoup::{
    BorrowedAttr, BorrowedTokenKind as TokenKind, BorrowedTokens, tokenize_borrowed,
};

use crate::css::Base;
use crate::data_uri::{data_uri_checked, to_text};
use crate::fetch::{DEADLINE_CHECK_TOKENS, Fetched, Fetcher, Resource, has_data_scheme};
use crate::render::render;

type Result<T> = std::result::Result<T, weavon_core::error::BoxError>;

/// Embeds supported resource references in HTML and reports unsuccessful fetches.
pub fn embed_resources(html: &str, context: &mut Context) -> weavon_core::Result<String> {
    Ok(embed(html, Fetcher::new(context, None))?)
}

/// Embeds HTML resources using a separate host for file and network access.
pub fn embed_resources_with_host(
    html: &str,
    context: &mut Context,
    host: &mut dyn Host,
) -> weavon_core::Result<String> {
    Ok(embed(html, Fetcher::new(context, Some(host)))?)
}

fn embed(html: &str, mut fetcher: Fetcher<'_>) -> Result<String> {
    fetcher.check_deadline()?;
    let BorrowedTokens { tokens, mut attrs } = tokenize_borrowed(html);
    let mut rewritten = Vec::with_capacity(tokens.len());
    let mut tokens = tokens.into_iter().map(|token| token.kind).peekable();
    let mut svgs = svg::Inliner::default();
    let mut steps = 0usize;
    while let Some(token) = tokens.next() {
        if steps.is_multiple_of(DEADLINE_CHECK_TOKENS) {
            fetcher.check_deadline()?;
        }
        steps += 1;
        let TokenKind::Open(name, mut range) = token else {
            rewritten.push(token);
            continue;
        };
        let attributes = attrs.get_mut(range.as_range()).unwrap_or_default();
        if name == "style"
            && let Some(TokenKind::Text(css)) = tokens.peek_mut()
        {
            let (processed, added) =
                css::process(css.as_bytes(), &Base::Document, None, &mut fetcher)?;
            fetcher.charge(added)?;
            let text = to_text(&processed)?;
            *css = Cow::Owned(escape_style_close(&text).into_owned());
            rewritten.push(TokenKind::Open(name, range));
            continue;
        }
        let has_close = matches!(tokens.peek(), Some(TokenKind::Close(close)) if *close == name);
        if let Some(key) = match name.as_ref() {
            "link" => Some("href"),
            "script" => Some("src"),
            _ => None,
        } {
            match external(&name, key, attributes, has_close, &mut fetcher)? {
                External::Unchanged => {}
                External::Reference(uri) => {
                    let kept = move_first(attributes, key, uri);
                    range.len -= (attributes.len() - kept) as u32;
                }
                External::Inline { mime, text } => {
                    range.len = 0;
                    if let (Some(mime), Some(first)) = (mime, attributes.first_mut()) {
                        *first = ("type".into(), mime);
                        range.len = 1;
                    }
                    let tag = if name == "link" { "style" } else { "script" };
                    rewritten.push(TokenKind::Open(tag.into(), range));
                    rewritten.push(TokenKind::Text(text.into()));
                    rewritten.push(TokenKind::Close(tag.into()));
                    if has_close {
                        tokens.next();
                    }
                    continue;
                }
            }
        } else {
            if name == "img"
                && let Some(source) = svg::source(attributes)
                && !has_data_scheme(source)
                && let Fetched::Item(item) = fetcher.fetch(source, attribute(attributes, "type"))?
                && item.mime == "image/svg+xml"
            {
                if has_close {
                    tokens.next();
                }
                svgs.push(rewritten.len(), range, item, has_close);
                continue;
            }
            rewrite_attributes(attributes, &mut fetcher)?;
        }
        rewritten.push(TokenKind::Open(name, range));
    }
    let svgs = svgs.expand(&attrs, &mut fetcher)?;
    let mut output = String::with_capacity(html.len() + fetcher.embedded_bytes());
    let mut raw = None;
    let mut position = 0;
    for svg in &svgs {
        let before = rewritten.at(position..svg.position);
        render(before, &attrs, &mut raw, &mut output);
        render(&svg.tokens, &svg.attrs, &mut raw, &mut output);
        position = svg.position;
    }
    render(rewritten.at(position..), &attrs, &mut raw, &mut output);
    Ok(output)
}

enum External<'a> {
    Unchanged,
    Reference(Cow<'a, str>),
    Inline {
        mime: Option<Cow<'a, str>>,
        text: String,
    },
}

fn external<'a>(
    name: &str,
    key: &str,
    attributes: &[BorrowedAttr<'a>],
    has_close: bool,
    fetcher: &mut Fetcher<'_>,
) -> Result<External<'a>> {
    let Some(url) = value(attributes, key) else {
        return Ok(External::Unchanged);
    };
    let hint = value(attributes, "type");
    let item = match fetcher.fetch(url, hint.map(AsRef::as_ref))? {
        Fetched::Failed | Fetched::Unchanged => return Ok(External::Unchanged),
        Fetched::AlreadyData => return Ok(External::Reference(url.clone())),
        Fetched::Item(item) => item,
    };
    let uri = if name == "link"
        && (attribute(attributes, "rel") == Some("stylesheet") || item.mime.starts_with("text/css"))
    {
        let (processed, _) =
            css::process(&item.bytes, &item.base, Some(&item.import_key), fetcher)?;
        let text = to_text(&processed)?;
        if !contains_tag(&text, b"</") && attribute(attributes, "media").is_none_or(str::is_empty) {
            fetcher.charge(text.len())?;
            return Ok(External::Inline {
                mime: Some("text/css".into()),
                text: text.into_owned(),
            });
        }
        if item.mime.starts_with("text/") {
            data_uri_checked(&item.mime, &processed, fetcher.is_native())?
        } else {
            data_uri_checked(&item.mime, text.as_bytes(), fetcher.is_native())?
        }
    } else if name == "script" && has_close && item.mime.contains("javascript") {
        let text = to_text(&item.bytes)?;
        if !contains_tag(&text, b"</script") {
            fetcher.charge(text.len())?;
            return Ok(External::Inline {
                mime: hint.cloned(),
                text: text.into_owned(),
            });
        }
        data_uri_checked(&item.mime, &item.bytes, fetcher.is_native())?
    } else {
        encode_resource(&item, fetcher)?
    };
    fetcher.charge(uri.len())?;
    Ok(External::Reference(uri.into()))
}

#[inline(never)]
fn escape_style_close(css: &str) -> Cow<'_, str> {
    let bytes = css.as_bytes();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    while let Some(rel) = css.at(i..).find('<') {
        let pos = i + rel;
        if bytes
            .get(pos..pos + 7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"</style"))
        {
            if out.is_empty() {
                out.reserve(css.len() + 16);
            }
            out.push_str(css.at(last..pos));
            out.push_str("<\\2f style");
            i = pos + 7;
            last = i;
        } else {
            i = pos + 1;
        }
    }
    if out.is_empty() {
        Cow::Borrowed(css)
    } else {
        out.push_str(css.at(last..));
        Cow::Owned(out)
    }
}

fn contains_tag(text: &str, start: &[u8]) -> bool {
    text.match_indices('<').any(|(at, _)| {
        text.as_bytes()
            .get(at..at + start.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(start))
    })
}

fn rewrite_attributes(
    attributes: &mut [BorrowedAttr<'_>],
    fetcher: &mut Fetcher<'_>,
) -> Result<()> {
    let hint = value(attributes, "type").cloned();
    for (name, value) in attributes {
        if weavon_ast::is_name!(
            name.as_ref(),
            "src" | "poster" | "data-src" | "data-background-image"
        ) && let Fetched::Item(item) = fetcher.fetch(value, hint.as_deref())?
        {
            let uri = encode_resource(&item, fetcher)?;
            fetcher.charge(uri.len())?;
            *value = uri.into();
        }
    }
    Ok(())
}

#[inline(never)]
fn encode_resource(item: &Resource, fetcher: &mut Fetcher<'_>) -> Result<String> {
    let strict = fetcher.is_native();
    if item.mime.starts_with("text/css") {
        let (processed, _) =
            css::process(&item.bytes, &item.base, Some(&item.import_key), fetcher)?;
        data_uri_checked(&item.mime, &processed, strict)
    } else {
        data_uri_checked(&item.mime, &item.bytes, strict)
    }
}

fn value<'a, 'b>(attributes: &'b [BorrowedAttr<'a>], key: &str) -> Option<&'b Cow<'a, str>> {
    attributes
        .iter()
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn attribute<'b>(attributes: &'b [BorrowedAttr<'_>], key: &str) -> Option<&'b str> {
    value(attributes, key).map(AsRef::as_ref)
}

fn move_first<'a>(attributes: &mut [BorrowedAttr<'a>], key: &str, uri: Cow<'a, str>) -> usize {
    let Some(found) = attributes.iter().position(|(name, _)| name == key) else {
        return attributes.len();
    };
    for index in (0..found).rev() {
        attributes.swap(index, index + 1);
    }
    attributes[0].1 = uri;
    let mut kept = 1;
    for index in 1..attributes.len() {
        if attributes.at(index).0 != key {
            attributes.swap(kept, index);
            kept += 1;
        }
    }
    kept
}

#[cfg(test)]
mod tests;
