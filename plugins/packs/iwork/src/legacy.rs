//! The root of `index.xml` is `sl:document` for Pages or `ls:document` for
//! Numbers, and the root of `index.apxl` is `key:presentation`. Each
//! `sf:p` element is one paragraph.

use weavon_archive::xml::{self, XmlDoc, XmlElement, XmlError, XmlLimits, XmlNode, XmlOptions};
use weavon_ast::Block;
use weavon_plugin_sdk::Failure;

use crate::MAX_XML_BYTES;
use crate::render::DocumentWriter;
use crate::text::inlines;

const SF: &str = "http://developer.apple.com/namespaces/sf";
const ROOTS: [(&str, &str); 3] = [
    ("http://developer.apple.com/namespaces/sl", "document"),
    ("http://developer.apple.com/namespaces/ls", "document"),
    (
        "http://developer.apple.com/namespaces/keynote2",
        "presentation",
    ),
];

const LIMITS: XmlLimits = XmlLimits {
    max_depth: 128,
    max_entity_bytes: 1 << 20,
    max_entities: 1_024,
    max_attr_bytes: 1 << 20,
    max_nodes: 1 << 20,
    max_dom_bytes: 4 * MAX_XML_BYTES as usize,
};

fn is(element: &XmlElement, ns: &str, local: &str) -> bool {
    element.name.ns.as_deref() == Some(ns) && element.name.local == local
}

fn parse(bytes: &[u8]) -> Result<XmlDoc, Failure> {
    let text = std::str::from_utf8(bytes).map_err(|_| Failure::Malformed)?;
    xml::parse(text, &LIMITS, XmlOptions::default()).map_err(|error| match error {
        XmlError::Depth(_) | XmlError::EntityBudget | XmlError::DomBudget => Failure::Limit,
        _ => Failure::Malformed,
    })
}

pub(crate) fn write(doc: &mut DocumentWriter<'_>, bytes: &[u8]) -> Result<(), Failure> {
    let tree = parse(bytes)?;
    let root = &tree.root;
    if !ROOTS.iter().any(|(ns, local)| is(root, ns, local)) {
        xml::drop_nodes(tree.root.children);
        return Err(Failure::UnknownFormat);
    }
    let mut stack: Vec<&[XmlNode]> = vec![&root.children];
    let mut result = Ok(());
    while let Some(nodes) = stack.pop() {
        let Some((first, rest)) = nodes.split_first() else {
            continue;
        };
        stack.push(rest);
        let XmlNode::Element(element) = first else {
            continue;
        };
        if is(element, SF, "p") {
            let paragraph = inlines(&element.all_text());
            if !paragraph.is_empty() {
                result = doc.block(&Block::Para(paragraph));
                if result.is_err() {
                    break;
                }
            }
        } else {
            stack.push(&element.children);
        }
    }
    xml::drop_nodes(tree.root.children);
    result
}
