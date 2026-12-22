//! The source spans of the nodes, from the positions of a second parse.

use weavon_ast::source::{NodeKind, NodePath, NodeRef, SourceMap, SourceSpan};
use weavon_ast::{Attr, Block, Inline};

/// Records the span of each node of `blocks`. `positioned` is the tree of
/// the same source text with a `data-pos` attribute on each node.
pub(super) fn record(
    source: &str,
    tab_stop: i64,
    blocks: &[Block],
    positioned: &[Block],
    spans: &mut SourceMap,
) {
    let mut trace = Trace {
        source,
        lines: Vec::new(),
        offsets: Vec::new(),
        spans,
    };
    super::expand_tabs(source, tab_stop, &mut |offset, column, _| {
        if column == 0 {
            trace.lines.push(trace.offsets.len());
        }
        trace.offsets.push(offset);
    });
    trace.offsets.push(source.len());
    let nodes = |blocks| <[Block]>::iter(blocks).map(NodeRef::Block).collect();
    trace.children(&NodePath::root(), nodes(blocks), nodes(positioned), None);
}

struct Trace<'a> {
    source: &'a str,
    /// The index in `offsets` of the first character of each line.
    lines: Vec<usize>,
    /// The offset of each character after the expansion of the tabs.
    offsets: Vec<usize>,
    spans: &'a mut SourceMap,
}

impl Trace<'_> {
    /// Follows two lists from the end, because the label of a task item adds
    /// nodes only at the start.
    fn children(
        &mut self,
        path: &NodePath,
        nodes: Vec<NodeRef<'_>>,
        positioned: Vec<NodeRef<'_>>,
        outer: Option<&str>,
    ) {
        let pairs = nodes.into_iter().enumerate().rev();
        for ((index, node), positioned) in pairs.zip(positioned.into_iter().rev()) {
            self.node(path.child(index as u32), node, positioned, outer);
        }
    }

    fn node(
        &mut self,
        path: NodePath,
        node: NodeRef<'_>,
        positioned: NodeRef<'_>,
        outer: Option<&str>,
    ) {
        let kind = node.kind();
        let position = position(positioned).or(outer);
        let mut children = positioned.children();
        if !kind.matches(positioned.kind()) {
            if let (None, Some(inner), 1) = (outer, children.pop(), children.len() + 1) {
                self.node(path, node, inner, position);
            }
            return;
        }
        if !matches!(kind, NodeKind::Str | NodeKind::Space | NodeKind::SoftBreak)
            && let Some(span) = position.and_then(|text| self.span(text, kind))
        {
            self.spans.insert(path.clone(), kind, span);
        }
        let wrapper = attr(node).is_some_and(|attr| attr.get("wrapper") == Some("1"));
        self.children(
            &path,
            node.children(),
            children,
            position.filter(|_| wrapper),
        );
    }

    fn span(&self, position: &str, kind: NodeKind) -> Option<SourceSpan> {
        let (start, end) = position.split_once('-')?;
        let start = *self.offsets.get(self.index(start)?)?;
        let mut end = *self.offsets.get(self.index(end)? + 1)?;
        if !kind.is_inline() {
            end = start + self.source.get(start..end)?.trim_end().len();
        }
        SourceSpan::from_range(start..end)
    }

    /// The index in `offsets` of a `line:column` place.
    fn index(&self, place: &str) -> Option<usize> {
        let (line, column) = place.split_once(':')?;
        let line = self
            .lines
            .get(line.parse::<usize>().ok()?.checked_sub(1)?)?;
        (line + column.parse::<usize>().ok()?).checked_sub(1)
    }
}

fn attr(node: NodeRef<'_>) -> Option<&Attr> {
    Some(match node {
        NodeRef::Block(Block::CodeBlock(b)) => &b.0,
        NodeRef::Block(Block::Header(b)) => &b.1,
        NodeRef::Block(Block::Div(b)) => &b.0,
        NodeRef::Block(Block::Table(b)) => &b.attr,
        NodeRef::Inline(Inline::Code(b)) => &b.0,
        NodeRef::Inline(Inline::Link(b) | Inline::Image(b)) => &b.0,
        NodeRef::Inline(Inline::Span(b)) => &b.0,
        _ => return None,
    })
}

fn position(node: NodeRef<'_>) -> Option<&str> {
    let mut attributes = attr(node)?.attributes.iter().rev();
    attributes
        .find(|(key, _)| key == "data-pos")
        .map(|(_, value)| value.as_str())
}
