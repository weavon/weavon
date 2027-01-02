//! The element tree of a style or a locale file, with local names.

pub(crate) use weavon_base::xml::XmlElement;
use weavon_base::xml::XmlNode;

pub(crate) fn parse_document(input: &str, max_depth: usize) -> Result<XmlElement, String> {
    let quote = weavon_core::shared::show_string;
    let mut root = weavon_base::xml::parse_document(input, max_depth, quote)?;
    remove_prefixes(&mut root);
    Ok(root)
}

/// Pandoc ignores the namespaces, so `xml:lang` and `lang` are the same name.
fn remove_prefixes(element: &mut XmlElement) {
    element
        .attributes
        .retain(|(name, _)| name != "xmlns" && !name.starts_with("xmlns:"));
    let attributes = element.attributes.iter_mut().map(|(name, _)| name);
    for name in attributes.chain([&mut element.name]) {
        if let Some((_, local)) = name.split_once(':') {
            *name = local.to_owned();
        }
    }
    for child in &mut element.children {
        if let XmlNode::Element(child) = child {
            remove_prefixes(child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_attribute_with_a_local_name_wins() {
        for (source, value) in [
            ("<a xmlns='u' xml:lang='x' lang='y'/>", Some("y")),
            ("<a lang='y' xml:lang='x'/>", Some("x")),
            ("<a :lang='x'/>", Some("x")),
            ("<a p:q:lang='x'/>", None),
            ("<a xmlns:lang='x'/>", None),
        ] {
            let root = parse_document(source, 8).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(root.attr("lang"), value, "{source}");
            assert_eq!(root.attr("xmlns"), None);
        }
        let root = parse_document("<p:a><p:b/></p:a>", 8).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.name, "a");
        assert_eq!(root.children_named("b").count(), 1);
    }
}
