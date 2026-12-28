use std::borrow::Cow;

use weavon_archive::xml::XmlElement;
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_kit::xml;
use weavon_plugin_sdk::Failure;

use crate::MAX_DEPTH;

pub(crate) use weavon_plugin_kit::xml::{
    Document, SNIFF_BYTES, all_text, attr, child, children, elements, text,
};

fn utf16_unit(bytes: &[u8]) -> Option<fn([u8; 2]) -> u16> {
    match bytes {
        [0xFF, 0xFE, ..] => Some(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => Some(u16::from_be_bytes),
        _ => None,
    }
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Document, Failure> {
    xml::parse_with_depth(bytes, false, MAX_DEPTH)
}

/// Tells whether the first bytes of a document have the start tag `root`.
pub(crate) fn has_start_tag(head: &[u8], root: &str) -> Result<bool, Failure> {
    const UNITS_PER_BYTE: u64 = 180;
    let head = head.get(..SNIFF_BYTES as usize).unwrap_or(head);
    check_fuel(head.len() as u64 * UNITS_PER_BYTE)?;
    let text = match utf16_unit(head) {
        Some(unit) => {
            let (units, _) = head.get(2..).unwrap_or_default().as_chunks();
            let chars = char::decode_utf16(units.iter().copied().map(unit));
            Cow::Owned(
                chars
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect(),
            )
        }
        None => String::from_utf8_lossy(head),
    };
    let has_tag = text.match_indices('<').any(|(at, _)| {
        let name = text.get(at + 1..).unwrap_or_default();
        name.strip_prefix(root).is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
        })
    });
    Ok(has_tag)
}

pub(crate) fn is(element: &XmlElement, namespaces: &[&str], local: &str) -> bool {
    element.name.local == local
        && element
            .name
            .ns
            .as_deref()
            .is_some_and(|ns| namespaces.contains(&ns))
}
