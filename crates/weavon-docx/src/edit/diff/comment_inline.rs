use std::collections::BTreeMap;
use std::ops::Range;

use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, Package};
use super::super::scan::WordPrefix;
use super::comments::CommentBinder;
use super::inspect::{
    RelLookup, append_hyperlink_target, append_std_tag, decode_xml_attr, find_attr, local,
    parse_hyperlink_target, push_xml_ref,
};
use super::media::MediaBinder;
use super::plan::lcs_pairs;
use super::render::{remap_comment_ids_with_map, rewrite_inline_rels};
use super::rich::{wrap_inline_xml_tracked, wrap_inline_xml_tracked_with_ns};

const KIND_CONTENT: u8 = 0;
const KIND_START: u8 = 1;
const KIND_END: u8 = 2;
const KIND_REF: u8 = 3;

struct ParsedItem {
    range: Range<usize>,
    slot: usize,
    kind: u8,
    key: Sha256Digest,
    comment_ids: Vec<String>,
}

impl ParsedItem {
    fn marker_id(&self) -> &str {
        self.comment_ids.first().map_or("", String::as_str)
    }
}

struct ParsedCommentInline {
    content: Vec<ParsedItem>,
    markers: Vec<ParsedItem>,
}

pub(super) struct CommentDiffCtx<'a> {
    pub(super) part_path: &'a str,
    pub(super) old_inner: &'a str,
    pub(super) new_inner: &'a str,
    pub(super) old_rels: &'a RelLookup,
    pub(super) new_rels: &'a RelLookup,
    pub(super) word: &'a WordPrefix,
    pub(super) attribution: &'a Attribution,
    pub(super) new_bindings: &'a [(&'a str, &'a str)],
    pub(super) old_bindings: &'a [(&'a str, &'a str)],
}

#[inline(never)]
pub(super) fn diff_comment_bearing_inline(
    ctx: &CommentDiffCtx<'_>,
    ids: &mut FreshIds,
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    media: &mut MediaBinder,
    comments: &mut CommentBinder,
) -> EditResult<String> {
    let old = parse_comment_inline(ctx.part_path, ctx.old_inner, ctx.old_rels, old_pkg)?;
    let new = parse_comment_inline(ctx.part_path, ctx.new_inner, ctx.new_rels, new_pkg)?;
    let mut matches = lcs_pairs(old.content.len(), new.content.len(), |i, j| {
        old.content[i].key == new.content[j].key
    });

    let preserved = loop {
        let candidate = find_preserved_comments(ctx, &old, &new, &matches, old_pkg, new_pkg)?;
        let before = matches.len();
        matches.retain(|&(oi, ni)| {
            all_ids_present(&old.content[oi].comment_ids, &candidate)
                && all_ids_present(&new.content[ni].comment_ids, &candidate)
        });
        if matches.len() == before {
            break candidate;
        }
    };

    let mut emit = CommentEmit {
        ctx,
        ids,
        old_pkg,
        new_pkg,
        media,
        comments,
        mapped_new_ids: BTreeMap::new(),
        out: String::with_capacity(ctx.old_inner.len().max(ctx.new_inner.len()) + 128),
    };
    let mut bufs: Vec<String> = Vec::with_capacity(8);
    for _ in 0..8 {
        bufs.push(String::new());
    }

    for g in 0..=matches.len() {
        let (o_lo, o_hi, n_lo, n_hi) =
            gap_bounds(g, old.content.len(), new.content.len(), &matches);
        for b in &mut bufs {
            b.clear();
        }
        let mut ins_has_comment = false;

        for s in o_lo..=o_hi {
            for (idx, m) in old.markers.iter().enumerate() {
                if m.slot != s {
                    continue;
                }
                let mid = m.marker_id();
                let slot_idx = if has_id(&preserved, mid) {
                    let occ = count_id_before(&old.markers[..idx], mid);
                    let ns = nth_marker(&new.markers, mid, occ).map_or(n_lo, |m| m.slot);
                    if s == o_lo && ns == n_lo { 2 } else { 5 }
                } else if o_lo < o_hi {
                    3
                } else if is_closing_marker(m, &old.markers) {
                    0
                } else {
                    6
                };
                bufs[slot_idx].push_str(&ctx.old_inner[m.range.clone()]);
            }
            if s < o_hi {
                bufs[3].push_str(&ctx.old_inner[old.content[s].range.clone()]);
            }
        }
        for s in n_lo..=n_hi {
            for m in &new.markers {
                let mid = m.marker_id();
                if m.slot != s || has_id(&preserved, mid) {
                    continue;
                }
                let slot_idx = if n_lo < n_hi {
                    ins_has_comment = true;
                    4
                } else if is_closing_marker(m, &new.markers) {
                    1
                } else {
                    7
                };
                bufs[slot_idx].push_str(&ctx.new_inner[m.range.clone()]);
            }
            if s < n_hi {
                let item = &new.content[s];
                bufs[4].push_str(&ctx.new_inner[item.range.clone()]);
                ins_has_comment |= !item.comment_ids.is_empty();
            }
        }

        for (idx, buf) in bufs.iter().enumerate() {
            match idx {
                0 | 3 | 6 => emit.deleted(buf)?,
                1 | 7 => emit.inserted(buf, true)?,
                4 => emit.inserted(buf, ins_has_comment)?,
                _ => emit.out.push_str(buf),
            }
        }

        if g < matches.len() {
            emit.out
                .push_str(&ctx.old_inner[old.content[matches[g].0].range.clone()]);
        }
    }
    Ok(emit.out)
}

