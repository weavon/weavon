use crate::gather::{Gather as _, Put as _, one};
use std::ops::Range;

use weavon_ast::{Attr, Inline, Target, Text};

/// Finds the TikiWiki markup at the start of `tail` that Pandoc does not
/// support, or a character code. Returns its length and the text for it.
pub(super) fn marker(tail: &str) -> Option<(usize, String)> {
    for (mark, name) in [("^", "boxed"), ("::", "centered"), ("~~", "colored")] {
        let Some(rest) = tail.strip_prefix(mark) else {
            continue;
        };
        let end = rest.find(|ch| ch == '\n' || mark.starts_with(ch))?;
        if end > 0 && weavon_core::shared::str_from(rest, end).starts_with(mark) {
            let len = end + 2 * mark.len();
            let source = weavon_core::shared::str_to(tail, len);
            let text = [
                " NOT SUPPORTED: ",
                mark,
                " (",
                name,
                ") BEGIN: ",
                source,
                " :END ",
            ];
            return Some((len, weavon_data::concat_slices(&text)));
        }
    }
    let (body, after) = tail.strip_prefix('~')?.split_once('~')?;
    if body == "hc" {
        let end = after.find('~').filter(|&end| end > 0)?;
        let (comment, close) = after.split_at(end);
        let start = " NOT SUPPORTED: ~hc~ (html comment opener) BEGIN: ";
        return close.starts_with("~/hc~").then(|| {
            let text = weavon_data::concat3(start, comment, " ~/hc~ :END ");
            ("~hc~~/hc~".len() + end, text)
        });
    }
    if body == "hs" {
        let text = " NOT SUPPORTED BEGIN: ~hs~ (non-breaking space) :END ";
        return Some((body.len() + 2, text.into()));
    }
    let digits = !body.is_empty() && body.bytes().all(|byte| byte.is_ascii_digit());
    let code = digits
        .then(|| weavon_data::parse_usize(body).and_then(|n| u32::try_from(n).ok()))
        .flatten()?;
    let ch = match code {
        0xD800..=0xDFFF => char::REPLACEMENT_CHARACTER,
        _ => char::from_u32(code)?,
    };
    Some((body.len() + 2, ch.into()))
}

pub(super) fn markers(text: &str) -> Vec<Range<usize>> {
    let mut markers = Vec::new();
    let mut at = 0;
    while let Some(offset) = weavon_core::shared::str_from(text, at).find(['^', ':', '~']) {
        at += offset;
        let len = marker(weavon_core::shared::str_from(text, at)).map_or(1, |(len, _)| len);
        markers.put(at..at + len);
        at += len;
    }
    markers
}

/// Reads the attributes of `{img key="value"}`. Pandoc lets both quotes of
/// a value be absent, so a value without quotes goes on to the next quote.
fn attributes(mut text: &str) -> Option<Vec<(Text, Text)>> {
    let mut attributes = Vec::new();
    while !text.is_empty() {
        let (key, rest) = text.split_once('=')?;
        if key.is_empty() || key.contains([' ', '\t', '\n', '"']) {
            return None;
        }
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        let end = rest.find(['"', '\n']).unwrap_or(rest.len());
        let (value, rest) = rest.split_at(end);
        if value.is_empty() {
            return None;
        }
        attributes.push((
            weavon_core::shared::text_from(key),
            weavon_core::shared::text_from(value),
        ));
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        text = rest
            .strip_prefix(',')
            .unwrap_or(rest)
            .trim_start_matches([' ', '\t']);
    }
    (!attributes.is_empty()).then_some(attributes)
}

pub(super) fn image(content: &str) -> Option<Inline> {
    let attributes = attributes(content)?;
    let get = |name: &str| {
        (attributes.iter())
            .find(|(key, _)| key == name)
            .map(|(_, v)| v)
    };
    let Some(src) = get("src") else {
        let list: Vec<_> = (attributes.iter())
            .map(|(key, value)| weavon_data::concat4(key, "=\"", value, "\""))
            .gather();
        return Some(Inline::Str(weavon_core::shared::text_owned(
            weavon_data::concat3(
                " NOT SUPPORTED: image without src attribute BEGIN: {img ",
                &list.join(" "),
                "} :END ",
            ),
        )));
    };
    let label = one(Inline::Str(get("alt").unwrap_or(src).clone()));
    let target = Target::new(src.clone(), get("desc").unwrap_or(src).clone());
    let attr = Attr {
        attributes: attributes.clone(),
        ..Attr::default()
    };
    Some(Inline::image(attr, label, target))
}
