use std::ops::Range;

use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::EditResult;
use super::super::index::PartKind;
use super::inspect::{
    Container, ParaMeta, SkeletonItem, decode_xml_attr, find_attr, local, read_token,
};

#[derive(Debug)]
enum Frame {
    Root,
    Body,
    Entry { container_idx: usize },
    Table { rows: Vec<Vec<usize>> },
    Row,
    Cell { container_idx: usize },
    Opaque { start: usize },
    Other,
}

struct ContainerBuilder {
    kind: PartKind,
    root_container_depth: usize,
    is_entry_part: bool,
    skeleton: Vec<SkeletonItem>,
    containers: Vec<Container>,
    stack: Vec<Frame>,
    current_top_segment: Option<usize>,
    segment_counter: usize,
    next_para: usize,
}

impl ContainerBuilder {
    fn new(kind: PartKind) -> Self {
        let root_container_depth = match kind {
            PartKind::Document => 2usize,
            PartKind::Header | PartKind::Footer => 1usize,
            PartKind::Footnotes | PartKind::Endnotes | PartKind::Comments => 2usize,
            PartKind::Other | PartKind::Binary => 1usize,
        };
        let is_entry_part = matches!(
            kind,
            PartKind::Footnotes | PartKind::Endnotes | PartKind::Comments
        );
        Self {
            kind,
            root_container_depth,
            is_entry_part,
            skeleton: Vec::new(),
            containers: Vec::new(),
            stack: Vec::new(),
            current_top_segment: None,
            segment_counter: 0,
            next_para: 0,
        }
    }

    fn close_top_segment(&mut self, at: usize) {
        if let Some(seg) = self.current_top_segment.take()
            && let Some(c) = self.containers.get_mut(seg)
        {
            c.insert_before = at;
        }
    }

    fn start_top_segment(&mut self, at: usize) -> usize {
        let idx = self.containers.len();
        self.containers.push(Container {
            insert_before: at,
            paragraphs: Vec::new(),
        });
        self.skeleton
            .push(SkeletonItem::Segment(self.segment_counter));
        self.segment_counter += 1;
        idx
    }