fn all_ids_present(need: &[String], allowed: &[String]) -> bool {
    for id in need {
        if !has_id(allowed, id) {
            return false;
        }
    }
    true
}

fn count_id_before(markers: &[ParsedItem], id: &str) -> usize {
    let mut n = 0usize;
    for m in markers {
        if m.marker_id() == id {
            n += 1;
        }
    }
    n
}

fn nth_marker<'a>(markers: &'a [ParsedItem], id: &str, mut occ: usize) -> Option<&'a ParsedItem> {
    for m in markers {
        if m.marker_id() == id {
            if occ == 0 {
                return Some(m);
            }
            occ -= 1;
        }
    }
    None
}

struct CommentEmit<'a, 'o, 'n> {
    ctx: &'a CommentDiffCtx<'a>,
    ids: &'a mut FreshIds,
    old_pkg: &'a mut Package<'o>,
    new_pkg: &'a mut Package<'n>,
    media: &'a mut MediaBinder,
    comments: &'a mut CommentBinder,
    mapped_new_ids: BTreeMap<String, String>,
    out: String,
}

impl CommentEmit<'_, '_, '_> {
    #[inline(never)]
    fn deleted(&mut self, xml: &str) -> EditResult<()> {
        if xml.is_empty() {
            return Ok(());
        }
        self.out.push_str(&wrap_inline_xml_tracked(
            self.ctx.part_path,
            xml,
            "del",
            true,
            self.ctx.word,
            self.ctx.attribution,
            self.ids,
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
            self.old_pkg,
            self.new_pkg,
            self.ctx.new_rels,
            self.media,
        )?;
        if has_comment {
            rewritten = remap_comment_ids_with_map(
                self.ctx.part_path,
                &rewritten,
                self.old_pkg,
                self.comments,
                self.ids,
                &mut self.mapped_new_ids,
            )?;
        }
        self.out.push_str(&wrap_inline_xml_tracked_with_ns(
            self.ctx.part_path,
            &rewritten,
            "ins",
            false,
            self.ctx.word,
            self.ctx.attribution,
            self.ids,
            self.ctx.new_bindings,
            self.ctx.old_bindings,
        )?);
        Ok(())
    }
}

fn has_id(list: &[String], id: &str) -> bool {
    list.iter().any(|item| item == id)
}

fn gap_bounds(
    g: usize,
    old_len: usize,
    new_len: usize,
    matches: &[(usize, usize)],
) -> (usize, usize, usize, usize) {
    let o_lo = if g == 0 { 0 } else { matches[g - 1].0 + 1 };
    let o_hi = if g == matches.len() {
        old_len
    } else {
        matches[g].0
    };
    let n_lo = if g == 0 { 0 } else { matches[g - 1].1 + 1 };
    let n_hi = if g == matches.len() {
        new_len
    } else {
        matches[g].1
    };
    (o_lo, o_hi, n_lo, n_hi)
}

fn is_closing_marker(m: &ParsedItem, markers: &[ParsedItem]) -> bool {
    let (lo, hi) = id_slot_range(markers, m.marker_id());
    lo < hi && m.slot == hi
}

fn old_match_of(matches: &[(usize, usize)], oi: usize) -> Option<usize> {
    for &(o, n) in matches {
        if o == oi {
            return Some(n);
        }
    }
    None
}

fn slots_aligned(
    os: usize,
    ns: usize,
    old_len: usize,
    new_len: usize,
    matches: &[(usize, usize)],
) -> bool {
    for g in 0..=matches.len() {
        let (o_lo, o_hi, n_lo, n_hi) = gap_bounds(g, old_len, new_len, matches);
        if (os == o_lo && ns == n_lo) || (os == o_hi && ns == n_hi) {
            return true;
        }
    }
    false
}

