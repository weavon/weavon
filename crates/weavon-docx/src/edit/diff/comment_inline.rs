use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::EditResult;
use super::super::index::Package;
use super::super::output::concat_parts;
use super::inspect::{
    RelLookup, add_unique_str, append_canonical_tag, append_hyperlink_target, comment_id_attr,
    local, parse_hyperlink_target, read_token,
};
use super::plan::{diff_text, lcs_pairs};
use super::rich_atoms::{
    ParsedRun, canonical_fragment_digest, canonical_xml_digest, parse_run_common,
    split_leading_fld_data,
};

pub(super) const KIND_START: u8 = 1;
pub(super) const KIND_END: u8 = 2;
pub(super) const KIND_REF: u8 = 3;
pub(super) const KIND_EMBEDDED: u8 = 4;

pub(super) struct Marker {
    pub(super) slot: usize,
    pub(super) off: usize,
    pub(super) kind: u8,
    pub(super) id: String,
    pub(super) raw_xml: String,
}

pub(super) enum InlineNode {
    Text {
        rpr_xml: String,
        rpr_key: Sha256Digest,
        text: String,
    },
    Leaf {
        rpr_xml: String,
        rpr_key: Sha256Digest,
        raw_xml: String,
        key: Sha256Digest,
    },
    Container {
        open_xml: String,
        close_xml: String,
        raw_xml: String,
        header_key: Sha256Digest,
        content_key: Sha256Digest,
        children: NodeSeq,
    },
    Opaque {
        raw_xml: String,
        key: Sha256Digest,
        embedded_comment_ids: Vec<String>,
    },
}

pub(super) struct NodeSeq {
    pub(super) nodes: Vec<InlineNode>,
    pub(super) markers: Vec<Marker>,
}

impl NodeSeq {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            markers: Vec::new(),
        }
    }

    fn push_marker(&mut self, id: String, kind: u8, raw_xml: String) {
        self.markers.push(Marker {
            slot: self.nodes.len(),
            off: 0,
            kind,
            id,
            raw_xml,
        });
    }

    fn push_text(&mut self, rpr_xml: &str, rpr_key: Sha256Digest, text: &str) {
        if text.is_empty() {
            return;
        }
        let n = self.nodes.len();
        if let Some(InlineNode::Text {
            rpr_key: prev_k,
            text: prev_t,
            ..
        }) = self.nodes.last_mut()
            && *prev_k == rpr_key
        {
            let prev_len = prev_t.len();
            for m in self.markers.iter_mut().rev() {
                if m.slot == n && m.off == 0 {
                    m.slot = n - 1;
                    m.off = prev_len;
                } else {
                    break;
                }
            }
            prev_t.push_str(text);
            return;
        }
        self.nodes.push(InlineNode::Text {
            rpr_xml: rpr_xml.to_owned(),
            rpr_key,
            text: text.to_owned(),
        });
    }

    #[inline(never)]
    fn split_text_at(&mut self, slot: usize, cuts: &[usize]) {
        if cuts.is_empty() || !matches!(self.nodes.get(slot), Some(InlineNode::Text { .. })) {
            return;
        }
        let added = cuts.len();
        let tail = self.nodes.split_off(slot);
        let mut iter = tail.into_iter();
        if let Some(InlineNode::Text {
            rpr_xml,
            rpr_key,
            text,
        }) = iter.next()
        {
            self.nodes.reserve(added + 1 + iter.len());
            let mut prev = 0usize;
            for &c in cuts {
                self.nodes.push(InlineNode::Text {
                    rpr_xml: rpr_xml.clone(),
                    rpr_key,
                    text: text[prev..c].to_owned(),
                });
                prev = c;
            }
            self.nodes.push(InlineNode::Text {
                rpr_xml,
                rpr_key,
                text: text[prev..].to_owned(),
            });
            for node in iter {
                self.nodes.push(node);
            }
        }
        for m in &mut self.markers {
            if m.slot > slot {
                m.slot += added;
            } else if m.slot == slot && m.off > 0 {
                let off = m.off;
                let mut start = 0usize;
                let mut placed = false;
                for (j, &c) in cuts.iter().enumerate() {
                    if off == c {
                        m.slot = slot + j + 1;
                        m.off = 0;
                        placed = true;
                        break;
                    }
                    if off < c {
                        m.slot = slot + j;
                        m.off = off - start;
                        placed = true;
                        break;
                    }
                    start = c;
                }
                if !placed {
                    m.slot = slot + added;
                    m.off = off - start;
                }
            }
        }
    }

    fn content_digest(&self) -> Sha256Digest {
        let mut buf: Vec<u8> = Vec::new();
        for node in &self.nodes {
            match node {
                InlineNode::Text { rpr_key, text, .. } => {
                    buf.push(1);
                    buf.extend_from_slice(rpr_key.as_bytes());
                    buf.push(2);
                    buf.extend_from_slice(text.as_bytes());
                }
                InlineNode::Leaf { rpr_key, key, .. } => {
                    buf.push(3);
                    buf.extend_from_slice(rpr_key.as_bytes());
                    buf.extend_from_slice(key.as_bytes());
                }
                InlineNode::Container { content_key, .. } => {
                    buf.push(4);
                    buf.extend_from_slice(content_key.as_bytes());
                }
                InlineNode::Opaque { key, .. } => {
                    buf.push(5);
                    buf.extend_from_slice(key.as_bytes());
                }
            }
        }
        Sha256Digest::of(&buf)
    }

    pub(super) fn collect_all_ids(&self, out: &mut Vec<String>) {
        for m in &self.markers {
            add_unique_str(out, m.id.clone());
        }
        for node in &self.nodes {
            match node {
                InlineNode::Container { children, .. } => children.collect_all_ids(out),
                InlineNode::Opaque {
                    embedded_comment_ids,
                    ..
                } => {
                    for id in embedded_comment_ids {
                        add_unique_str(out, id.clone());
                    }
                }
                InlineNode::Text { .. } | InlineNode::Leaf { .. } => {}
            }
        }
    }
}

