use std::collections::HashMap;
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

/// Makes the element tree of the tokens. A close tag ends all elements in
/// the element that it names. Without such an element, it is text.
fn element_tree(
    input: &str,
    tokens: &CompactTokens,
    range: Range<usize>,
    max_depth: usize,
    mut on_node: impl FnMut(NodeCost) -> Parse<()>,
) -> Parse<Option<XmlElement>> {
    let mut open: Vec<XmlElement> = Vec::new();
    let mut open_names: Option<HashMap<Text, usize>> = None;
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
                if let Some(names) = &mut open_names {
                    *names.entry(text_from(name)).or_default() += 1;
                }
                continue;
            }
            Some(CompactTokenView::Close(name)) => {
                let is_innermost = open.last().is_some_and(|last| last.name.local == name);
                let names_open_element = is_innermost || {
                    let names = open_names.get_or_insert_with(|| {
                        let mut names = HashMap::new();
                        for element in &open {
                            *names.entry(element.name.local.clone()).or_default() += 1;
                        }
                        names
                    });
                    names.get(name).is_some_and(|count| *count > 0)
                };
                if names_open_element {
                    while let Some(ended) = open.pop() {
                        let found = ended.name.local == name;
                        if let Some(names) = &mut open_names
                            && let Some(count) = names.get_mut(ended.name.local.as_str())
                        {
                            *count -= 1;
                        }
                        let Some(parent) = open.last_mut() else {
                            return Ok(Some(ended));
                        };
                        parent.children.push(XmlNode::Element(ended));
                        if found {
                            break;
                        }
                    }
                    continue;
                }
                text_from(&weavon_ast::join_text!("</", name, ">"))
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
