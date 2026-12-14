use std::ops::Range;

use weavon_core::shared::xml_scan::{self, Attribute, Attributes, Kind, Scanner};

const WORD_URIS: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const COMPATIBILITY_URI: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const WORD_2010_URI: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// The namespaces that the scan tells apart. A prefix that no declaration
/// binds keeps its usual namespace, as in `weavon_archive::ooxml`.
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

/// The elements of a WordprocessingML part that an edit addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeKind {
    /// `w:p`
    Paragraph,
    /// `w:tbl`
    Table,
    /// `w:tr`
    Row,
    /// `w:tc`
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

/// One element of a [`PartTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) kind: NodeKind,
    /// The element, from the `<` of its start tag to the `>` of its end tag.
    pub(super) range: Range<usize>,
    /// The bytes between the start tag and the end tag. An empty element has
    /// an empty range at its end.
    pub(super) content: Range<usize>,
    /// The qualified name in the start tag.
    pub(super) name: Range<usize>,
    /// The index of the nearest node that holds this node.
    pub(super) parent: Option<usize>,
    /// The start of the element that directly holds this element, or
    /// `usize::MAX` for the root element. Two nodes with the same holder are
    /// siblings.
    pub(super) holder: usize,
    /// The `w14:paraId` of a paragraph, when it has 8 hexadecimal digits.
    pub(super) para_id: Option<u32>,
}

/// The paragraphs, tables, rows, and cells of a part, in the order of their
/// start tags.
///
/// The scan skips the content of `mc:Fallback`, `w:del`, and `w:moveFrom`,
/// as `weavon_archive::ooxml::Dialect::Word` does. A paragraph inside a text
/// box is a node, and its range is inside the range of the paragraph that
/// holds the text box.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct PartTree {
    pub(super) nodes: Vec<Node>,
}

impl PartTree {
    /// Returns the paragraphs in document order. The position of a paragraph
    /// in this sequence, plus one, is its block number.
    pub(super) fn paragraphs(&self) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .filter(|node| node.kind == NodeKind::Paragraph)
    }

    /// Returns the nearest node of kind `kind` that holds node `index`.
    pub(super) fn ancestor(&self, index: usize, kind: NodeKind) -> Option<usize> {
        let mut at = self.nodes.get(index)?.parent;
        while let Some(parent) = at {
            let node = self.nodes.get(parent)?;
            if node.kind == kind {
                return Some(parent);
            }
            at = node.parent;
        }
        None
    }
}

/// A fault in the bytes of a part.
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

/// Reads the [`PartTree`] of `part`, which must be UTF-8 and well-formed XML.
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
                        parent: stack.iter().rev().find_map(|open| open.node),
                        holder: stack.last().map_or(usize::MAX, |open| open.start),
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

/// Adds the namespace declarations of a start tag to `bindings`, and
/// returns its other attributes. A declaration with a reference in its
/// value binds a namespace that the scan does not tell apart.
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

/// Reads a `w14:paraId` value of 8 hexadecimal digits.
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
