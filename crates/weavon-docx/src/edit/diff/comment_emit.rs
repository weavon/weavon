use std::ops::Range;

use super::super::error::EditResult;
use super::super::insert::push_text_elem;
use super::super::output::push_parts;
use super::super::scan::WordPrefix;
use super::DiffCtx;
use super::comment_inline::{
    InlineNode, KIND_EMBEDDED, KIND_START, Marker, MatchedItem, NodeSeq, SeqPlan, build_seq_plan,
    parse_node_seq, push_interior_cuts, sort_dedup_usize,
};
use super::comment_story::StoryCommentPlan;
use super::inspect::{NsPair, RelLookup, has_str};
use super::render::{remap_comment_ids_with_map, rewrite_inline_rels};
use super::rich::{wrap_inline_xml_tracked, wrap_inline_xml_tracked_with_ns};

pub(super) struct CommentDiffCtx<'a> {
    pub(super) part_path: &'a str,
    pub(super) old_inner: &'a str,
    pub(super) new_inner: &'a str,
    pub(super) old_rels: &'a RelLookup,
    pub(super) new_rels: &'a RelLookup,
    pub(super) word: &'a WordPrefix,
    pub(super) new_bindings: &'a [(&'a str, &'a str)],
    pub(super) old_bindings: &'a [(&'a str, &'a str)],
}

#[inline(never)]
pub(super) fn diff_comment_bearing_inline(
    diff: &mut DiffCtx<'_, '_, '_>,
    ctx: &CommentDiffCtx<'_>,
    story: &mut StoryCommentPlan,
) -> EditResult<String> {
    let mut old = parse_node_seq(ctx.part_path, ctx.old_inner, ctx.old_rels, diff.old_pkg)?;
    let mut new = parse_node_seq(ctx.part_path, ctx.new_inner, ctx.new_rels, diff.new_pkg)?;
    let mut plan = build_seq_plan(&mut old, &mut new, diff.options.word_level);
    let preserved = compute_preserved(&mut plan, &old, &new, &story.unpreserved);

    let mut emit = CommentEmit {
        ctx,
        diff,
        mapped_new_ids: &mut story.mapped_new_ids,
        out: String::with_capacity(ctx.old_inner.len().max(ctx.new_inner.len()) + 128),
    };
    emit_seq(&old, &new, &plan, &preserved, &mut emit)?;
    Ok(emit.out)
}

struct CommentEmit<'a, 'b, 'o, 'n> {
    ctx: &'a CommentDiffCtx<'a>,
    diff: &'a mut DiffCtx<'b, 'o, 'n>,
    mapped_new_ids: &'a mut Vec<(String, String)>,
    out: String,
}

impl CommentEmit<'_, '_, '_, '_> {
    #[inline(never)]
    fn deleted(&mut self, xml: &str) -> EditResult<()> {
        if xml.is_empty() {
            return Ok(());
        }
        self.out.push_str(&wrap_inline_xml_tracked(
            self.ctx.part_path,
            xml,
            "del",
            self.ctx.word,
            &self.diff.options.attribution,
            self.diff.ids,
        )?);
        Ok(())
    }

    #[inline(never)]
    fn inserted(&mut self, xml: &str, has_comment: bool) -> EditResult<()> {
        if xml.is_empty() {
            return Ok(());
        }
        let mut rewritten = rewrite_inline_rels(
            self.ctx.part_path,
            xml,
            self.diff.old_pkg,
            self.diff.new_pkg,
            self.ctx.new_rels,
            self.diff.media,
        )?;
        if has_comment {
            rewritten = remap_comment_ids_with_map(
                self.ctx.part_path,
                &rewritten,
                self.diff.old_pkg,
                self.diff.comments,
                self.diff.ids,
                self.mapped_new_ids,
            )?;
        }
        self.out.push_str(&wrap_inline_xml_tracked_with_ns(
            self.ctx.part_path,
            &rewritten,
            "ins",
            self.ctx.word,
            &self.diff.options.attribution,
            self.diff.ids,
            NsPair(self.ctx.new_bindings, self.ctx.old_bindings),
        )?);
        Ok(())
    }
}

