use std::sync::Arc;

use weavon_ast::source::{NodeRef, SpanEntry, for_each_node};
use weavon_ast::{Block, Inline};
use weavon_core::{Context, IncludeOrigin, SourceMap, SourceSpan, SpanTable};

use super::Directive;

#[derive(Debug, Default)]
pub(super) struct FileSpans {
    pub(super) name: String,
    pub(super) text: String,
    pub(super) skipped: u32,
    nodes: Vec<Record>,
    pub(super) children: Vec<Arc<FileSpans>>,
}

#[derive(Debug)]
enum Record {
    Node(SpanEntry),
    Skip(usize),
    Include(Option<SourceSpan>),
}

impl FileSpans {
    pub(super) fn record(blocks: &[Block], spans: &SpanTable) -> Self {
        let mut file = Self::default();
        let mut note = None;
        for_each_node(blocks, &mut |path, node| {
            if note.is_some_and(|depth| path.depth() <= depth) {
                note = None;
            }
            if note.is_none() && matches!(node, NodeRef::Inline(Inline::Note(_))) {
                note = Some(path.depth());
            }
            if note.is_none() && node.as_block().and_then(Directive::from_block).is_some() {
                file.nodes.push(Record::Include(spans.get(path)));
                return false;
            }
            if let Some(entry) = spans.entry(path) {
                file.nodes.push(Record::Node(entry));
            } else if let Some(Record::Skip(count)) = file.nodes.last_mut() {
                *count += 1;
            } else {
                file.nodes.push(Record::Skip(1));
            }
            true
        });
        file
    }

    pub(super) fn generated(blocks: &[Block]) -> Self {
        let mut count = 0;
        for_each_node(blocks, &mut |_, _| {
            count += 1;
            true
        });
        let mut file = Self::default();
        if count > 0 {
            file.nodes.push(Record::Skip(count));
        }
        file
    }

    fn flatten(&self, sources: &mut SourceMap, base: Option<u32>, output: &mut Vec<Record>) {
        let mut children = self.children.iter();
        for record in &self.nodes {
            match *record {
                Record::Node(entry) => match base {
                    Some(offset) => output.push(Record::Node(SpanEntry {
                        span: entry.span.shift(offset),
                        ..entry
                    })),
                    None => output.push(Record::Skip(1)),
                },
                Record::Skip(n) => output.push(Record::Skip(n)),
                Record::Include(site) => {
                    let Some(child) = children.next() else {
                        continue;
                    };
                    let offset = site.filter(|_| !child.name.is_empty()).and_then(|span| {
                        let included_from = sources.map_reader_span(span.shift(base?))?;
                        sources.add_included_segment(
                            &child.name,
                            &child.text,
                            IncludeOrigin { included_from },
                            child.skipped,
                        )
                    });
                    child.flatten(sources, offset, output);
                }
            }
        }
    }

    pub(super) fn apply(self, blocks: &[Block], context: &mut Context) {
        if self.children.is_empty() {
            return;
        }
        let mut records = Vec::new();
        self.flatten(context.source_map_mut(), Some(0), &mut records);
        let mut records = records.into_iter();
        let spans = context.span_table_mut();
        spans.clear();
        let mut skip = 0;
        for_each_node(blocks, &mut |path, _| {
            if skip > 0 {
                skip -= 1;
            } else {
                match records.next() {
                    Some(Record::Node(entry)) => spans.insert(path.clone(), entry.kind, entry.span),
                    Some(Record::Skip(n)) => skip = n - 1,
                    _ => return false,
                }
            }
            true
        });
    }
}
