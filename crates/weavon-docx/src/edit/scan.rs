use std::ops::Range;

use weavon_core::shared::xml_scan::{self, Attribute, Attributes, Kind, Scanner};

const WORD_URIS: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const COMPATIBILITY_URI: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const WORD_2010_URI: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Word,
    Compatibility,
    Word2010,
    Other,
}

impl Namespace {
    fn of_uri(uri: &str) -> Self {
        match uri {
            _ if WORD_URIS.contains(&uri) => Namespace::Word,
            COMPATIBILITY_URI => Namespace::Compatibility,
            WORD_2010_URI => Namespace::Word2010,
            _ => Namespace::Other,
        }
    }

    fn of_unbound(prefix: &str) -> Self {
        match prefix {
            "w" => Namespace::Word,
            "mc" => Namespace::Compatibility,
            "w14" => Namespace::Word2010,
            _ => Namespace::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeKind {
    Paragraph,
    Table,
    Row,
    Cell,
}

impl NodeKind {
    fn of_local(local: &str) -> Option<Self> {
        match local {
            "p" => Some(NodeKind::Paragraph),
            "tbl" => Some(NodeKind::Table),
            "tr" => Some(NodeKind::Row),
            "tc" => Some(NodeKind::Cell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) kind: NodeKind,
    pub(super) range: Range<usize>,
    pub(super) content: Range<usize>,
    pub(super) name: Range<usize>,
    pub(super) enclosing_node: Option<usize>,
    pub(super) parent_element_start: Option<usize>,
    pub(super) para_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct PartTree {
    pub(super) nodes: Vec<Node>,
}

impl PartTree {
    pub(super) fn paragraphs(&self) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .filter(|node| node.kind == NodeKind::Paragraph)
    }

    pub(super) fn ancestor(&self, index: usize, kind: NodeKind) -> Option<usize> {
        let mut at = self.nodes.get(index)?.enclosing_node;
        while let Some(parent) = at {
            let node = self.nodes.get(parent)?;
            if node.kind == kind {
                return Some(parent);
            }
            at = node.enclosing_node;
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ScanError {
    pub(super) offset: usize,
    pub(super) detail: &'static str,
}

struct Open<'s> {
    name: &'s str,
    start: usize,
    start_tag_end: usize,
    bindings: usize,
    node: Option<usize>,
    skipped: bool,
}

pub(super) fn scan_part(part: &[u8]) -> Result<PartTree, ScanError> {
    let source = std::str::from_utf8(part).map_err(|error| ScanError {
        offset: error.valid_up_to(),
        detail: "the bytes are not UTF-8",
    })?;
    let mut tree = PartTree::default();
    let mut stack: Vec<Open<'_>> = Vec::new();
    let mut bindings: Vec<(&str, &str)> = Vec::new();
    let mut skip_depth = 0usize;
    let mut scanner = Scanner::new(part);
    loop {
        let start = scanner.position();
        let token = scanner.read().map_err(|error| ScanError {
            offset: start,
            detail: error.message(),
        })?;
        let end = scanner.position();
        let body = source.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let outer = bindings.len();
                let attributes = bind(body, qname, start, &mut bindings)?;
                let (namespace, local) = resolve(&bindings, qname);
                let skipped = matches!(
                    (namespace, local),
                    (Namespace::Word, "del" | "moveFrom") | (Namespace::Compatibility, "Fallback")
                );
                let kind = (skip_depth == 0 && !skipped && namespace == Namespace::Word)
                    .then(|| NodeKind::of_local(local))
                    .flatten();
                let node = kind.map(|kind| {
                    tree.nodes.push(Node {
                        kind,
                        range: start..end,
                        content: end..end,
                        name: start + 1..start + 1 + qname.len(),
                        enclosing_node: stack.iter().rev().find_map(|open| open.node),
                        parent_element_start: stack.last().map(|open| open.start),
                        para_id: (kind == NodeKind::Paragraph)
                            .then(|| para_id(&bindings, &attributes))
                            .flatten(),
                    });
                    tree.nodes.len() - 1
                });
                skip_depth += usize::from(skipped);
                let open = Open {
                    name: qname,
                    start,
                    start_tag_end: end,
                    bindings: outer,
                    node,
                    skipped,
                };
                if token.kind == Kind::Start {
                    stack.push(open);
                } else {
                    close(&mut tree, &mut bindings, &mut skip_depth, open, end..end);
                }
            }
            Kind::End => {
                let name = xml_scan::end_name(body);
                let open = match stack.pop() {
                    Some(open) if open.name == name => open,
                    Some(_) => {
                        return Err(fault(start, "the end tag does not match the start tag"));
                    }
                    None => return Err(fault(start, "the end tag has no start tag")),
                };
                close(&mut tree, &mut bindings, &mut skip_depth, open, start..end);
            }
            Kind::Text
            | Kind::Reference
            | Kind::CData
            | Kind::Comment
            | Kind::Pi
            | Kind::Declaration
            | Kind::Doctype => {}
        }
    }
    match stack.last() {
        Some(open) => Err(fault(open.start, "the element does not end in the part")),
        None => Ok(tree),
    }
}

fn close(
    tree: &mut PartTree,
    bindings: &mut Vec<(&str, &str)>,
    skip_depth: &mut usize,
    open: Open<'_>,
    end_tag: Range<usize>,
) {
    bindings.truncate(open.bindings);
    *skip_depth = skip_depth.saturating_sub(usize::from(open.skipped));
    if let Some(node) = open.node.and_then(|node| tree.nodes.get_mut(node)) {
        node.range = open.start..end_tag.end;
        node.content = open.start_tag_end..end_tag.start;
    }
}

fn fault(offset: usize, detail: &'static str) -> ScanError {
    ScanError { offset, detail }
}

fn bind<'s>(
    body: &'s str,
    name: &str,
    start: usize,
    bindings: &mut Vec<(&'s str, &'s str)>,
) -> Result<Vec<Attribute<'s>>, ScanError> {
    let mut attributes = Attributes::new(body, name.len());
    let mut others = Vec::new();
    while let Some(attribute) = attributes
        .read()
        .map_err(|error| fault(start + 1 + error.at, "the attribute is not valid"))?
    {
        match attribute.name.split_once(':') {
            None if attribute.name == "xmlns" => bindings.push(("", attribute.value)),
            Some(("xmlns", prefix)) => bindings.push((prefix, attribute.value)),
            _ => others.push(attribute),
        }
    }
    Ok(others)
}

fn resolve<'n>(bindings: &[(&str, &str)], qname: &'n str) -> (Namespace, &'n str) {
    let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
    let namespace = match bindings.iter().rev().find(|(bound, _)| *bound == prefix) {
        Some((_, uri)) => Namespace::of_uri(uri),
        None => Namespace::of_unbound(prefix),
    };
    (namespace, local)
}

fn para_id(bindings: &[(&str, &str)], attributes: &[Attribute<'_>]) -> Option<u32> {
    let value = attributes.iter().find_map(|attribute| {
        (attribute.name.contains(':')
            && resolve(bindings, attribute.name) == (Namespace::Word2010, "paraId"))
            .then_some(attribute.value)
    })?;
    if value.len() != 8 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(value, 16).ok()
}

#[cfg(test)]
mod tests;
