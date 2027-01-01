use std::ops::Range;

use weavon_archive::xml::{
    Splice, Splices, escape_xml_text, escape_xml_text_apos, first_invalid_xml_char,
};

use super::tree::Tree;
use super::types::EditResult;
use crate::gather::Gather as _;

/// XML end-of-line handling reads a literal carriage return as a line feed,
/// so a carriage return becomes the character reference `&#13;`.
pub(crate) fn text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (idx, line) in text.split('\r').enumerate() {
        if idx > 0 {
            out.push_str("&#13;");
        }
        escape_xml_text(line, &mut out);
    }
    out
}

/// The value can go into an attribute in either quote.
pub(crate) fn attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    escape_xml_text_apos(value, &mut out);
    out
}

/// An empty element with the attributes `values`.
pub(super) fn element(name: &str, values: &[(&str, &str)]) -> Vec<u8> {
    let mut out = weavon_data::concat2("<", name);
    for (key, value) in values {
        weavon_data::push_slices(&mut out, &[" ", key, "=\"", &attr(value), "\""]);
    }
    out.push_str("/>");
    out.into_bytes()
}

const PLAIN_SIZES: Range<f64> = 1e-5..1e16;

pub(crate) fn number(number: f64) -> String {
    let size = number.abs();
    if size == 0.0 {
        "0".to_owned()
    } else if PLAIN_SIZES.contains(&size) {
        format!("{number}")
    } else {
        format!("{number:e}")
    }
}

pub(super) fn check_text(text: &str) -> EditResult<()> {
    match first_invalid_xml_char(text) {
        Some((offset, ch)) => Err(edit_err!(
            InvalidValue,
            "The text has the character U+{} at byte {}, which XML does not allow",
            format_args!("{:04X}", u32::from(ch)),
            offset
        )),
        None => Ok(()),
    }
}

pub(super) enum Item {
    Existing(usize),
    New(Vec<u8>),
}

#[cold]
#[inline(never)]
pub(super) fn rewrite_list(
    tree: &Tree,
    parent: usize,
    items: &[Range<usize>],
    order: Vec<Item>,
) -> Splice {
    let (Some(first), Some(last)) = (items.first(), items.last()) else {
        let content: Vec<u8> = order
            .into_iter()
            .filter_map(|item| match item {
                Item::New(bytes) => Some(bytes),
                Item::Existing(_) => None,
            })
            .flatten()
            .gather();
        return append_child(tree, parent, &content);
    };
    let bytes = tree.bytes.as_slice();
    let region = first.start..last.end;
    let gaps: Vec<&[u8]> = items
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] => bytes.get(a.end..b.start),
            _ => None,
        })
        .gather();
    let mut out = Vec::new();
    for (idx, item) in order.into_iter().enumerate() {
        if idx > 0 {
            let gap = gaps
                .get(idx - 1)
                .or(gaps.last())
                .copied()
                .unwrap_or_default();
            out.extend_from_slice(gap);
        }
        match item {
            Item::Existing(at) => {
                let range = items.get(at).cloned().unwrap_or(0..0);
                out.extend_from_slice(bytes.get(range).unwrap_or_default());
            }
            Item::New(new) => out.extend(new),
        }
    }
    Splice {
        range: region,
        bytes: out,
    }
}

pub(super) fn insert(at: usize, bytes: Vec<u8>) -> Splice {
    Splice {
        range: at..at,
        bytes,
    }
}

#[cold]
#[inline(never)]
pub(super) fn set_attr(tree: &Tree, idx: usize, name: &str, value: &str) -> Splice {
    if let Some(range) = tree.raw_attr_range(idx, name) {
        return Splice {
            range,
            bytes: attr(value).into_bytes(),
        };
    }
    let tag = tree.start_tag(idx);
    let close = if tree.slice(tag.clone()).ends_with(b"/>") {
        2
    } else {
        1
    };
    let at = tag.end - close;
    insert(
        at,
        weavon_data::concat_slices(&[" ", name, "=\"", &attr(value), "\""]).into_bytes(),
    )
}

