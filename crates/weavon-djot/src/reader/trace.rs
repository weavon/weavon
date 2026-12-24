use weavon_ast::source::{NodeKind, NodePath, NodeRef, SourceMap, SourceSpan};
use weavon_ast::{Attr, Block, Inline};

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
    lines: Vec<usize>,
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
        let mut positioned = positioned;
        for (index, node) in nodes.into_iter().enumerate().rev() {
            let space = matches!(node, NodeRef::Inline(Inline::Space));
            while !space && positioned.last().is_some_and(|last| is_space(*last)) {
                positioned.pop();
            }
            let Some(last) = positioned.pop() else { break };
            let path = path.child(index as u32);
            let mut start = None;
            let mut joined = Vec::new();
            while is_mark(node)
                && let Some(before) = positioned.pop_if(|before| {
                    inner(*before).is_some_and(|before| node.kind().matches(before.kind()))
                })
            {
                start = position(before);
                joined.splice(..0, inner(before).unwrap_or(before).children());
            }
            if let (Some(start), Some(end)) = (start, position(last)) {
                joined.extend(inner(last).unwrap_or(last).children());
                let start = start.split('-').next().unwrap_or(start);
                let end = end.rsplit('-').next().unwrap_or(end);
                if let Some(span) = self.span(&weavon_data::concat3(start, "-", end), node.kind()) {
                    self.spans.insert(path.clone(), node.kind(), span);
                }
                self.children(&path, node.children(), joined, None);
            } else {
                self.node(path, node, last, outer);
            }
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
        let wrapper = attribute(positioned, crate::inlines::wrapper_key(true)).is_some();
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
        let mut end = *self.offsets.get(self.index(end)?.checked_add(1)?)?;
        if !kind.is_inline() {
            end = start + self.source.get(start..end)?.trim_end().len();
        }
        SourceSpan::from_range(start..end)
    }

    fn index(&self, place: &str) -> Option<usize> {
        let (line, column) = place.split_once(':')?;
        let line = self
            .lines
            .get(weavon_data::parse_usize(line)?.checked_sub(1)?)?;
        line.checked_add(weavon_data::parse_usize(column)?)?
            .checked_sub(1)
    }
}

fn is_mark(node: NodeRef<'_>) -> bool {
    matches!(
        node.kind(),
        NodeKind::Emph | NodeKind::Strong | NodeKind::Subscript | NodeKind::Superscript
    )
}

fn inner(node: NodeRef<'_>) -> Option<NodeRef<'_>> {
    match node {
        NodeRef::Inline(Inline::Span(b)) if b.0.id.is_empty() && b.0.classes.is_empty() => {
            b.1.first().map(NodeRef::Inline)
        }
        _ => None,
    }
}

fn is_space(node: NodeRef<'_>) -> bool {
    match node {
        NodeRef::Inline(Inline::Span(b)) => matches!(b.1.as_slice(), [Inline::Space]),
        NodeRef::Inline(Inline::Space) => true,
        _ => false,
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
    attribute(node, crate::inlines::position_key(true))
}

fn attribute<'a>(node: NodeRef<'a>, name: &str) -> Option<&'a str> {
    let mut attributes = attr(node)?.attributes.iter().rev();
    attributes
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}
