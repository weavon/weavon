use weavon_ast::Block;
use weavon_ast::source::{NodeKind, SourceSpan, SpanRecorder};

/// The start and the end of a node in the input of the parser.
pub(crate) type Place = (usize, usize);

/// Records places of the parser input as spans of the source text.
pub(crate) struct Trace {
    pub(crate) recorder: SpanRecorder,
    /// The input offset of each source byte that is not in the input, in order.
    removed: Vec<usize>,
}

impl Trace {
    pub(crate) fn new(recorder: SpanRecorder) -> Self {
        Self {
            recorder,
            removed: Vec::new(),
        }
    }

    pub(crate) fn removed(&mut self, offset: usize, bytes: usize) {
        self.removed.extend(std::iter::repeat_n(offset, bytes));
    }

    fn span(&self, (start, end): Place) -> SourceSpan {
        let before = self.removed.partition_point(|&offset| offset <= start);
        let inside = self.removed.partition_point(|&offset| offset < end);
        SourceSpan::from_range(start + before..end + inside).unwrap_or_default()
    }

    pub(crate) fn record(&mut self, kind: NodeKind, place: Place) {
        let span = self.span(place);
        self.recorder.record(kind, span);
    }

    /// Records a list or another container with the places of its items and terms.
    pub(crate) fn record_list(&mut self, block: &Block, place: Place, items: &[(Place, Place)]) {
        self.record(NodeKind::of_block(block), place);
        let terms = matches!(block, Block::DefinitionList(_));
        for &(item, term) in items {
            let kind = if terms {
                NodeKind::DefItem
            } else {
                NodeKind::Item
            };
            self.recorder.record_nested(kind, self.span(item));
            if terms {
                self.recorder.record_nested(NodeKind::Term, self.span(term));
            }
        }
    }

    /// Records the inlines of a text that starts at an input offset.
    pub(crate) fn inlines(&mut self, start: usize) -> InlineTrace<'_> {
        InlineTrace {
            marks: Vec::new(),
            trace: self,
            start,
        }
    }
}

/// Records the inlines of one text.
pub(crate) struct InlineTrace<'a> {
    trace: &'a mut Trace,
    start: usize,
    marks: Vec<weavon_ast::source::RecorderMark>,
}

impl InlineTrace<'_> {
    pub(crate) fn open(&mut self) {
        self.marks.push(self.trace.recorder.mark());
    }

    /// Records the last open code, or removes the records in it when it makes no node.
    pub(crate) fn close(&mut self, code: u8, (start, end): Place) {
        let kind = match code {
            b'B' => Some(NodeKind::Strong),
            b'I' => Some(NodeKind::Emph),
            b'F' => Some(NodeKind::Span),
            b'C' => Some(NodeKind::Code),
            b'L' => Some(NodeKind::Link),
            _ => None,
        };
        if let Some(mark) = self.marks.pop()
            && matches!(code, b'C' | b'E' | b'X' | b'Z')
        {
            self.trace.recorder.truncate(mark);
        }
        if let Some(kind) = kind {
            let place = (self.start + start, self.start + end);
            self.trace.record(kind, place);
        }
    }
}