pub(super) fn push_interior_cuts(seq: &NodeSeq, slot: usize, limit: usize, cuts: &mut Vec<usize>) {
    for m in &seq.markers {
        if m.slot == slot && m.off > 0 && m.off < limit {
            cuts.push(m.off);
        }
    }
}

pub(super) enum MatchedItem {
    Exact {
        old_idx: usize,
        new_idx: usize,
    },
    Container {
        old_idx: usize,
        new_idx: usize,
        child: SeqPlan,
    },
}

impl MatchedItem {
    pub(super) fn indices(&self) -> (usize, usize) {
        match self {
            Self::Exact { old_idx, new_idx }
            | Self::Container {
                old_idx, new_idx, ..
            } => (*old_idx, *new_idx),
        }
    }
}

pub(super) struct SeqPlan {
    pub(super) matches: Vec<MatchedItem>,
}

fn node_exact_eq(a: &InlineNode, b: &InlineNode) -> bool {
    match (a, b) {
        (
            InlineNode::Text {
                rpr_key: ak,
                text: at,
                ..
            },
            InlineNode::Text {
                rpr_key: bk,
                text: bt,
                ..
            },
        ) => ak == bk && at == bt,
        (
            InlineNode::Leaf {
                rpr_key: ak,
                key: akey,
                ..
            },
            InlineNode::Leaf {
                rpr_key: bk,
                key: bkey,
                ..
            },
        ) => ak == bk && akey == bkey,
        (
            InlineNode::Container {
                content_key: ak, ..
            },
            InlineNode::Container {
                content_key: bk, ..
            },
        ) => ak == bk,
        (InlineNode::Opaque { key: ak, .. }, InlineNode::Opaque { key: bk, .. }) => ak == bk,
        _ => false,
    }
}

#[inline(never)]
pub(super) fn sort_dedup_usize(v: &mut Vec<usize>) {
    v.sort_cold();
    v.dedup();
}

fn collect_span_cuts(
    spans: &[(Range<usize>, Range<usize>)],
    len: usize,
    is_old: bool,
) -> Vec<usize> {
    let mut cuts = Vec::new();
    for (os, ns) in spans {
        let r = if is_old { os } else { ns };
        if r.start > 0 && r.start < len {
            cuts.push(r.start);
        }
        if r.end > 0 && r.end < len {
            cuts.push(r.end);
        }
    }
    sort_dedup_usize(&mut cuts);
    cuts
}