#[inline(never)]
fn push_run_text(prefix: &str, rpr_xml: &str, text: &str, out: &mut String) {
    if text.is_empty() {
        return;
    }
    push_parts(out, &["<", prefix, "r>", rpr_xml]);
    push_text_elem(prefix, "t", text, out);
    push_parts(out, &["</", prefix, "r>"]);
}

#[inline(never)]
fn push_run_leaf(prefix: &str, rpr_xml: &str, raw_xml: &str, out: &mut String) {
    push_parts(
        out,
        &["<", prefix, "r>", rpr_xml, raw_xml, "</", prefix, "r>"],
    );
}

type CoordVec = Vec<(String, u64)>;

fn pack_coord(kind: u8, coord: usize) -> u64 {
    ((coord as u64) << 4) | u64::from(kind)
}

fn coords_match_and_valid(old: &[(String, u64)], new: &[(String, u64)], id: &str) -> bool {
    let (mut oi, mut ni, mut count) = (0usize, 0usize, 0usize);
    loop {
        while oi < old.len() && old[oi].0 != id {
            oi += 1;
        }
        while ni < new.len() && new[ni].0 != id {
            ni += 1;
        }
        match (oi < old.len(), ni < new.len()) {
            (false, false) => return count > 0,
            (true, true) => {
                if old[oi].1 == 0 || old[oi].1 != new[ni].1 {
                    return false;
                }
                count += 1;
                oi += 1;
                ni += 1;
            }
            _ => return false,
        }
    }
}

#[inline(never)]
pub(super) fn compute_preserved(
    plan: &mut SeqPlan,
    old: &NodeSeq,
    new: &NodeSeq,
    forced_unpreserved: &[String],
) -> Vec<String> {
    loop {
        let mut old_coords: CoordVec = Vec::new();
        let mut new_coords: CoordVec = Vec::new();
        let mut next_coord = 0usize;
        collect_coords(
            old,
            new,
            plan,
            &mut next_coord,
            &mut old_coords,
            &mut new_coords,
        );

        let mut candidate = Vec::new();
        for (id, _) in &old_coords {
            if !has_str(forced_unpreserved, id)
                && !has_str(&candidate, id)
                && coords_match_and_valid(&old_coords, &new_coords, id)
            {
                candidate.push(id.clone());
            }
        }

        if !prune_unpreserved_opaque(plan, old, new, &candidate) {
            return candidate;
        }
    }
}

#[inline(never)]
fn record_pos_markers(
    seq: &NodeSeq,
    slot: usize,
    off: usize,
    coord: Option<usize>,
    out: &mut CoordVec,
) {
    for m in &seq.markers {
        if m.slot == slot && m.off == off {
            out.push((m.id.clone(), coord.map_or(0, |c| pack_coord(m.kind, c))));
        }
    }
}

fn record_unmatched_node(seq: &NodeSeq, idx: usize, out: &mut CoordVec) {
    for m in &seq.markers {
        if m.slot == idx && m.off > 0 {
            out.push((m.id.clone(), 0));
        }
    }
    match &seq.nodes[idx] {
        InlineNode::Container { children, .. } => {
            for m in &children.markers {
                out.push((m.id.clone(), 0));
            }
            for i in 0..children.nodes.len() {
                record_unmatched_node(children, i, out);
            }
        }
        InlineNode::Opaque {
            embedded_comment_ids,
            ..
        } => {
            for id in embedded_comment_ids {
                out.push((id.clone(), 0));
            }
        }
        InlineNode::Text { .. } | InlineNode::Leaf { .. } => {}
    }
}

