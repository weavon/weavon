use crate::CrateResult as Result;
use std::ops::Range;
use weavon_archive::xml::{XmlBudget, XmlElement, XmlError, XmlNode, XmlOptions};
use weavon_ast::{Inline, MetaValue, Pandoc, Text};
use weavon_core::shared::{str_from, str_to};
use weavon_core::{Context, Error, ReaderOptions, Sources};

use crate::{Fields, charge, document, names, string};

pub(super) fn read(sources: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let mut remaining = context.limits.max_input_size;
    for (index, source) in sources.0.iter().enumerate() {
        charge(&mut remaining, source.text.len())?;
        charge(&mut remaining, usize::from(index > 0))?;
        charge(
            &mut remaining,
            usize::from(!source.text.is_empty() && !source.text.ends_with('\n')),
        )?;
    }

    // Check the root after parsing all top-level nodes. This also detects text
    // before or after the root with the same error as a second root.
    let input = sources.concat();
    let fragment = XmlBudget::for_document(context)
        .parse_fragment(&input, XmlOptions::default())
        .map_err(|error| match error.native_refusal("EndNote XML") {
            Some(refusal) => refusal,
            None => invalid_xml(xml_message(&XmlError::from(error))),
        })?;
    let mut roots = fragment
        .nodes
        .into_iter()
        .filter(|node| !matches!(node, XmlNode::Text(text) if text.trim().is_empty()));
    let mut root = None;
    let mut has_extra_content = false;
    for node in &mut roots {
        match node {
            XmlNode::Element(element) if root.is_none() => root = Some(element),
            XmlNode::Element(element) => {
                has_extra_content = true;
                drop_nodes(element.children);
            }
            XmlNode::Text(_) => has_extra_content = true,
        }
    }
    let root = root.ok_or_else(|| {
        invalid_xml(weavon_core::shared::text_from(
            "XML document has no root element",
        ))
    })?;
    // Consume the DOM with an explicit stack.
    let mut pending = vec![XmlNode::Element(root)];
    let mut references = Vec::new();
    let mut places = records(&input);
    while let Some(element) = pop_element(&mut pending) {
        if has_name(&element, "record") {
            if !has_extra_content {
                let place = places.next().unwrap_or_default();
                references.push((place, reference(&element)));
            }
            drop_nodes(element.children);
        } else {
            pending.extend(element.children.into_iter().rev());
        }
    }
    if has_extra_content {
        return Err(crate::BoxError::from(invalid_xml(
            weavon_core::shared::text_from("unexpected content after the root XML element"),
        )));
    }
    Ok(document(references, context))
}

/// The places of the `record` elements in the text of a well-formed document.
fn records(input: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut offset = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = str_from(input, offset);
            let start = offset + rest.find('<')?;
            let tag = str_from(input, start);
            let skip = |end: &str| tag.find(end).map(|at| start + at + end.len());
            if tag.starts_with("<!--") {
                offset = skip("-->")?;
            } else if tag.starts_with("<![CDATA[") {
                offset = skip("]]>")?;
            } else if tag
                .strip_prefix("<record")
                .is_some_and(|rest| rest.starts_with(['>', ' ', '\t', '\n', '\r', '/']))
            {
                let open = skip(">")?;
                offset = if str_to(input, open).ends_with("/>") {
                    open
                } else {
                    skip("</record>")?
                };
                return Some(start..offset);
            } else {
                offset = start + 1;
            }
        }
    })
}

fn pop_element(nodes: &mut Vec<XmlNode>) -> Option<XmlElement> {
    while let Some(node) = nodes.pop() {
        if let XmlNode::Element(element) = node {
            return Some(element);
        }
    }
    None
}

fn drop_nodes(mut nodes: Vec<XmlNode>) {
    while let Some(element) = pop_element(&mut nodes) {
        nodes.extend(element.children);
    }
}

fn invalid_xml(message: Text) -> Error {
    Error::Xml {
        file: weavon_core::shared::text_from("'EndNote references'"),
        message,
    }
}

fn xml_message(error: &XmlError) -> Text {
    if let XmlError::Syntax { detail, .. } = error
        && let Some(name) = detail
            .strip_prefix("unclosed element <")
            .and_then(|rest| rest.strip_suffix('>'))
    {
        return weavon_core::shared::text_owned(weavon_data::concat2(
            "Missing close tag for ",
            name,
        ));
    }
    error.format_pandoc()
}

fn has_name(element: &XmlElement, name: &str) -> bool {
    element.name.local == name
}

fn children<'a, 'b>(
    element: &'a XmlElement,
    name: &'b str,
) -> weavon_archive::xml::FilteredElements<'a, 'b> {
    element.children_local(name)
}

/// The first element with the name `name` at any depth, in document order.
fn descendant<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    let mut pending = vec![element.children.iter()];
    while let Some(children) = pending.last_mut() {
        match children.next() {
            Some(XmlNode::Element(child)) if has_name(child, name) => return Some(child),
            Some(XmlNode::Element(child)) => pending.push(child.children.iter()),
            Some(XmlNode::Text(_)) => {}
            None => {
                pending.pop();
            }
        }
    }
    None
}

fn text(element: &XmlElement) -> String {
    let mut value = String::new();
    let mut pending = vec![element.children.iter()];
    while let Some(children) = pending.last_mut() {
        match children.next() {
            Some(XmlNode::Text(text)) => value.push_str(text),
            Some(XmlNode::Element(child)) => pending.push(child.children.iter()),
            None => {
                pending.pop();
            }
        }
    }
    value
}

