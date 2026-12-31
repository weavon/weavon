use std::collections::HashMap;
use std::ops::Range;

use weavon_archive::opc::{Relationship, rels_part_for, resolve_target};
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::{Package, PartKind};
use super::super::scan::NodeKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SkeletonItem {
    Segment(usize),
    Table(Vec<Vec<usize>>),
    Entry { kind: String, id: String },
    Opaque(Sha256Digest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StyleSig {
    pub(super) style: Option<String>,
    pub(super) num_id: Option<String>,
    pub(super) ilvl: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HyperlinkTarget {
    pub(super) target: Option<String>,
    pub(super) anchor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HyperlinkSpan {
    pub(super) range: Range<usize>,
    pub(super) target: HyperlinkTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParaImage {
    pub(super) run_range: Range<usize>,
    pub(super) embed_value_range: Range<usize>,
    pub(super) target_path: String,
    pub(super) digest: Sha256Digest,
}

#[derive(Debug, Clone)]
pub(super) struct ParaMeta {
    pub(super) index: usize,
    pub(super) range: Range<usize>,
    pub(super) content: Range<usize>,
    pub(super) container: usize,
    pub(super) nested_in_para: Option<usize>,
    pub(super) style: StyleSig,
    pub(super) has_sect_pr: bool,
    pub(super) field_ranges: Vec<Range<usize>>,
    pub(super) hyperlinks: Vec<HyperlinkSpan>,
    pub(super) images: Vec<ParaImage>,
    pub(super) has_complex_drawing: bool,
    pub(super) has_ref_or_object: bool,
    pub(super) has_revision_or_comment: bool,
}

impl ParaMeta {
    pub(super) fn image_digests(&self) -> Vec<Sha256Digest> {
        self.images.iter().map(|img| img.digest).collect()
    }

    pub(super) fn hyperlink_targets(&self) -> Vec<&HyperlinkTarget> {
        self.hyperlinks.iter().map(|h| &h.target).collect()
    }
}

#[derive(Debug, Clone)]
pub(super) struct Container {
    pub(super) insert_before: usize,
    pub(super) paragraphs: Vec<usize>,
}

#[derive(Debug)]
pub(super) struct PartInspection {
    pub(super) skeleton: Vec<SkeletonItem>,
    pub(super) containers: Vec<Container>,
    pub(super) paragraphs: Vec<ParaMeta>,
}

struct RelLookup {
    by_id: HashMap<String, Relationship>,
}

impl RelLookup {
    fn load(package: &mut Package<'_>, part_path: &str) -> EditResult<Self> {
        let rels = package
            .relationships(&rels_part_for(part_path))?
            .unwrap_or_default();
        let mut by_id = HashMap::with_capacity(rels.len());
        for rel in rels {
            by_id.insert(rel.id.to_string(), rel);
        }
        Ok(Self { by_id })
    }

    fn external_or_resolved(&self, part_path: &str, id: &str) -> Option<String> {
        let rel = self.by_id.get(id)?;
        if rel.external {
            Some(rel.target.to_string())
        } else {
            resolve_target(part_path, &rel.target).or_else(|| Some(rel.target.to_string()))
        }
    }

    fn internal_path(&self, part_path: &str, id: &str) -> Option<String> {
        let rel = self.by_id.get(id)?;
        (!rel.external)
            .then(|| resolve_target(part_path, &rel.target))
            .flatten()
    }
}

pub(super) fn inspect_part(
    package: &mut Package<'_>,
    part_idx: usize,
) -> EditResult<PartInspection> {
    let (path, kind, bytes, tree) = {
        let part = package
            .parts
            .get(part_idx)
            .ok_or_else(|| DocxEditError::verify_box(None, "missing indexed part"))?;
        (
            part.path.clone(),
            part.kind,
            part.bytes.clone(),
            part.tree.clone(),
        )
    };
    let rels = RelLookup::load(package, &path)?;
    let source = std::str::from_utf8(&bytes)
        .map_err(|error| DocxEditError::malformed(&path, error.valid_up_to(), "not UTF-8"))?;

    let mut para_index_by_start: HashMap<usize, usize> = HashMap::new();
    let mut node_to_para: HashMap<usize, usize> = HashMap::new();
    let mut para_nodes = Vec::new();
    for (node_idx, node) in tree.nodes.iter().enumerate() {
        if node.kind == NodeKind::Paragraph {
            let p_idx = para_nodes.len();
            para_index_by_start.insert(node.range.start, p_idx);
            node_to_para.insert(node_idx, p_idx);
            para_nodes.push((node_idx, node));
        }
    }

    let mut media_digests: HashMap<String, Sha256Digest> = HashMap::new();
    let mut paragraphs = Vec::with_capacity(para_nodes.len());
    for (p_idx, (_, node)) in para_nodes.iter().enumerate() {
        let nested_in_para = node
            .enclosing_node
            .and_then(|enc| node_to_para.get(&enc).copied());
        let meta = scan_paragraph(
            source,
            &path,
            p_idx,
            node.range.clone(),
            node.content.clone(),
            nested_in_para,
            &rels,
            package,
            &mut media_digests,
        )?;
        paragraphs.push(meta);
    }

    let (skeleton, containers) =
        build_containers(source, &path, kind, &para_index_by_start, &mut paragraphs)?;

    Ok(PartInspection {
        skeleton,
        containers,
        paragraphs,
    })
}

struct RunScan {
    depth: usize,
    start: usize,
    has_drawing: bool,
    blip: Option<(Range<usize>, String)>,
    has_text: bool,
}

struct ParaScanState {
    depth: usize,
    ppr_depth: Option<usize>,
    numpr_depth: Option<usize>,
    nested_p_depth: Option<usize>,
    style: StyleSig,
    has_sect_pr: bool,
    fields: Vec<Range<usize>>,
    fld_simple_stack: Vec<(usize, usize)>,
    fld_char_starts: Vec<usize>,
    hyperlinks: Vec<HyperlinkSpan>,
    open_hyperlinks: Vec<(usize, usize, HyperlinkTarget)>,
    current_run: Option<RunScan>,
    images: Vec<ParaImage>,
    has_complex_drawing: bool,
    has_ref_or_object: bool,
    has_revision_or_comment: bool,
}

impl ParaScanState {
    fn new() -> Self {
        Self {
            depth: 0,
            ppr_depth: None,
            numpr_depth: None,
            nested_p_depth: None,
            style: StyleSig {
                style: None,
                num_id: None,
                ilvl: None,
            },
            has_sect_pr: false,
            fields: Vec::new(),
            fld_simple_stack: Vec::new(),
            fld_char_starts: Vec::new(),
            hyperlinks: Vec::new(),
            open_hyperlinks: Vec::new(),
            current_run: None,
            images: Vec::new(),
            has_complex_drawing: false,
            has_ref_or_object: false,
            has_revision_or_comment: false,
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "token handler takes parsed XML slice metadata and part relationship index"
    )]
    fn on_start_or_empty(
        &mut self,
        part_path: &str,
        rels: &RelLookup,
        body: &str,
        body_start: usize,
        start: usize,
        end: usize,
        is_start: bool,
    ) {
        let (qname, _) = xml_scan::split_name(body);
        let loc = local(qname);
        let this_depth = self.depth;
        if is_start {
            self.depth += 1;
        }
        if self.nested_p_depth.is_some() {
            return;
        }
        if loc == "p" {
            if is_start {
                self.nested_p_depth = Some(this_depth);
            }
            return;
        }
        if matches!(
            loc,
            "ins" | "del" | "moveFrom" | "moveTo" | "commentRangeStart" | "commentRangeEnd"
        ) {
            self.has_revision_or_comment = true;
        }
        if matches!(
            loc,
            "footnoteReference"
                | "endnoteReference"
                | "commentReference"
                | "object"
                | "pict"
                | "sdt"
                | "smartTag"
                | "customXml"
        ) {
            self.has_ref_or_object = true;
        }
        if this_depth == 0 && loc == "pPr" && is_start {
            self.ppr_depth = Some(this_depth);
        } else if self.ppr_depth.is_some() {
            match loc {
                "pStyle" => {
                    if let Some((val, _)) = find_attr(body, body_start, qname.len(), "val") {
                        self.style.style = Some(val.to_owned());
                    }
                }
                "numPr" if is_start => self.numpr_depth = Some(this_depth),
                "numId" if self.numpr_depth.is_some() => {
                    if let Some((val, _)) = find_attr(body, body_start, qname.len(), "val") {
                        self.style.num_id = Some(val.to_owned());
                    }
                }
                "ilvl" if self.numpr_depth.is_some() => {
                    if let Some((val, _)) = find_attr(body, body_start, qname.len(), "val") {
                        self.style.ilvl = Some(val.to_owned());
                    }
                }
                "sectPr" => self.has_sect_pr = true,
                _ => {}
            }
        }
        match loc {
            "fldSimple" => {
                if is_start {
                    self.fld_simple_stack.push((this_depth, start));
                } else {
                    self.fields.push(start..end);
                }
            }
            "hyperlink" => {
                let rid = find_attr(body, body_start, qname.len(), "id").map(|(v, _)| v);
                let anchor =
                    find_attr(body, body_start, qname.len(), "anchor").map(|(v, _)| v.to_owned());
                let target = HyperlinkTarget {
                    target: rid.and_then(|id| rels.external_or_resolved(part_path, id)),
                    anchor,
                };
                if is_start {
                    self.open_hyperlinks.push((this_depth, start, target));
                } else {
                    self.hyperlinks.push(HyperlinkSpan {
                        range: start..end,
                        target,
                    });
                }
            }
            "r" if self.current_run.is_none() && is_start => {
                self.current_run = Some(RunScan {
                    depth: this_depth,
                    start,
                    has_drawing: false,
                    blip: None,
                    has_text: false,
                });
            }
            "fldChar" => {
                if let Some((val, _)) = find_attr(body, body_start, qname.len(), "fldCharType") {
                    let run_start = self.current_run.as_ref().map_or(start, |r| r.start);
                    match val {
                        "begin" => self.fld_char_starts.push(run_start),
                        "end" => {
                            if let Some(fld_start) = self.fld_char_starts.pop() {
                                self.fields.push(fld_start..end);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "drawing" => {
                if let Some(run) = &mut self.current_run {
                    run.has_drawing = true;
                } else {
                    self.has_complex_drawing = true;
                }
            }
            "t" | "delText" | "instrText" => {
                if let Some(run) = &mut self.current_run {
                    run.has_text = true;
                }
            }
            "blip" => {
                if let Some(run) = &mut self.current_run
                    && run.has_drawing
                    && let Some((embed, embed_range)) =
                        find_attr(body, body_start, qname.len(), "embed")
                {
                    if run.blip.is_some() {
                        self.has_complex_drawing = true;
                    } else {
                        run.blip = Some((embed_range, embed.to_owned()));
                    }
                }
            }
            _ => {}
        }
    }

    fn on_end(
        &mut self,
        part_path: &str,
        end: usize,
        rels: &RelLookup,
        package: &mut Package<'_>,
        media_digests: &mut HashMap<String, Sha256Digest>,
    ) -> EditResult<()> {
        self.depth = self.depth.saturating_sub(1);
        if self.nested_p_depth == Some(self.depth) {
            self.nested_p_depth = None;
            return Ok(());
        }
        if self.nested_p_depth.is_some() {
            return Ok(());
        }
        if self.ppr_depth == Some(self.depth) {
            self.ppr_depth = None;
        }
        if self.numpr_depth == Some(self.depth) {
            self.numpr_depth = None;
        }
        if self
            .fld_simple_stack
            .last()
            .is_some_and(|(d, _)| *d == self.depth)
            && let Some((_, f_start)) = self.fld_simple_stack.pop()
        {
            self.fields.push(f_start..end);
        }
        if self
            .open_hyperlinks
            .last()
            .is_some_and(|(d, _, _)| *d == self.depth)
            && let Some((_, h_start, target)) = self.open_hyperlinks.pop()
        {
            self.hyperlinks.push(HyperlinkSpan {
                range: h_start..end,
                target,
            });
        }
        if self
            .current_run
            .as_ref()
            .is_some_and(|r| r.depth == self.depth)
            && let Some(RunScan {
                start: r_start,
                has_drawing,
                blip,
                has_text,
                ..
            }) = self.current_run.take()
        {
            if has_drawing {
                match (has_text, blip) {
                    (false, Some((embed_value_range, rel_id))) => {
                        if let Some(target_path) = rels.internal_path(part_path, &rel_id) {
                            let digest = if let Some(&cached) = media_digests.get(&target_path) {
                                cached
                            } else if let Some(img_bytes) = package.read_entry(&target_path)? {
                                let d = Sha256Digest::of(&img_bytes);
                                media_digests.insert(target_path.clone(), d);
                                d
                            } else {
                                self.has_complex_drawing = true;
                                return Ok(());
                            };
                            self.images.push(ParaImage {
                                run_range: r_start..end,
                                embed_value_range,
                                target_path,
                                digest,
                            });
                        } else {
                            self.has_complex_drawing = true;
                        }
                    }
                    _ => self.has_complex_drawing = true,
                }
            }
            if let Some(last_field) = self.fields.last_mut()
                && last_field.end > r_start
                && last_field.end < end
            {
                last_field.end = end;
            }
        }
        Ok(())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "single-pass paragraph scanner passes read-only context and mutable caches"
)]
fn scan_paragraph(
    source: &str,
    part_path: &str,
    index: usize,
    range: Range<usize>,
    content: Range<usize>,
    nested_in_para: Option<usize>,
    rels: &RelLookup,
    package: &mut Package<'_>,
    media_digests: &mut HashMap<String, Sha256Digest>,
) -> EditResult<ParaMeta> {
    let slice = source.get(content.clone()).unwrap_or_default();
    let base = content.start;
    let mut scanner = Scanner::new(slice.as_bytes());
    let mut state = ParaScanState::new();
    loop {
        let start = base + scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
        let end = base + scanner.position();
        let body = slice.get(token.body.clone()).unwrap_or_default();
        let body_start = base + token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => state.on_start_or_empty(
                part_path,
                rels,
                body,
                body_start,
                start,
                end,
                token.kind == Kind::Start,
            ),
            Kind::End => state.on_end(part_path, end, rels, package, media_digests)?,
            _ => {}
        }
    }
    for f_start in state.fld_char_starts {
        state.fields.push(f_start..content.end);
    }
    Ok(ParaMeta {
        index,
        range,
        content,
        container: 0,
        nested_in_para,
        style: state.style,
        has_sect_pr: state.has_sect_pr,
        field_ranges: state.fields,
        hyperlinks: state.hyperlinks,
        images: state.images,
        has_complex_drawing: state.has_complex_drawing,
        has_ref_or_object: state.has_ref_or_object,
        has_revision_or_comment: state.has_revision_or_comment,
    })
}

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

    #[allow(
        clippy::too_many_arguments,
        reason = "token handler takes XML slice metadata and paragraph lookup tables"
    )]
    fn on_start_or_empty(
        &mut self,
        source: &str,
        body: &str,
        body_start: usize,
        start: usize,
        end: usize,
        is_start: bool,
        para_index_by_start: &HashMap<usize, usize>,
        paragraphs: &mut [ParaMeta],
    ) {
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
                .map(|(v, _)| v.to_owned())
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
            if let Some(&p_idx) = para_index_by_start.get(&start) {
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
                let shape = rows
                    .into_iter()
                    .map(|row| row.into_iter().map(|_| 1usize).collect())
                    .collect();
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

fn build_containers(
    source: &str,
    part_path: &str,
    kind: PartKind,
    para_index_by_start: &HashMap<usize, usize>,
    paragraphs: &mut [ParaMeta],
) -> EditResult<(Vec<SkeletonItem>, Vec<Container>)> {
    let mut builder = ContainerBuilder::new(kind);
    let mut scanner = Scanner::new(source.as_bytes());
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
        let end = scanner.position();
        let body = source.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => builder.on_start_or_empty(
                source,
                body,
                body_start,
                start,
                end,
                token.kind == Kind::Start,
                para_index_by_start,
                paragraphs,
            ),
            Kind::End => builder.on_end(source, start, end),
            _ => {}
        }
    }
    Ok((builder.skeleton, builder.containers))
}

pub(super) fn find_attr<'s>(
    body: &'s str,
    body_start: usize,
    name_len: usize,
    wanted_local: &str,
) -> Option<(&'s str, Range<usize>)> {
    let mut attributes = Attributes::new(body, name_len);
    while let Ok(Some(attribute)) = attributes.read() {
        if local(attribute.name) == wanted_local {
            let after_name = attribute.at + attribute.name.len();
            let quote = body.get(after_name..)?.find(['"', '\''])?;
            let val_start = body_start + after_name + quote + 1;
            return Some((
                attribute.value,
                val_start..val_start + attribute.value.len(),
            ));
        }
    }
    None
}

pub(super) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}