fn record_gap_side_coords(
    seq: &NodeSeq,
    lo: usize,
    hi: usize,
    c_start: usize,
    c_end: usize,
    out: &mut CoordVec,
) {
    if lo == hi {
        for m in &seq.markers {
            if m.slot == lo && m.off == 0 {
                let c = if is_closing_at(&seq.markers, m) {
                    c_start
                } else {
                    c_end
                };
                out.push((m.id.clone(), pack_coord(m.kind, c)));
            }
        }
    } else {
        record_pos_markers(seq, lo, 0, Some(c_start), out);
        for i in lo..hi {
            record_unmatched_node(seq, i, out);
            if i + 1 < hi {
                record_pos_markers(seq, i + 1, 0, None, out);
            }
        }
        record_pos_markers(seq, hi, 0, Some(c_end), out);
    }
}

fn record_exact_text_coords(seq: &NodeSeq, idx: usize, base: usize, out: &mut CoordVec) {
    for m in &seq.markers {
        if m.slot == idx && m.off > 0 {
            out.push((m.id.clone(), pack_coord(m.kind, base + m.off)));
        }
    }
}

#[inline(never)]
fn collect_coords(
    old: &NodeSeq,
    new: &NodeSeq,
    plan: &SeqPlan,
    next_coord: &mut usize,
    old_out: &mut CoordVec,
    new_out: &mut CoordVec,
) {
    let (mut o_pos, mut n_pos) = (0usize, 0usize);
    for g in 0..=plan.matches.len() {
        let (o_hi, n_hi) = if g < plan.matches.len() {
            plan.matches[g].indices()
        } else {
            (old.nodes.len(), new.nodes.len())
        };
        if o_pos == o_hi && n_pos == n_hi {
            let c = *next_coord;
            *next_coord += 1;
            record_pos_markers(old, o_pos, 0, Some(c), old_out);
            record_pos_markers(new, n_pos, 0, Some(c), new_out);
        } else {
            let c_start = *next_coord;
            let c_end = c_start + 1;
            *next_coord += 2;
            record_gap_side_coords(old, o_pos, o_hi, c_start, c_end, old_out);
            record_gap_side_coords(new, n_pos, n_hi, c_start, c_end, new_out);
        }
        if g == plan.matches.len() {
            break;
        }
        match &plan.matches[g] {
            MatchedItem::Exact { old_idx, new_idx } => {
                match (&old.nodes[*old_idx], &new.nodes[*new_idx]) {
                    (InlineNode::Text { text, .. }, InlineNode::Text { .. }) => {
                        let base = *next_coord;
                        *next_coord += text.len() + 1;
                        record_exact_text_coords(old, *old_idx, base, old_out);
                        record_exact_text_coords(new, *new_idx, base, new_out);
                    }
                    (
                        InlineNode::Opaque {
                            embedded_comment_ids: o_ids,
                            ..
                        },
                        InlineNode::Opaque {
                            embedded_comment_ids: n_ids,
                            ..
                        },
                    ) => {
                        let c = *next_coord;
                        *next_coord += 1;
                        let packed = pack_coord(KIND_EMBEDDED, c);
                        for id in o_ids {
                            old_out.push((id.clone(), packed));
                        }
                        for id in n_ids {
                            new_out.push((id.clone(), packed));
                        }
                    }
                    _ => *next_coord += 1,
                }
            }
            MatchedItem::Container {
                old_idx,
                new_idx,
                child,
            } => {
                *next_coord += 1;
                if let (
                    InlineNode::Container { children: ac, .. },
                    InlineNode::Container { children: bc, .. },
                ) = (&old.nodes[*old_idx], &new.nodes[*new_idx])
                {
                    collect_coords(ac, bc, child, next_coord, old_out, new_out);
                }
                *next_coord += 1;
            }
        }
        o_pos = o_hi + 1;
        n_pos = n_hi + 1;
    }
}

