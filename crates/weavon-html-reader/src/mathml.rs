use std::ops::Range;

use weavon_archive::mathml::{is_supported, mathml_content_to_tex};
use weavon_archive::xml::{QName, XmlElement, XmlNode};
use weavon_ast::Text;
use weavon_core::shared::text_from;
use weavon_tagsoup::{CompactTokenView, CompactTokens};

use crate::parse::Parse;

pub(crate) struct NodeCost {
    pub(crate) token: usize,
    pub(crate) bytes: usize,
}

pub(crate) fn math_element_to_tex(
    input: &str,
    tokens: &CompactTokens,
    range: Range<usize>,
    max_depth: usize,
    on_node: impl FnMut(NodeCost) -> Parse<()>,
) -> Parse<Option<Text>> {
    Ok(element_tree(input, tokens, range, max_depth, on_node)?
        .filter(|math| math.elements().all(is_supported))
        .and_then(|math| mathml_content_to_tex(&math, max_depth))
        .map(|tex| text_from(&tex)))
}

/// Makes the element tree of the tokens. A close tag must match the
/// innermost open element, matching Pandoc 3.15 strict XML parsing.
fn element_tree(
    input: &str,
    tokens: &CompactTokens,
    range: Range<usize>,
    max_depth: usize,
    mut on_node: impl FnMut(NodeCost) -> Parse<()>,
) -> Parse<Option<XmlElement>> {
    let mut open: Vec<XmlElement> = Vec::new();
    for index in range {
        let text = match tokens.view(input, index) {
            Some(CompactTokenView::Open(name, attributes)) => {
                if open.len() >= max_depth {
                    return Ok(None);
                }
                let attributes = tokens.raw_attrs(attributes).iter().map(|attribute| {
                    (
                        tokens.resolve(input, attribute.key),
                        tokens.resolve(input, attribute.value),
                    )
                });
                let attribute_bytes: usize = attributes
                    .clone()
                    .map(|(key, value)| size_of::<(QName, Text)>() + key.len() + value.len())
                    .sum();
                on_node(NodeCost {
                    token: index,
                    bytes: size_of::<XmlNode>() + name.len() + attribute_bytes,
                })?;
                open.push(XmlElement {
                    name: local_name(name),
                    attrs: attributes
                        .map(|(key, value)| (local_name(key), text_from(value)))
                        .collect(),
                    ns_decls: Vec::new(),
                    children: Vec::new(),
                });
                continue;
            }
            Some(CompactTokenView::Close(name)) => {
                if !open.last().is_some_and(|last| last.name.local == name) {
                    return Ok(None);
                }
                let Some(ended) = open.pop() else {
                    return Ok(None);
                };
                let Some(parent) = open.last_mut() else {
                    return Ok(Some(ended));
                };
                parent.children.push(XmlNode::Element(ended));
                continue;
            }
            Some(CompactTokenView::Text(text)) => text_from(text),
            Some(CompactTokenView::Comment(_)) => continue,
            None => break,
        };
        on_node(NodeCost {
            token: index,
            bytes: size_of::<XmlNode>() + text.len(),
        })?;
        if let Some(parent) = open.last_mut() {
            parent.children.push(XmlNode::Text(text));
        }
    }
    Ok(None)
}

fn local_name(name: &str) -> QName {
    QName {
        ns: None,
        prefix: None,
        local: text_from(name),
    }
}