fn try_match_pair(
    old: &mut NodeSeq,
    new: &mut NodeSeq,
    oi: usize,
    ni: usize,
    exact_allowed: bool,
    word_level: bool,
) -> Option<MatchedItem> {
    match (&mut old.nodes[oi], &mut new.nodes[ni]) {
        (
            InlineNode::Container {
                header_key: ak,
                children: ac,
                ..
            },
            InlineNode::Container {
                header_key: bk,
                children: bc,
                ..
            },
        ) if exact_allowed || *ak == *bk => Some(MatchedItem::Container {
            old_idx: oi,
            new_idx: ni,
            child: build_seq_plan(ac, bc, word_level),
        }),
        _ if exact_allowed => Some(MatchedItem::Exact {
            old_idx: oi,
            new_idx: ni,
        }),
        _ => None,
    }
}

fn match_nodes(old: &NodeSeq, new: &NodeSeq) -> Vec<(usize, usize)> {
    lcs_pairs(old.nodes.len(), new.nodes.len(), &|i, j| {
        node_exact_eq(&old.nodes[i], &new.nodes[j])
    })
}

#[inline(never)]
pub(super) fn build_seq_plan(old: &mut NodeSeq, new: &mut NodeSeq, word_level: bool) -> SeqPlan {
    let mut raw_matches = match_nodes(old, new);

    let mut old_splits: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut new_splits: Vec<(usize, Vec<usize>)> = Vec::new();
    let (mut o_pos, mut n_pos) = (0usize, 0usize);
    for g in 0..=raw_matches.len() {
        let (o_hi, n_hi) = if g < raw_matches.len() {
            raw_matches[g]
        } else {
            (old.nodes.len(), new.nodes.len())
        };
        if o_hi - o_pos == 1
            && n_hi - n_pos == 1
            && let (
                InlineNode::Text {
                    rpr_key: ak,
                    text: at,
                    ..
                },
                InlineNode::Text {
                    rpr_key: bk,
                    text: bt,
                    ..
                },
            ) = (&old.nodes[o_pos], &new.nodes[n_pos])
            && ak == bk
        {
            let mut old_offs = Vec::new();
            let mut new_offs = Vec::new();
            push_interior_cuts(old, o_pos, usize::MAX, &mut old_offs);
            push_interior_cuts(new, n_pos, usize::MAX, &mut new_offs);
            let spans = partial_text_spans(at, bt, &old_offs, &new_offs, word_level);
            if !spans.is_empty() {
                let oc = collect_span_cuts(&spans, at.len(), true);
                let nc = collect_span_cuts(&spans, bt.len(), false);
                if !oc.is_empty() {
                    old_splits.push((o_pos, oc));
                }
                if !nc.is_empty() {
                    new_splits.push((n_pos, nc));
                }
            }
        }
        if g < raw_matches.len() {
            o_pos = raw_matches[g].0 + 1;
            n_pos = raw_matches[g].1 + 1;
        }
    }

    if !old_splits.is_empty() || !new_splits.is_empty() {
        for (slot, cuts) in old_splits.into_iter().rev() {
            old.split_text_at(slot, &cuts);
        }
        for (slot, cuts) in new_splits.into_iter().rev() {
            new.split_text_at(slot, &cuts);
        }
        raw_matches = match_nodes(old, new);
    }

    let mut matches = Vec::with_capacity(raw_matches.len() + 2);
    let (mut o_pos, mut n_pos) = (0usize, 0usize);
    for g in 0..=raw_matches.len() {
        let (o_hi, n_hi) = if g < raw_matches.len() {
            raw_matches[g]
        } else {
            (old.nodes.len(), new.nodes.len())
        };
        if o_hi - o_pos == 1
            && n_hi - n_pos == 1
            && let Some(item) = try_match_pair(old, new, o_pos, n_pos, false, word_level)
        {
            matches.push(item);
        }
        if g < raw_matches.len() {
            let (oi, ni) = raw_matches[g];
            if let Some(item) = try_match_pair(old, new, oi, ni, true, word_level) {
                matches.push(item);
            }
            o_pos = oi + 1;
            n_pos = ni + 1;
        }
    }
    SeqPlan { matches }
}

fn common_edge_len(a: &str, b: &str, from_start: bool) -> usize {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let limit = ab.len().min(bb.len());
    let mut n = 0usize;
    if from_start {
        while n < limit && ab[n] == bb[n] {
            n += 1;
        }
        while n > 0 && !a.is_char_boundary(n) {
            n -= 1;
        }
    } else {
        while n < limit && ab[ab.len() - 1 - n] == bb[bb.len() - 1 - n] {
            n += 1;
        }
        while n > 0 && !a.is_char_boundary(a.len() - n) {
            n -= 1;
        }
    }
    n
}

