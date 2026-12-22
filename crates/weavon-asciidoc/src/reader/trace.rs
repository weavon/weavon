//! The source spans of the nodes, from the addresses of the text slices.

use weavon_ast::Inline;
use weavon_ast::source::{NodeKind, SourceSpan, SpanRecorder};
use weavon_core::shared::str_range;

use super::{State, inlines};

pub(super) struct Trace<'a> {
    pub recorder: SpanRecorder,
    /// The text of the current source and its offset in all sources.
    pub source: &'a str,
    pub base: usize,
    joins: Vec<Join>,
    /// The nodes go to their places in the records and not after them.
    pub nested: bool,
    /// The reader makes a `Code` node of each word.
    pub mono: bool,
    words: Vec<SourceSpan>,
}

/// A text that the reader joined from lines, by address.
struct Join {
    address: usize,
    len: usize,
    /// The offset in the text of each line, with the place of the line.
    lines: Vec<(usize, Option<usize>)>,
}

impl<'a> Trace<'a> {
    pub(super) fn new(recorder: SpanRecorder) -> Self {
        Self {
            recorder,
            source: "",
            base: 0,
            joins: Vec::new(),
            nested: false,
            mono: false,
            words: Vec::new(),
        }
    }

    pub(super) fn next_source(&mut self, source: &'a str) {
        let len = self.source.len();
        self.base += len + usize::from(len > 0 && !self.source.ends_with('\n'));
        self.source = source;
    }

    /// The source offset of the byte at an address.
    fn place(&self, address: usize) -> Option<usize> {
        let offset = |start: usize, len| Some(address.wrapping_sub(start)).filter(|at| *at < len);
        if let Some(at) = offset(self.source.as_ptr() as usize, self.source.len()) {
            return Some(self.base + at);
        }
        let mut joins = self.joins.iter().rev();
        let (join, at) = joins.find_map(|join| Some((join, offset(join.address, join.len)?)))?;
        let next = join.lines.partition_point(|line| line.0 <= at);
        let (start, place) = join.lines.get(next.checked_sub(1)?)?;
        Some((*place)? + at - start)
    }

    /// The span from the first word of `first` to the last word of `last`.
    fn span(&self, first: &str, last: &str) -> Option<SourceSpan> {
        let start = self.place(first.trim_start().as_ptr() as usize)?;
        let last = last.trim_end();
        let end = self.place((last.as_ptr() as usize + last.len()).checked_sub(1)?)?;
        SourceSpan::from_range(start..end + 1).filter(|span| !span.is_empty())
    }

    pub(super) fn mark(&mut self, kind: NodeKind, first: &str, last: &str) {
        if let Some(span) = self.span(first, last) {
            self.record(kind, span);
        }
    }

    fn record(&mut self, kind: NodeKind, span: SourceSpan) {
        if self.nested {
            self.recorder.record_nested(kind, span);
        } else {
            self.recorder.record(kind, span);
        }
    }

    pub(super) fn mark_nested(&mut self, kind: NodeKind, first: &str, last: &str) {
        let nested = std::mem::replace(&mut self.nested, true);
        self.mark(kind, first, last);
        self.nested = nested;
    }
}

/// The run of text that an inline loop reads, for the words of a `Code` node.
#[derive(Default)]
pub(super) struct Word {
    pub start: Option<usize>,
    pub step: usize,
}