    fn on_start_or_empty(
        &mut self,
        source: &str,
        body: &str,
        body_start: usize,
        span: Range<usize>,
        is_start: bool,
        paragraphs: &mut [ParaMeta],
    ) {
        let (start, end) = (span.start, span.end);
        let (qname, _) = xml_scan::split_name(body);
        let loc = local(qname);
        let depth = self.stack.len();

        if self.stack.iter().any(|f| matches!(f, Frame::Opaque { .. })) {
            if is_start {
                self.stack.push(Frame::Other);
            }
            return;
        }
        if depth == 0 {
            if is_start {
                self.stack.push(Frame::Root);
            }
            return;
        }
        if self.kind == PartKind::Document && depth == 1 && loc == "body" {
            if is_start {
                self.stack.push(Frame::Body);
            }
            return;
        }
        if self.is_entry_part && depth == 1 && matches!(loc, "footnote" | "endnote" | "comment") {
            let id = find_attr(body, body_start, qname.len(), "id")
                .map(|(v, _)| decode_xml_attr(v).into_owned())
                .unwrap_or_default();
            let container_idx = self.containers.len();
            self.containers.push(Container {
                insert_before: end,
                paragraphs: Vec::new(),
            });
            self.skeleton.push(SkeletonItem::Entry {
                kind: loc.to_owned(),
                id,
            });
            if is_start {
                self.stack.push(Frame::Entry { container_idx });
            }
            return;
        }

        let in_top = !self.is_entry_part && depth == self.root_container_depth;
        let in_cell = matches!(self.stack.last(), Some(Frame::Cell { .. }));
        let in_entry = matches!(self.stack.last(), Some(Frame::Entry { .. }));

        if loc == "p" && (in_top || in_cell || in_entry) {
            while self.next_para < paragraphs.len()
                && paragraphs[self.next_para].range.start < start
            {
                self.next_para += 1;
            }
            if self.next_para < paragraphs.len() && paragraphs[self.next_para].range.start == start
            {
                let p_idx = self.next_para;
                self.next_para += 1;
                let container_idx = if in_top {
                    if let Some(seg) = self.current_top_segment {
                        seg
                    } else {
                        let seg = self.start_top_segment(start);
                        self.current_top_segment = Some(seg);
                        seg
                    }
                } else if let Some(Frame::Cell { container_idx } | Frame::Entry { container_idx }) =
                    self.stack.last()
                {
                    *container_idx
                } else {
                    return;
                };
                if let Some(c) = self.containers.get_mut(container_idx) {
                    c.paragraphs.push(p_idx);
                }
                if let Some(meta) = paragraphs.get_mut(p_idx) {
                    meta.container = container_idx;
                }
            }
            if is_start {
                self.stack.push(Frame::Other);
            }
            return;
        }

        if loc == "tbl" && (in_top || in_cell || in_entry) {
            if in_top {
                self.close_top_segment(start);
            }
            if is_start {
                self.stack.push(Frame::Table { rows: Vec::new() });
            } else {
                self.skeleton.push(SkeletonItem::Table(Vec::new()));
            }
            return;
        }

        if loc == "tr" && matches!(self.stack.last(), Some(Frame::Table { .. })) {
            if let Some(Frame::Table { rows }) = self.stack.last_mut() {
                rows.push(Vec::new());
            }
            if is_start {
                self.stack.push(Frame::Row);
            }
            return;
        }

        if loc == "tc" && matches!(self.stack.last(), Some(Frame::Row)) {
            let container_idx = self.containers.len();
            self.containers.push(Container {
                insert_before: end,
                paragraphs: Vec::new(),
            });
            let table_idx = self.stack.len().saturating_sub(2);
            if let Some(Frame::Table { rows }) = self.stack.get_mut(table_idx)
                && let Some(row) = rows.last_mut()
            {
                row.push(container_idx);
            }
            if is_start {
                self.stack.push(Frame::Cell { container_idx });
            }
            return;
        }

        if in_top && loc == "sectPr" {
            self.close_top_segment(start);
            if is_start {
                self.stack.push(Frame::Other);
            }
            return;
        }

        if (in_top || in_cell || in_entry) && matches!(loc, "sdt" | "customXml" | "altChunk") {
            if in_top {
                self.close_top_segment(start);
            }
            if is_start {
                self.stack.push(Frame::Opaque { start });
            } else {
                let bytes = source.as_bytes().get(start..end).unwrap_or_default();
                self.skeleton
                    .push(SkeletonItem::Opaque(Sha256Digest::of(bytes)));
            }
            return;
        }

        if is_start {
            self.stack.push(Frame::Other);
        }
    }

    fn on_end(&mut self, source: &str, start: usize, end: usize) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        match frame {
            Frame::Body | Frame::Root => self.close_top_segment(start),
            Frame::Entry { container_idx } | Frame::Cell { container_idx } => {
                if let Some(c) = self.containers.get_mut(container_idx) {
                    c.insert_before = start;
                }
            }
            Frame::Table { rows } => {
                let mut shape = Vec::with_capacity(rows.len());
                for row in rows {
                    shape.push(vec![1usize; row.len()]);
                }
                self.skeleton.push(SkeletonItem::Table(shape));
            }
            Frame::Opaque { start: o_start } => {
                let bytes = source.as_bytes().get(o_start..end).unwrap_or_default();
                self.skeleton
                    .push(SkeletonItem::Opaque(Sha256Digest::of(bytes)));
            }
            Frame::Row | Frame::Other => {}
        }
    }
}

pub(super) fn build_containers(
    source: &str,
    part_path: &str,
    kind: PartKind,
    paragraphs: &mut [ParaMeta],
) -> EditResult<(Vec<SkeletonItem>, Vec<Container>)> {
    let mut builder = ContainerBuilder::new(kind);
    let mut scanner = Scanner::new(source.as_bytes());
    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, part_path)?;
        let end = scanner.position();
        let body = source.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => builder.on_start_or_empty(
                source,
                body,
                body_start,
                start..end,
                token.kind == Kind::Start,
                paragraphs,
            ),
            Kind::End => builder.on_end(source, start, end),
            _ => {}
        }
    }
    Ok((builder.skeleton, builder.containers))
}
