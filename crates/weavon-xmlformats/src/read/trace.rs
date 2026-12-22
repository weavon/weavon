use weavon_ast::source::{NodeKind, SourceSpan, SpanRecorder};

use weavon_ast::SortCold as _;

use super::{Element, Node, Read, space};

/// The source places of the XML nodes, and the spans that the reader records.
pub(super) struct Trace {
    pub(super) recorder: SpanRecorder,
    /// The address, the span and the end of the start tag of each node, in address order.
    places: Vec<(usize, SourceSpan, u32)>,
}

/// The offsets of an element in the source.
#[derive(Clone, Copy, Default)]
struct Tags {
    start: usize,
    /// The end of the start tag.
    open: usize,
    /// The start of the end tag.
    close: usize,
    end: usize,
}

/// Finds the tags of each element of a well-formed input, in document order.
fn tags(input: &str) -> Option<Vec<Tags>> {
    let mut elements: Vec<Tags> = Vec::new();
    let mut open = Vec::new();
    let mut offset = 0;
    while let Some(at) = input.get(offset..)?.find('<') {
        let start = offset + at;
        let rest = input.get(start..)?;
        let after = |end: &str| Some(start + rest.find(end)? + end.len());
        offset = if rest.starts_with("<!--") {
            after("-->")?
        } else if rest.starts_with("<![CDATA[") {
            after("]]>")?
        } else if rest.starts_with("<?") {
            after("?>")?
        } else if rest.starts_with("</") {
            let end = after(">")?;
            let element: &mut Tags = elements.get_mut(open.pop()?)?;
            (element.close, element.end) = (start, end);
            end
        } else {
            let end = start + tag_length(rest)?;
            if !rest.starts_with("<!") {
                if !input.get(..end)?.ends_with("/>") {
                    open.push(elements.len());
                }
                elements.push(Tags {
                    start,
                    open: end,
                    close: end,
                    end,
                });
            }
            end
        };
    }
    open.is_empty().then_some(elements)
}

/// The length of a start tag or of a document type declaration.
fn tag_length(text: &str) -> Option<usize> {
    let (mut quote, mut subset) = (None, false);
    for (index, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), _) if open != byte => {}
            (Some(_), _) => quote = None,
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'[') => subset = true,
            (None, b']') => subset = false,
            (None, b'>') if !subset => return Some(index + 1),
            _ => {}
        }
    }
    None
}

impl Trace {
    /// Returns `None` when the elements of the tree and of the text are not the same,
    /// for example when an entity adds an element.
    pub(super) fn new(recorder: SpanRecorder, input: &str, nodes: &[Node]) -> Option<Self> {
        let mut elements = tags(input)?.into_iter();
        let mut places = Vec::new();
        let mut add = |address: usize, start: usize, open: usize, end: usize| {
            if let (Some(span), Ok(open)) =
                (SourceSpan::from_range(start..end), u32::try_from(open))
            {
                places.push((address, span, open));
            }
        };
        let mut stack = vec![(nodes.iter(), 0, input.len(), None)];
        while let Some((children, cursor, close, pending)) = stack.last_mut() {
            let node = children.next();
            let next = match node {
                Some(Node::Text(text)) => {
                    *pending = Some(std::ptr::from_ref(text).addr());
                    continue;
                }
                Some(Node::Element(_)) => elements.next()?,
                None => Tags {
                    start: *close,
                    ..Tags::default()
                },
            };
            if let Some(address) = pending.take() {
                let text = input.get(*cursor..next.start)?;
                let start = next.start - text.trim_start_matches(space).len();
                let length = text.trim_matches(space).len();
                if length > 0 {
                    add(address, start, start, start + length);
                }
            }
            if let Some(Node::Element(element)) = node {
                *cursor = next.end;
                let address = std::ptr::from_ref(element).addr();
                add(address, next.start, next.open, next.end);
                stack.push((element.children.iter(), next.open, next.close, None));
            } else {
                stack.pop();
            }
        }
        places.sort_cold_by_key(|place| place.0);
        elements
            .next()
            .is_none()
            .then_some(Self { recorder, places })
    }

    fn place(&self, address: usize) -> Option<(SourceSpan, u32)> {
        let index = self
            .places
            .binary_search_by_key(&address, |place| place.0)
            .ok()?;
        let (_, span, open) = self.places.get(index)?;
        Some((*span, *open))
    }

    /// The span of a list of nodes without the white space at its ends.
    pub(super) fn span(&self, nodes: &[Node]) -> Option<SourceSpan> {
        let places = nodes.iter().filter_map(|node| {
            let address = match node {
                Node::Element(element) => std::ptr::from_ref(element).addr(),
                Node::Text(text) => std::ptr::from_ref(text).addr(),
            };
            Some(self.place(address)?.0)
        });
        places.reduce(SourceSpan::cover)
    }

    pub(super) fn element(&self, element: &Element) -> Option<SourceSpan> {
        Some(self.place(std::ptr::from_ref(element).addr())?.0)
    }
}

impl Read<'_, '_> {
    /// Records a node that the reader made from an element.
    pub(crate) fn mark(&mut self, kind: NodeKind, el: &Element) {
        let span = self.trace.as_ref().and_then(|trace| trace.element(el));
        self.mark_span(kind, span);
    }

    /// Records a node that the reader made for an element without its content.
    pub(super) fn mark_open(&mut self, kind: NodeKind, el: &Element) {
        let address = std::ptr::from_ref(el).addr();
        let place = self.trace.as_ref().and_then(|trace| trace.place(address));
        let span = place.map(|(span, open)| SourceSpan::new(span.start, open));
        self.mark_span(kind, span);
    }

    /// Records the label that the reader adds to a question or an answer, without a text.
    pub(super) fn mark_label(&mut self, el: &Element) {
        let first = el
            .elements()
            .next()
            .and_then(|first| self.trace.as_ref()?.element(first));
        let label = first.map(|first| SourceSpan::new(first.start, first.start));
        self.mark_nested(label.map(|label| (NodeKind::Strong, label)));
    }

    /// Records a mark after the nodes in it and after it.
    pub(super) fn mark_nested(&mut self, mark: Option<(NodeKind, SourceSpan)>) {
        if let (Some(trace), Some((kind, span))) = (&mut self.trace, mark) {
            trace.recorder.record_nested(kind, span);
        }
    }

    pub(super) fn mark_nodes(&mut self, kind: NodeKind, nodes: &[Node]) {
        let span = self.trace.as_ref().and_then(|trace| trace.span(nodes));
        self.mark_span(kind, span);
    }

    pub(super) fn mark_span(&mut self, kind: NodeKind, span: Option<SourceSpan>) {
        if let (Some(trace), Some(span)) = (&mut self.trace, span) {
            trace.recorder.record(kind, span);
        }
    }
}
