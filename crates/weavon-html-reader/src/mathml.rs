use std::collections::HashMap;
use std::ops::Range;

use weavon_archive::mathml::{action_child, mathml_content_to_tex};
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
    let mut open_names: HashMap<&str, usize> = HashMap::new();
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
                *open_names.entry(name).or_default() += 1;
                continue;
            }
            Some(CompactTokenView::Close(name)) => {
                if open_names.get(name).is_some_and(|count| *count > 0) {
                    while let Some(ended) = open.pop() {
                        let found = ended.name.local == name;
                        if let Some(count) = open_names.get_mut(ended.name.local.as_str()) {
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

/// Tells whether Pandoc reads the element. The rules are from runs of the
/// oracle with each element name and with each number of children.
fn is_supported(element: &XmlElement) -> bool {
    let children = || element.elements();
    let is_row = |row: &XmlElement, labels: usize| {
        row.elements()
            .skip(labels)
            .all(|cell| cell.name.local == "mtd" && cell.elements().all(is_supported))
    };
    match element.name.local.as_str() {
        "mi" | "mn" | "mo" | "ms" | "mtext" | "mspace" | "merror" | "maligngroup"
        | "malignmark" => true,
        "mrow" | "mstyle" | "mpadded" | "mphantom" | "menclose" | "msqrt" | "mfenced" => {
            children().all(is_supported)
        }
        "mfrac" | "mroot" | "msub" | "msup" | "munder" | "mover" => {
            children().count() == 2 && children().all(is_supported)
        }
        "msubsup" | "munderover" => children().count() == 3 && children().all(is_supported),
        "semantics" => children().next().is_some_and(is_supported),
        "maction" => action_child(element).is_some_and(is_supported),
        "mmultiscripts" => children().all(|child| {
            matches!(child.name.local.as_str(), "none" | "mprescripts") || is_supported(child)
        }),
        "mtable" => children().all(|child| match child.name.local.as_str() {
            "mtr" => is_row(child, 0),
            "mlabeledtr" => is_row(child, 1),
            _ => false,
        }),
        _ => false,
    }
}