fn max_marker_edge(markers: &[usize], edge: usize, limit: usize, from_start: bool) -> usize {
    let mut best = 0usize;
    for &m in markers {
        let d = if from_start {
            m.checked_sub(edge)
        } else {
            edge.checked_sub(m)
        };
        if let Some(d) = d
            && d > 0
            && d <= limit
        {
            best = best.max(d);
        }
    }
    best
}

fn edge_marker_len(
    a: &str,
    b: &str,
    om: &[usize],
    nm: &[usize],
    edges: (usize, usize),
    from_start: bool,
) -> usize {
    let limit = common_edge_len(a, b, from_start);
    max_marker_edge(om, edges.0, limit, from_start)
        .max(max_marker_edge(nm, edges.1, limit, from_start))
}

#[inline(never)]
fn partial_text_spans(
    old_text: &str,
    new_text: &str,
    old_markers: &[usize],
    new_markers: &[usize],
    word_level: bool,
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut spans: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut push_span = |or: Range<usize>, nr: Range<usize>| {
        if or.is_empty() {
            return;
        }
        if let Some(last) = spans.last_mut()
            && last.0.end == or.start
            && last.1.end == nr.start
        {
            last.0.end = or.end;
            last.1.end = nr.end;
        } else {
            spans.push((or, nr));
        }
    };

    let (mut oc, mut nc) = (0usize, 0usize);
    for (o_cut, n_cut) in diff_text(old_text, new_text, word_level) {
        if oc < o_cut.start && o_cut.start - oc == n_cut.start - nc {
            push_span(oc..o_cut.start, nc..n_cut.start);
        }
        if !old_markers.is_empty() || !new_markers.is_empty() {
            let (oa, nb) = (&old_text[o_cut.clone()], &new_text[n_cut.clone()]);
            let p = edge_marker_len(
                oa,
                nb,
                old_markers,
                new_markers,
                (o_cut.start, n_cut.start),
                true,
            );
            if p > 0 {
                push_span(o_cut.start..o_cut.start + p, n_cut.start..n_cut.start + p);
            }
            let s = edge_marker_len(
                &oa[p..],
                &nb[p..],
                old_markers,
                new_markers,
                (o_cut.end, n_cut.end),
                false,
            );
            if s > 0 {
                push_span(o_cut.end - s..o_cut.end, n_cut.end - s..n_cut.end);
            }
        }
        oc = o_cut.end;
        nc = n_cut.end;
    }
    if oc < old_text.len() && old_text.len() - oc == new_text.len() - nc {
        push_span(oc..old_text.len(), nc..new_text.len());
    }
    spans
}