fn inner_ids_matched(
    items: &[ParsedItem],
    id: &str,
    matches: &[(usize, usize)],
    is_old: bool,
) -> bool {
    for (idx, item) in items.iter().enumerate() {
        if has_id(&item.comment_ids, id) {
            let found = if is_old {
                old_match_of(matches, idx).is_some()
            } else {
                matches.iter().any(|&(_, n)| n == idx)
            };
            if !found {
                return false;
            }
        }
    }
    true
}

#[inline(never)]
fn find_preserved_comments(
    ctx: &CommentDiffCtx<'_>,
    old: &ParsedCommentInline,
    new: &ParsedCommentInline,
    matches: &[(usize, usize)],
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
) -> EditResult<Vec<String>> {
    let mut preserved: Vec<String> = Vec::new();
    for (idx, marker) in old.markers.iter().enumerate() {
        let id = marker.marker_id();
        if count_id_before(&old.markers[..idx], id) > 0 {
            continue;
        }
        let mut occ = 0usize;
        let mut markers_ok = true;
        for om in &old.markers {
            if om.marker_id() != id {
                continue;
            }
            let Some(nm) = nth_marker(&new.markers, id, occ) else {
                markers_ok = false;
                break;
            };
            if om.kind != nm.kind
                || !slots_aligned(
                    om.slot,
                    nm.slot,
                    old.content.len(),
                    new.content.len(),
                    matches,
                )
            {
                markers_ok = false;
                break;
            }
            occ += 1;
        }
        if !markers_ok
            || count_id_before(&new.markers, id) != occ
            || !inner_ids_matched(&old.content, id, matches, true)
            || !inner_ids_matched(&new.content, id, matches, false)
        {
            continue;
        }
        let (o_min, o_max) = id_slot_range(&old.markers, id);
        let (n_min, n_max) = id_slot_range(&new.markers, id);
        let mut direct_match = o_max - o_min == n_max - n_min;
        if direct_match {
            for d in 0..(o_max - o_min) {
                if old_match_of(matches, o_min + d) != Some(n_min + d) {
                    direct_match = false;
                    break;
                }
            }
        }
        if direct_match {
            preserved.push(id.to_owned());
            continue;
        }
        let old_span_digest = canonical_content_span_digest(
            ctx.part_path,
            ctx.old_inner,
            &old.content[o_min..o_max],
            ctx.old_rels,
            old_pkg,
        )?;
        let new_span_digest = canonical_content_span_digest(
            ctx.part_path,
            ctx.new_inner,
            &new.content[n_min..n_max],
            ctx.new_rels,
            new_pkg,
        )?;
        if old_span_digest == new_span_digest {
            preserved.push(id.to_owned());
        }
    }
    Ok(preserved)
}

fn id_slot_range(markers: &[ParsedItem], id: &str) -> (usize, usize) {
    let mut lo = usize::MAX;
    let mut hi = 0usize;
    for m in markers {
        if m.marker_id() == id {
            lo = lo.min(m.slot);
            hi = hi.max(m.slot);
        }
    }
    (if lo == usize::MAX { 0 } else { lo }, hi)
}