#[cold]
#[inline(never)]
pub(super) fn append_child(tree: &Tree, idx: usize, content: &[u8]) -> Splice {
    match tree.inner(idx) {
        Some(inner) => Splice {
            range: inner.end..inner.end,
            bytes: content.to_vec(),
        },
        None => {
            let tag = tree.start_tag(idx);
            Splice {
                bytes: opened(tree, idx, tree.slice(tag.clone()), content),
                range: tag,
            }
        }
    }
}

#[cold]
#[inline(never)]
pub(super) fn extend(
    tree: &Tree,
    idx: usize,
    values: &[(&str, String)],
    content: &[u8],
) -> EditResult<Vec<Splice>> {
    if let Some(inner) = tree.inner(idx) {
        let mut splices: Vec<Splice> = values
            .iter()
            .map(|(name, value)| set_attr(tree, idx, name, value))
            .gather();
        if !content.is_empty() {
            splices.push(Splice {
                range: inner.end..inner.end,
                bytes: content.to_vec(),
            });
        }
        return Ok(splices);
    }
    let tag = element_with(tree, idx, values)?;
    let bytes = if content.is_empty() {
        tag
    } else {
        opened(tree, idx, &tag, content)
    };
    Ok(vec![Splice {
        range: tree.outer(idx),
        bytes,
    }])
}

pub(super) fn element_with(
    tree: &Tree,
    idx: usize,
    values: &[(&str, String)],
) -> EditResult<Vec<u8>> {
    let edits = values
        .iter()
        .map(|(name, value)| set_attr(tree, idx, name, value))
        .gather();
    apply_within(tree, tree.outer(idx), edits)
}

#[cold]
#[inline(never)]
pub(super) fn apply_within(
    tree: &Tree,
    range: Range<usize>,
    edits: Vec<Splice>,
) -> EditResult<Vec<u8>> {
    let shift = |at: usize| {
        at.checked_sub(range.start)
            .ok_or_else(|| edit_err!(Parse, "An edit is outside its element"))
    };
    let mut shifted = Vec::with_capacity(edits.len());
    for Splice { range, bytes } in edits {
        let range = shift(range.start)?..shift(range.end)?;
        shifted.push(Splice { range, bytes });
    }
    apply(tree.slice(range), shifted)
}

#[cold]
#[inline(never)]
fn opened(tree: &Tree, idx: usize, tag: &[u8], content: &[u8]) -> Vec<u8> {
    let name = tree.el(idx).map_or_else(String::new, |el| {
        super::tree::qualified(el.name.prefix.as_deref(), el.name.local.as_str())
    });
    let mut bytes = tag
        .strip_suffix(b"/>")
        .unwrap_or(tag)
        .trim_ascii_end()
        .to_vec();
    bytes.push(b'>');
    bytes.extend_from_slice(content);
    bytes.extend_from_slice(b"</");
    bytes.extend_from_slice(name.as_bytes());
    bytes.push(b'>');
    bytes
}

#[cold]
#[inline(never)]
pub(super) fn open_tag_without(tree: &Tree, idx: usize, names: &str) -> Vec<u8> {
    let tag = tree.start_tag(idx);
    let mut out = Vec::new();
    let mut at = tag.start;
    for attribute in tree.raw_attrs(idx) {
        if crate::texts::list_has(names, attribute.name) {
            out.extend_from_slice(tree.slice(at..attribute.with_space.start));
            at = attribute.with_space.end;
        }
    }
    out.extend_from_slice(tree.slice(at..tag.end));
    let end = out
        .strip_suffix(b"/>")
        .or_else(|| out.strip_suffix(b">"))
        .unwrap_or(&out);
    end.trim_ascii_end().to_vec()
}

pub(super) fn remove(tree: &Tree, idx: usize) -> Splice {
    Splice {
        range: tree.outer(idx),
        bytes: Vec::new(),
    }
}

pub(super) fn apply(bytes: &[u8], edits: Vec<Splice>) -> EditResult<Vec<u8>> {
    let mut splices = Splices::new(bytes.len());
    for edit in edits {
        splices
            .push(edit)
            .map_err(|error| edit_err!(Parse, "Two edits of one part overlap: {}", error))?;
    }
    splices
        .apply(bytes)
        .map_err(|error| edit_err!(Parse, "{}", error))
}
