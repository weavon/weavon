//! The root of `index.xml` is `sl:document` for Pages or `ls:document` for
//! Numbers, and the root of `index.apxl` is `key:presentation`. Each
//! `sf:p` element is one paragraph.

use weavon_archive::xml::XmlElement;
use weavon_ast::Block;
use weavon_plugin_kit::xml::{self, all_text, elements};
use weavon_plugin_sdk::Failure;

use crate::render::DocumentWriter;
use crate::text::inline_runs;

const MAX_DEPTH: usize = 128;
const SF: &str = "http://developer.apple.com/namespaces/sf";
const ROOTS: [(&str, &str); 3] = [
    ("http://developer.apple.com/namespaces/sl", "document"),
    ("http://developer.apple.com/namespaces/ls", "document"),
    (
        "http://developer.apple.com/namespaces/keynote2",
        "presentation",
    ),
];

pub(crate) fn write(doc: &mut DocumentWriter<'_>, bytes: &[u8]) -> Result<(), Failure> {
    let tree = xml::parse_with_depth(bytes, false, MAX_DEPTH)?;
    let root = tree.root();
    let is = |element: &XmlElement, ns: &str, local: &str| {
        element.name.ns.as_deref() == Some(ns) && element.name.local == local
    };
    if !ROOTS.iter().any(|(ns, local)| is(root, ns, local)) {
        return Err(Failure::UnknownFormat);
    }
    let mut open = vec![elements(root)];
    while let Some(nodes) = open.last_mut() {
        let Some(element) = nodes.next() else {
            open.pop();
            continue;
        };
        if is(element, SF, "p") {
            inline_runs(&all_text(element), |run| doc.block(Block::Para(run)))?;
        } else {
            open.push(elements(element));
        }
    }
    Ok(())
}