#[inline(never)]
fn canonical_content_span_digest(
    part_path: &str,
    inner_xml: &str,
    items: &[ParsedItem],
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<Sha256Digest> {
    let mut joined = String::new();
    for item in items {
        joined.push_str(&inner_xml[item.range.clone()]);
    }
    canonical_chunk_digest(part_path, &joined, rels, pkg)
}

#[inline(never)]
fn push_content_item(
    content: &mut Vec<ParsedItem>,
    part_path: &str,
    inner_xml: &str,
    range: Range<usize>,
    comment_ids: Vec<String>,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<()> {
    let key = canonical_chunk_digest(part_path, &inner_xml[range.clone()], rels, pkg)?;
    content.push(ParsedItem {
        range,
        slot: 0,
        kind: KIND_CONTENT,
        key,
        comment_ids,
    });
    Ok(())
}

fn push_marker(
    markers: &mut Vec<ParsedItem>,
    id: String,
    kind: u8,
    slot: usize,
    range: Range<usize>,
) {
    markers.push(ParsedItem {
        range,
        slot,
        kind,
        key: Sha256Digest::of(b""),
        comment_ids: vec![id],
    });
}

#[inline(never)]
fn parse_comment_inline(
    part_path: &str,
    inner_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<ParsedCommentInline> {
    let mut content = Vec::new();
    let mut markers = Vec::new();
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_local = "";
    let mut elem_start_id: Option<String> = None;
    let mut elem_ids: Vec<String> = Vec::new();
    let mut run_only_ref_id: Option<String> = None;
    let mut run_has_other_child = false;
    let mut run_rpr_depth: Option<usize> = None;

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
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
                .then(|| {
                    find_attr(body, body_start, qname.len(), "id")
                        .map(|(raw_id, _)| decode_xml_attr(raw_id).into_owned())
                })
                .flatten();

                if depth == 0 {
                    if !is_start {
                        if let Some(kind) = comment_boundary_kind(loc)
                            && let Some(id) = cid
                        {
                            push_marker(&mut markers, id, kind, content.len(), start..end);
                        } else {
                            push_content_item(
                                &mut content,
                                part_path,
                                inner_xml,
                                start..end,
                                cid.into_iter().collect(),
                                rels,
                                pkg,
                            )?;
                        }
                    } else {
                        elem_start = start;
                        elem_local = loc;
                        elem_start_id = cid;
                        elem_ids.clear();
                        run_only_ref_id = None;
                        run_has_other_child = false;
                        run_rpr_depth = None;
                    }
                } else if elem_local == "r" && depth == 1 && run_rpr_depth.is_none() {
                    if loc == "rPr" {
                        if is_start {
                            run_rpr_depth = Some(depth);
                        }
                    } else if loc == "commentReference"
                        && let Some(id) = cid
                    {
                        if run_only_ref_id.is_some() {
                            run_has_other_child = true;
                        } else {
                            run_only_ref_id = Some(id.clone());
                        }
                        elem_ids.push(id);
                    } else {
                        run_has_other_child = true;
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
                if run_rpr_depth == Some(depth) {
                    run_rpr_depth = None;
                }
                if depth == 0 {
                    let range = elem_start..end;
                    if let Some(kind) = comment_boundary_kind(elem_local)
                        && let Some(id) = elem_start_id.take()
                    {
                        push_marker(&mut markers, id, kind, content.len(), range);
                    } else if elem_local == "r"
                        && !run_has_other_child
                        && let Some(id) = run_only_ref_id.take()
                    {
                        push_marker(&mut markers, id, KIND_REF, content.len(), range);
                    } else {
                        push_content_item(
                            &mut content,
                            part_path,
                            inner_xml,
                            range,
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

    Ok(ParsedCommentInline { content, markers })
}

fn comment_boundary_kind(loc: &str) -> Option<u8> {
    match loc {
        "commentRangeStart" => Some(KIND_START),
        "commentRangeEnd" => Some(KIND_END),
        _ => None,
    }
}

#[inline(never)]
fn canonical_chunk_digest(
    part_path: &str,
    xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<Sha256Digest> {
    let mut out = String::with_capacity(xml.len());
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut depth = 0usize;
    let mut skip_depth: Option<usize> = None;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if skip_depth.is_none()
                    && matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr")
                {
                    if is_start {
                        skip_depth = Some(depth);
                    }
                } else if skip_depth.is_none() {
                    if loc == "hyperlink" {
                        let (_, target) =
                            parse_hyperlink_target(part_path, body, body_start, qname.len(), rels);
                        out.push_str("<hyperlink ");
                        append_hyperlink_target(&mut out, &target);
                        out.push('>');
                        if !is_start {
                            out.push_str("</>");
                        }
                    } else if loc == "blip" {
                        out.push_str("<blip:");
                        if let Some((embed, _)) = find_attr(body, body_start, qname.len(), "embed")
                            && let Some(target) =
                                rels.internal_path(part_path, decode_xml_attr(embed).as_ref())
                            && let Some(bytes) = pkg.read_entry(&target)?
                        {
                            out.push_str(&Sha256Digest::of(&bytes).to_string());
                        }
                        out.push('>');
                        if !is_start {
                            out.push_str("</>");
                        }
                    } else {
                        append_std_tag(&mut out, loc, body, qname.len(), is_start);
                    }
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if skip_depth == Some(depth) {
                    skip_depth = None;
                } else if skip_depth.is_none() {
                    out.push_str("</>");
                }
            }
            Kind::Text | Kind::CData if skip_depth.is_none() => {
                out.push_str(&xml_scan::normalize_text(body));
            }
            Kind::Reference if skip_depth.is_none() => push_xml_ref(&mut out, body),
            _ => {}
        }
    }
    Ok(Sha256Digest::of(out.as_bytes()))
}