#[inline(never)]
pub(super) fn parse_node_seq(
    part_path: &str,
    inner_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<NodeSeq> {
    let mut seq = NodeSeq::new();
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";
    let mut elem_start_id: Option<String> = None;
    let mut elem_ids: Vec<String> = Vec::new();

    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, part_path)?;
        let end = scanner.position();
        let body = inner_xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                let cid = matches!(
                    loc,
                    "commentRangeStart" | "commentRangeEnd" | "commentReference"
                )
                .then(|| comment_id_attr(body, body_start, qname.len()))
                .flatten();

                if depth == 0 {
                    if !is_start {
                        let raw = &inner_xml[start..end];
                        if let Some(kind) = comment_boundary_kind(loc)
                            && let Some(id) = cid
                        {
                            seq.push_marker(id, kind, raw.to_owned());
                        } else if loc != "r" {
                            let mut ids = Vec::new();
                            if let Some(id) = cid {
                                ids.push(id);
                            }
                            push_opaque_node(&mut seq, part_path, loc, raw, ids, rels, pkg)?;
                        }
                    } else {
                        elem_start = start;
                        elem_open_end = end;
                        elem_local = loc;
                        elem_start_id = cid;
                        elem_ids.clear();
                    }
                } else if let Some(id) = cid {
                    elem_ids.push(id);
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let full = &inner_xml[elem_start..end];
                    let open = &inner_xml[elem_start..elem_open_end];
                    let inner = &inner_xml[elem_open_end..start];
                    let close = &inner_xml[start..end];
                    if let Some(kind) = comment_boundary_kind(elem_local)
                        && let Some(id) = elem_start_id.take()
                    {
                        seq.push_marker(id, kind, full.to_owned());
                    } else if elem_local == "r" {
                        parse_run_into_seq(
                            part_path,
                            full,
                            std::mem::take(&mut elem_ids),
                            rels,
                            pkg,
                            &mut seq,
                        )?;
                    } else if elem_local == "hyperlink" || elem_local == "fldSimple" {
                        let (open_xml, header_key, child_xml) = if elem_local == "hyperlink" {
                            (
                                open.to_owned(),
                                hyperlink_header_digest(part_path, open, rels)?,
                                inner,
                            )
                        } else {
                            let (fld_data, rest) = split_leading_fld_data(part_path, inner)?;
                            let owd = match fld_data {
                                Some(d) => concat_parts(&[open, d]),
                                None => open.to_owned(),
                            };
                            (owd.clone(), canonical_fragment_digest(&owd), rest)
                        };
                        let children = parse_node_seq(part_path, child_xml, rels, pkg)?;
                        let mut cbuf = [0u8; 64];
                        cbuf[..32].copy_from_slice(header_key.as_bytes());
                        cbuf[32..].copy_from_slice(children.content_digest().as_bytes());
                        seq.nodes.push(InlineNode::Container {
                            open_xml,
                            close_xml: close.to_owned(),
                            raw_xml: full.to_owned(),
                            header_key,
                            content_key: Sha256Digest::of(&cbuf),
                            children,
                        });
                    } else {
                        push_opaque_node(
                            &mut seq,
                            part_path,
                            elem_local,
                            full,
                            std::mem::take(&mut elem_ids),
                            rels,
                            pkg,
                        )?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(seq)
}

fn push_opaque_node(
    seq: &mut NodeSeq,
    part_path: &str,
    loc: &str,
    raw: &str,
    embedded_comment_ids: Vec<String>,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<()> {
    let key = if matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr") {
        Sha256Digest::of(loc.as_bytes())
    } else {
        canonical_xml_digest(part_path, raw, Some((rels, pkg)))?
    };
    seq.nodes.push(InlineNode::Opaque {
        raw_xml: raw.to_owned(),
        key,
        embedded_comment_ids,
    });
    Ok(())
}

fn hyperlink_header_digest(
    part_path: &str,
    open_tag: &str,
    rels: &RelLookup,
) -> EditResult<Sha256Digest> {
    let mut scanner = Scanner::new(open_tag.as_bytes());
    let tok = read_token(&mut scanner, part_path)?;
    let body = open_tag.get(tok.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let (_, target) = parse_hyperlink_target(part_path, body, tok.body.start, qname.len(), rels);
    let mut buf = String::new();
    append_canonical_tag(
        &mut buf,
        "hyperlink",
        body,
        qname.len(),
        &["id", "paraId", "textId"],
        &["rsid"],
        false,
    );
    buf.push('\0');
    append_hyperlink_target(&mut buf, &target);
    Ok(Sha256Digest::of(buf.as_bytes()))
}

fn parse_run_into_seq(
    part_path: &str,
    run_xml: &str,
    embedded_ids: Vec<String>,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
    seq: &mut NodeSeq,
) -> EditResult<()> {
    match parse_run_common(part_path, run_xml)? {
        ParsedRun::CommentRef(id) => {
            seq.push_marker(id, KIND_REF, run_xml.to_owned());
            Ok(())
        }
        ParsedRun::Plain {
            rpr_xml,
            rpr_key,
            parts,
        } => {
            for (is_text, val) in parts {
                if is_text {
                    seq.push_text(&rpr_xml, rpr_key, &val);
                } else {
                    let key = canonical_fragment_digest(&val);
                    seq.nodes.push(InlineNode::Leaf {
                        rpr_xml: rpr_xml.clone(),
                        rpr_key,
                        raw_xml: val,
                        key,
                    });
                }
            }
            Ok(())
        }
        _ => push_opaque_node(seq, part_path, "r", run_xml, embedded_ids, rels, pkg),
    }
}

fn comment_boundary_kind(loc: &str) -> Option<u8> {
    match loc {
        "commentRangeStart" => Some(KIND_START),
        "commentRangeEnd" => Some(KIND_END),
        _ => None,
    }
}