fn prune_unpreserved_opaque(
    plan: &mut SeqPlan,
    old: &NodeSeq,
    new: &NodeSeq,
    preserved: &[String],
) -> bool {
    let mut changed = false;
    let mut keep = Vec::with_capacity(plan.matches.len());
    for mut item in std::mem::take(&mut plan.matches) {
        match &mut item {
            MatchedItem::Exact { old_idx, new_idx } => {
                let ok = match (&old.nodes[*old_idx], &new.nodes[*new_idx]) {
                    (
                        InlineNode::Opaque {
                            embedded_comment_ids: o_ids,
                            ..
                        },
                        InlineNode::Opaque {
                            embedded_comment_ids: n_ids,
                            ..
                        },
                    ) => {
                        o_ids.iter().all(|id| has_str(preserved, id))
                            && n_ids.iter().all(|id| has_str(preserved, id))
                    }
                    _ => true,
                };
                if ok {
                    keep.push(item);
                } else {
                    changed = true;
                }
            }
            MatchedItem::Container {
                old_idx,
                new_idx,
                child,
            } => {
                if let (
                    InlineNode::Container { children: ac, .. },
                    InlineNode::Container { children: bc, .. },
                ) = (&old.nodes[*old_idx], &new.nodes[*new_idx])
                    && prune_unpreserved_opaque(child, ac, bc, preserved)
                {
                    changed = true;
                }
                keep.push(item);
            }
        }
    }
    plan.matches = keep;
    changed
}

#[inline(never)]
fn is_closing_at(markers: &[Marker], m: &Marker) -> bool {
    m.kind != KIND_START
        && !markers.iter().any(|other| {
            other.slot == m.slot
                && other.off == m.off
                && other.kind == KIND_START
                && other.id == m.id
        })
}

#[inline(never)]
fn take_gap_prefix(
    markers: &[Marker],
    done: &mut [bool],
    range: &Range<usize>,
    preserved: &[String],
    mut keep_out: Option<&mut String>,
    change_out: &mut String,
) {
    let empty_side = range.start == range.end;
    for (idx, m) in markers.iter().enumerate() {
        if done[idx] || m.slot != range.start || m.off != 0 {
            continue;
        }
        let closing = is_closing_at(markers, m);
        if has_str(preserved, &m.id) {
            if !empty_side || closing {
                done[idx] = true;
                if let Some(ref mut out) = keep_out {
                    out.push_str(&m.raw_xml);
                }
            }
        } else if empty_side && closing {
            done[idx] = true;
            change_out.push_str(&m.raw_xml);
        }
    }
}

struct SeqEmit<'a, 'b, 'c, 'd, 'o, 'n> {
    old: &'a NodeSeq,
    new: &'a NodeSeq,
    preserved: &'a [String],
    old_done: Vec<bool>,
    new_done: Vec<bool>,
    emit: &'b mut CommentEmit<'c, 'd, 'o, 'n>,
}

impl<'a, 'b, 'c, 'd, 'o, 'n> SeqEmit<'a, 'b, 'c, 'd, 'o, 'n> {
    fn new(
        old: &'a NodeSeq,
        new: &'a NodeSeq,
        preserved: &'a [String],
        emit: &'b mut CommentEmit<'c, 'd, 'o, 'n>,
    ) -> Self {
        Self {
            old,
            new,
            preserved,
            old_done: vec![false; old.markers.len()],
            new_done: vec![false; new.markers.len()],
            emit,
        }
    }