fn reference(record: &XmlElement) -> MetaValue {
    let mut fields = Fields::new();
    let id = descendant(record, "key").or_else(|| descendant(record, "rec-number"));
    let id: String = id
        .iter()
        .flat_map(|element| &element.children)
        .filter_map(|node| match node {
            XmlNode::Text(text) => Some(text.as_str()),
            XmlNode::Element(_) => None,
        })
        .collect();
    string(&mut fields, "id", id.trim());
    let kind = children(record, "ref-type")
        .next()
        .and_then(|element| element.attrs.iter().find(|(key, _)| key.local == "name"))
        .map_or("", |(_, value)| value.as_str());
    string(&mut fields, "type", reference_type(kind));

    let authors: Vec<_> = children(record, "contributors")
        .flat_map(|group| children(group, "authors"))
        .flat_map(|authors| children(authors, "author"))
        .map(|author| names::ris(&text(author)))
        .collect();
    if !authors.is_empty() {
        fields.insert(
            weavon_core::shared::text_from("author"),
            MetaValue::MetaList(authors),
        );
    }
    for dates in children(record, "dates") {
        for year in children(dates, "year") {
            string(&mut fields, "issued", issued(text(year).trim()));
        }
    }
    for titles in children(record, "titles") {
        for (tag, key) in [("title", "title"), ("secondary-title", "container-title")] {
            inline_fields(&mut fields, titles, tag, key);
        }
    }
    for (tag, key) in [
        ("abstract", "abstract"),
        ("isbn", "isbn"),
        ("number", "number"),
        ("orig-pub", "original-publisher"),
        ("pages", "pages"),
        ("pub-location", "publisher-place"),
        ("publisher", "publisher"),
        ("volume", "volume"),
    ] {
        inline_fields(&mut fields, record, tag, key);
    }
    MetaValue::MetaMap(fields)
}

fn inline_fields(fields: &mut Fields, parent: &XmlElement, tag: &str, key: &str) {
    if let Some(element) = children(parent, tag).last() {
        let value = text(element);
        let value = value.trim_matches([' ', '\t', '\n', '\r']);
        let mut parts = Vec::new();
        let mut start = 0;
        let mut separator = None;
        for (pos, ch) in value.char_indices() {
            if matches!(ch, ' ' | '\t' | '\n' | '\r') {
                if separator.is_none() && start < pos {
                    parts.push(Inline::Str(weavon_core::shared::text_from(
                        weavon_core::shared::str_range(value, start, pos),
                    )));
                }
                if ch == '\n' || separator.is_none() {
                    separator = Some(if ch == '\n' {
                        Inline::SoftBreak
                    } else {
                        Inline::Space
                    });
                }
                start = pos + 1;
            } else if let Some(separator) = separator.take() {
                parts.push(separator);
            }
        }
        if start < value.len() {
            parts.push(Inline::Str(weavon_core::shared::text_from(
                weavon_core::shared::str_from(value, start),
            )));
        }
        fields.insert(
            weavon_core::shared::text_from(key),
            MetaValue::MetaInlines(parts),
        );
    }
}

fn issued(year: &str) -> String {
    if year.starts_with('+') {
        return String::new();
    }
    match weavon_data::parse_i64(year) {
        Some(year @ 1..=9999) => weavon_data::prefix_i64_padded("", year, 4),
        Some(-1) => "-001".into(),
        Some(year @ -10000..=-2) => {
            let mut out = String::from("-");
            weavon_data::push_u64_padded(&mut out, (-(year + 1)) as u64, 4);
            out
        }
        Some(year) if year > 9999 => weavon_data::prefix_i64("y", year),
        Some(year) if year < -10000 => weavon_data::prefix_i64("y", year + 1),
        _ => String::new(),
    }
}

fn reference_type(name: &str) -> &'static str {
    weavon_data::cold::lookup(weavon_data::cold::BIBTEX_ENDNOTE_KIND, name).unwrap_or("document")
}

#[cfg(test)]
mod tests {

    use super::*;

    fn read_xml(input: &str, context: &mut Context) -> Result<Pandoc> {
        read(
            &Sources::from_text(input),
            &ReaderOptions::default(),
            context,
        )
    }

    #[test]
    fn requires_one_root_element() {
        let mut context = Context::pure();
        for (input, message) in [
            ("", "XML document has no root element"),
            ("words", "XML document has no root element"),
            (
                "words<record/>",
                "unexpected content after the root XML element",
            ),
            (
                "<record/><record/>",
                "unexpected content after the root XML element",
            ),
            ("<record>", "Missing close tag for record"),
        ] {
            let error = read_xml(input, &mut context).unwrap_err();
            assert_eq!(error.exit_code(), 44);
            assert_eq!(
                error.to_string(),
                format!("Invalid XML in 'EndNote references':\n{message}")
            );
        }
    }

    #[test]
    fn rejects_external_xml_entities() {
        let input = r#"<!DOCTYPE record [<!ENTITY x SYSTEM "file:///unused.xml">]><record><volume>&x;</volume></record>"#;
        assert!(matches!(
            read_xml(input, &mut Context::pure()).map_err(Error::from),
            Err(Error::Xml { .. })
        ));
    }

    #[test]
    fn nested_xml_fits_on_a_two_mebibyte_stack() {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut context = Context::pure();
                let depth = context.limits.max_nesting_depth;
                let input = format!(
                    "{}<record/>{}",
                    "<x>".repeat(depth - 1),
                    "</x>".repeat(depth - 1)
                );
                assert!(read_xml(&input, &mut context).is_ok());
                context.limits.max_nesting_depth -= 1;
                assert!(matches!(
                    read_xml(&input, &mut context).map_err(Error::from),
                    Err(Error::Xml { .. })
                ));
                context.limits.max_input_size = 8;
                assert!(matches!(
                    read_xml(&input, &mut context).map_err(Error::from),
                    Err(Error::App(_))
                ));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
