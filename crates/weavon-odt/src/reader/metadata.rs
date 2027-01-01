//! Document metadata of `office:meta`.

use weavon_archive::xml::XmlElement;
use weavon_ast::{Meta, MetaValue};
use weavon_core::shared::words_to_inlines;

use crate::ns::{DC, META, OFFICE};
use weavon_archive::gather::Gather as _;

/// The metadata keys with the names of their elements. The author is a `meta`
/// element and the others are `dc` elements.
const FIELDS: &str = "title:title author:initial-creator date:date subject:subject \
    description:description lang:language";

pub(super) fn read(root: &XmlElement) -> Meta {
    let mut out = Meta::default();
    let Some(meta) = root.child(OFFICE, "meta") else {
        return out;
    };
    for (key, name) in FIELDS.split(' ').filter_map(|field| field.split_once(':')) {
        let ns = if key == "author" { META } else { DC };
        let element = meta.child(ns, name).or_else(|| {
            (key == "author")
                .then(|| meta.child(DC, "creator"))
                .flatten()
        });
        let text = element.map(XmlElement::all_text).unwrap_or_default();
        // The time of the last save is not part of the date of a document.
        let text = match text.split_once('T') {
            Some((day, _)) if key == "date" => day,
            _ => text.as_str(),
        };
        if !text.trim().is_empty() {
            out.insert(key, MetaValue::MetaInlines(words_to_inlines(text)));
        }
    }
    let keywords: Vec<MetaValue> = meta
        .children_ns(META, "keyword")
        .map(|keyword| MetaValue::MetaInlines(words_to_inlines(&keyword.all_text())))
        .gather();
    if !keywords.is_empty() {
        out.insert("keywords", MetaValue::MetaList(keywords));
    }
    out
}