    #[inline(never)]
    fn boundary_markers(&mut self, o_pos: (usize, usize), n_pos: (usize, usize)) -> EditResult<()> {
        const PLAN: [(bool, bool, bool); 6] = [
            (false, false, true),
            (true, false, true),
            (false, true, true),
            (false, true, false),
            (false, false, false),
            (true, false, false),
        ];
        let mut buf = String::new();
        for &(from_new, want_pres, want_close) in &PLAN {
            let (markers, done, pos) = if from_new {
                (&self.new.markers, &mut self.new_done, n_pos)
            } else {
                (&self.old.markers, &mut self.old_done, o_pos)
            };
            let dst = if want_pres {
                &mut self.emit.out
            } else {
                buf.clear();
                &mut buf
            };
            for (idx, m) in markers.iter().enumerate() {
                if !done[idx]
                    && (m.slot, m.off) == pos
                    && has_str(self.preserved, &m.id) == want_pres
                    && is_closing_at(markers, m) == want_close
                {
                    done[idx] = true;
                    dst.push_str(&m.raw_xml);
                }
            }
            if !want_pres {
                if from_new {
                    self.emit.inserted(&buf, true)?;
                } else {
                    self.emit.deleted(&buf)?;
                }
            }
        }
        for (idx, m) in self.new.markers.iter().enumerate() {
            if !self.new_done[idx] && (m.slot, m.off) == n_pos && has_str(self.preserved, &m.id) {
                self.new_done[idx] = true;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn emit_gap(&mut self, o_range: Range<usize>, n_range: Range<usize>) -> EditResult<()> {
        let p = self.emit.ctx.word.prefix.as_str();
        let (mut del_pre, mut ins_pre, mut keep_pre) =
            (String::new(), String::new(), String::new());
        take_gap_prefix(
            &self.old.markers,
            &mut self.old_done,
            &o_range,
            self.preserved,
            Some(&mut keep_pre),
            &mut del_pre,
        );
        take_gap_prefix(
            &self.new.markers,
            &mut self.new_done,
            &n_range,
            self.preserved,
            None,
            &mut ins_pre,
        );
        self.emit.deleted(&del_pre)?;
        self.emit.inserted(&ins_pre, true)?;
        self.emit.out.push_str(&keep_pre);

        if o_range.start < o_range.end {
            let (del_buf, _) =
                collect_gap_side_xml(self.old, &o_range, self.preserved, p, &mut self.old_done);
            self.emit.deleted(&del_buf)?;
        }
        if n_range.start < n_range.end {
            let (ins_buf, has_c) =
                collect_gap_side_xml(self.new, &n_range, self.preserved, p, &mut self.new_done);
            self.emit.inserted(&ins_buf, has_c)?;
        }
        self.boundary_markers((o_range.end, 0), (n_range.end, 0))
    }

    #[inline(never)]
    fn emit_matched_text(
        &mut self,
        old_idx: usize,
        new_idx: usize,
        rpr_xml: &str,
        text: &str,
    ) -> EditResult<()> {
        let mut cuts = Vec::new();
        push_interior_cuts(self.old, old_idx, text.len(), &mut cuts);
        push_interior_cuts(self.new, new_idx, text.len(), &mut cuts);
        sort_dedup_usize(&mut cuts);

        let p = self.emit.ctx.word.prefix.as_str();
        let mut cursor = 0usize;
        for cut in cuts {
            if cut > cursor {
                push_run_text(p, rpr_xml, &text[cursor..cut], &mut self.emit.out);
                cursor = cut;
            }
            self.boundary_markers((old_idx, cut), (new_idx, cut))?;
        }
        if cursor < text.len() {
            push_run_text(p, rpr_xml, &text[cursor..], &mut self.emit.out);
        }
        Ok(())
    }
}

fn push_unmatched_node_xml(
    seq: &NodeSeq,
    idx: usize,
    word_prefix: &str,
    done: &mut [bool],
    out: &mut String,
    has_comment: &mut bool,
) {
    match &seq.nodes[idx] {
        InlineNode::Text { rpr_xml, text, .. } => {
            let mut cursor = 0usize;
            for (m_idx, m) in seq.markers.iter().enumerate() {
                if done[m_idx] || m.slot != idx || m.off == 0 {
                    continue;
                }
                push_run_text(word_prefix, rpr_xml, &text[cursor..m.off], out);
                cursor = m.off;
                done[m_idx] = true;
                out.push_str(&m.raw_xml);
                *has_comment = true;
            }
            push_run_text(word_prefix, rpr_xml, &text[cursor..], out);
        }
        InlineNode::Leaf {
            rpr_xml, raw_xml, ..
        } => push_run_leaf(word_prefix, rpr_xml, raw_xml, out),
        InlineNode::Container {
            raw_xml, children, ..
        } => {
            out.push_str(raw_xml);
            let mut ids = Vec::new();
            children.collect_all_ids(&mut ids);
            *has_comment |= !ids.is_empty();
        }
        InlineNode::Opaque {
            raw_xml,
            embedded_comment_ids,
            ..
        } => {
            out.push_str(raw_xml);
            *has_comment |= !embedded_comment_ids.is_empty();
        }
    }
}

#[inline(never)]
fn collect_gap_side_xml(
    seq: &NodeSeq,
    range: &Range<usize>,
    preserved: &[String],
    word_prefix: &str,
    done: &mut [bool],
) -> (String, bool) {
    let mut buf = String::new();
    let mut has_comment = false;
    for (idx, m) in seq.markers.iter().enumerate() {
        if !done[idx] && m.slot == range.start && m.off == 0 && !has_str(preserved, &m.id) {
            done[idx] = true;
            buf.push_str(&m.raw_xml);
            has_comment = true;
        }
    }
    for i in range.clone() {
        push_unmatched_node_xml(seq, i, word_prefix, done, &mut buf, &mut has_comment);
        let next_slot = i + 1;
        for (idx, m) in seq.markers.iter().enumerate() {
            if done[idx] || m.slot != next_slot || m.off != 0 {
                continue;
            }
            if next_slot < range.end
                || (!has_str(preserved, &m.id) && is_closing_at(&seq.markers, m))
            {
                done[idx] = true;
                buf.push_str(&m.raw_xml);
                has_comment = true;
            }
        }
    }
    (buf, has_comment)
}

#[inline(never)]
fn emit_seq(
    old: &NodeSeq,
    new: &NodeSeq,
    plan: &SeqPlan,
    preserved: &[String],
    emit: &mut CommentEmit<'_, '_, '_, '_>,
) -> EditResult<()> {
    let mut se = SeqEmit::new(old, new, preserved, emit);
    let (mut o_pos, mut n_pos) = (0usize, 0usize);

    for g in 0..=plan.matches.len() {
        let (o_hi, n_hi) = if g < plan.matches.len() {
            plan.matches[g].indices()
        } else {
            (old.nodes.len(), new.nodes.len())
        };
        if o_pos == o_hi && n_pos == n_hi {
            se.boundary_markers((o_pos, 0), (n_pos, 0))?;
        } else {
            se.emit_gap(o_pos..o_hi, n_pos..n_hi)?;
        }
        if g == plan.matches.len() {
            break;
        }
        match &plan.matches[g] {
            MatchedItem::Exact { old_idx, new_idx } => match &old.nodes[*old_idx] {
                InlineNode::Text { rpr_xml, text, .. } => {
                    se.emit_matched_text(*old_idx, *new_idx, rpr_xml, text)?;
                }
                InlineNode::Leaf {
                    rpr_xml, raw_xml, ..
                } => push_run_leaf(
                    se.emit.ctx.word.prefix.as_str(),
                    rpr_xml,
                    raw_xml,
                    &mut se.emit.out,
                ),
                InlineNode::Opaque { raw_xml, .. } => se.emit.out.push_str(raw_xml),
                InlineNode::Container { .. } => {}
            },
            MatchedItem::Container {
                old_idx,
                new_idx,
                child,
            } => {
                if let (
                    InlineNode::Container {
                        open_xml,
                        close_xml,
                        children: ac,
                        ..
                    },
                    InlineNode::Container { children: bc, .. },
                ) = (&old.nodes[*old_idx], &new.nodes[*new_idx])
                {
                    se.emit.out.push_str(open_xml);
                    emit_seq(ac, bc, child, preserved, se.emit)?;
                    se.emit.out.push_str(close_xml);
                }
            }
        }
        o_pos = o_hi + 1;
        n_pos = n_hi + 1;
    }
    Ok(())
}