impl State<'_> {
    /// Follows the words of `text` before the step at `at`.
    pub(super) fn follow_word(
        &mut self,
        word: &mut Word,
        text: &str,
        output: &[Inline],
        at: usize,
    ) {
        let Some(trace) = self.trace.as_mut().filter(|trace| trace.mono) else {
            return;
        };
        let inside = matches!(output.last(), Some(Inline::Str(_)));
        if inside {
            word.start.get_or_insert(word.step);
        }
        if (!inside || at == text.len())
            && let Some(start) = word.start.take()
        {
            let end = if inside { at } else { word.step };
            let text = str_range(text, start, end);
            trace.words.extend(trace.span(text, text));
        }
        word.step = at;
    }

    pub(super) fn mark(&mut self, kind: NodeKind, text: &str) {
        if let Some(trace) = &mut self.trace {
            trace.mark(kind, text, text);
        }
    }

    pub(super) fn mark_nested(&mut self, kind: NodeKind, text: &str) {
        if let Some(trace) = &mut self.trace {
            trace.mark_nested(kind, text, text);
        }
    }

    pub(super) fn mark_lines(&mut self, kind: NodeKind, lines: &[&str]) {
        if let Some(trace) = &mut self.trace {
            let mut words = lines.iter().filter(|line| !line.trim().is_empty());
            if let Some(first) = words.next() {
                trace.mark(kind, first, words.next_back().unwrap_or(first));
            }
        }
    }

    /// Makes a `Code` node of each word up to [`State::end_mono`].
    pub(super) fn start_mono(&mut self) -> (bool, usize) {
        self.trace.as_mut().map_or((false, 0), |trace| {
            (std::mem::replace(&mut trace.mono, true), trace.words.len())
        })
    }

    /// Records the words after a start, or `whole` when it is one node.
    pub(super) fn end_mono(&mut self, (mono, first): (bool, usize), whole: Option<&str>) {
        if let Some(trace) = &mut self.trace {
            trace.mono = mono;
            let words = trace.words.split_off(first);
            if let Some(text) = whole {
                trace.mark(NodeKind::Code, text, text);
            } else {
                for span in words {
                    trace.recorder.record_nested(NodeKind::Code, span);
                }
            }
        }
    }

    /// Records the inline of `text`. A reference is a link or a note later.
    pub(super) fn mark_inline(&mut self, inline: &Inline, text: &str) {
        if self.trace.is_some() {
            let kind = match inline {
                Inline::RawInline(b) if b.0.0 == inlines::REFERENCE => NodeKind::Link,
                Inline::RawInline(b) if b.0.0 == inlines::NOTE => NodeKind::Note,
                _ => NodeKind::of_inline(inline),
            };
            self.mark(kind, text);
        }
    }

    /// Records the line break of `text`, which can have no word.
    pub(super) fn mark_break(&mut self, text: &str) {
        if let Some(trace) = &mut self.trace
            && let Some(place) = trace.place(text.as_ptr() as usize)
            && let Some(span) = SourceSpan::from_range(place..place + text.len())
        {
            trace.record(NodeKind::LineBreak, span);
        }
    }

    /// Records the nodes that the HTML reader made from `text`.
    pub(super) fn mark_html(&mut self, text: &str, inline: bool) {
        let Some(trace) = &mut self.trace else {
            return;
        };
        let spans = std::mem::take(self.context.span_table_mut());
        for (path, entry) in spans.iter() {
            let kind = match entry.kind {
                NodeKind::Para | NodeKind::Plain if inline && path.depth() == 1 => continue,
                NodeKind::RawBlock if inline => NodeKind::RawInline,
                kind => kind,
            };
            let range = entry.span.range();
            // The HTML reader adds line ends after the text.
            let text = str_range(text, range.start, range.end.min(text.len()));
            trace.mark_nested(kind, text, text);
        }
    }

    /// Keeps the places of the lines of `text` until [`State::unjoin`].
    pub(super) fn join(&mut self, text: &str, lines: &[&str]) {
        if let Some(trace) = &mut self.trace {
            let mut at = 0;
            let lines = lines.iter().map(|line| {
                let start = at;
                at += line.len() + 1;
                (start, trace.place(line.as_ptr() as usize))
            });
            let lines = lines.collect();
            trace.joins.push(Join {
                address: text.as_ptr() as usize,
                len: text.len(),
                lines,
            });
        }
    }

    pub(super) fn unjoin(&mut self) {
        if let Some(trace) = &mut self.trace {
            trace.joins.pop();
        }
    }
}
