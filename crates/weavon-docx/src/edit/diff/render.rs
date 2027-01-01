use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, FreshParaIds, Package, PackagePart};
use super::super::insert::push_literal_text;
use super::super::output::{Sink, concat_parts, push_hex8, push_parts, push_u64};
use super::super::runs::{Cuts, Group, Markup, Runs};
use super::super::scan::WordPrefix;
use super::DiffCtx;
use super::comments::{CommentBinder, carry_missing_namespaces};
use super::inspect::{
    HyperlinkTarget, ParaMeta, RelLookup, apply_str_edits, decode_xml_attr, expand_empty_tag,
    find_attr, kv_get, kv_set, local, patch_err_cold, read_token, slice_utf8, splice_str,
};
use super::media::{MediaBinder, insert_before_root_close};
use super::rich::wrap_inline_xml_tracked;

#[inline(never)]
pub(super) fn push_tracked_wrap(
    out: &mut String,
    tag: &str,
    body: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<()> {
    let id = ids.take()?;
    push_parts(out, &["<", &word.prefix, tag]);
    attribution.push_attributes(word, id, out);
    push_parts(out, &[">", body, "</", &word.prefix, tag, ">"]);
    Ok(())
}

pub(super) struct VecSink<'a> {
    pub(super) source: &'a [u8],
    pub(super) bytes: Vec<u8>,
}

impl Sink for VecSink<'_> {
    fn copy(&mut self, range: Range<usize>) -> EditResult<()> {
        self.bytes
            .extend_from_slice(self.source.get(range).unwrap_or_default());
        Ok(())
    }

    fn push(&mut self, bytes: &[u8]) -> EditResult<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn check_fits(&self, _extra: usize) -> EditResult<()> {
        Ok(())
    }
}

#[inline(never)]
pub(super) fn render_deleted_paragraph(
    part: &PackagePart,
    meta: &ParaMeta,
    group: &Group<'_>,
    old_text: &str,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let word = part.tree.word_prefix(meta.range.start, "w");
    let base_xml = if !meta.has_math && !meta.has_simple_field && meta.hyperlinks.is_empty() {
        let with_text = if !old_text.is_empty() {
            let runs = Runs::read(&part.bytes, &part.path, &part.tree, group)?;
            let cut = runs.cut(0, 0..old_text.len(), "").ok_or_else(|| {
                DocxEditError::verify_box(
                    Some(&part.path),
                    crate::cold::get(crate::cold::DIFF_DEL_PARA_TEXT),
                )
            })?;
            let cuts = Cuts::from(vec![cut]);
            let mut sink = VecSink {
                source: &part.bytes,
                bytes: Vec::with_capacity(meta.range.len() + 128),
            };
            runs.write_marked(part, &cuts, Markup::Track(attribution), ids, &mut sink)?;
            String::from_utf8(sink.bytes).map_err(|_| {
                DocxEditError::verify_box(
                    Some(&part.path),
                    crate::cold::get(crate::cold::DIFF_DEL_PARA_UTF8),
                )
            })?
        } else {
            slice_utf8(&part.bytes, meta.range.clone(), &part.path)?.to_owned()
        };
        if meta.images.is_empty() {
            with_text
        } else {
            wrap_top_level_drawing_runs(&part.path, &with_text, "del", &word, attribution, ids)?
        }
    } else {
        let raw = slice_utf8(&part.bytes, meta.range.clone(), &part.path)?;
        let (open_tag, ppr_xml, inner_xml, close_tag) = split_paragraph(&part.path, raw)?;
        let marked =
            wrap_inline_xml_tracked(&part.path, inner_xml, "del", &word, attribution, ids)?;
        concat_parts(&[open_tag, ppr_xml, &marked, close_tag])
    };
    inject_para_mark_change(&part.path, &base_xml, "del", &word, attribution, ids)
}

#[inline(never)]
pub(super) fn render_inserted_paragraph(
    ctx: &mut DiffCtx<'_, '_, '_>,
    old_part_idx: usize,
    new_part_idx: usize,
    anchor_byte: usize,
    new_meta: &ParaMeta,
    mapped_comment_ids: &mut Vec<(String, String)>,
) -> EditResult<String> {
    let old_part_path = ctx.old_pkg.parts[old_part_idx].path.clone();
    let word = ctx.old_pkg.parts[old_part_idx]
        .tree
        .word_prefix(anchor_byte, "w");

    let mut rewrites: Vec<(Range<usize>, String)> = Vec::new();
    for img in &new_meta.images {
        let rid = ctx.media.bind_image(
            ctx.old_pkg,
            ctx.new_pkg,
            &old_part_path,
            &img.target_path,
            img.digest,
        )?;
        rewrites.push((img.embed_value_range.clone(), rid));
    }
    for link in &new_meta.hyperlinks {
        if let Some(ref rid_range) = link.rid_val_range
            && let Some(new_rid) =
                ctx.media
                    .bind_hyperlink(ctx.old_pkg, &old_part_path, &link.target)?
        {
            rewrites.push((rid_range.clone(), new_rid));
        }
    }
    if let Some(ref num_id) = new_meta.style.num_id {
        let bound_num = ctx.numbering.bind_num(num_id, &old_part_path)?;
        if bound_num != *num_id
            && let Some(ref num_range) = new_meta.style.num_id_val_range
        {
            rewrites.push((num_range.clone(), bound_num));
        }
    }
    rewrites.sort_cold_by_key(|(r, _)| r.start);

    let new_part = &ctx.new_pkg.parts[new_part_idx];
    let raw_str = slice_utf8(&new_part.bytes, new_meta.range.clone(), &old_part_path)?;
    let base_offset = new_meta.range.start;
    let mut rel_edits = Vec::with_capacity(rewrites.len());
    for (range, replacement) in rewrites {
        if range.start >= base_offset && range.end <= new_meta.range.end {
            rel_edits.push((
                range.start - base_offset..range.end - base_offset,
                replacement,
            ));
        }
    }
    let mut para_xml = apply_str_edits(raw_str, rel_edits);

    if new_meta.has_comment_range {
        para_xml = remap_comment_ids_with_map(
            &old_part_path,
            &para_xml,
            ctx.old_pkg,
            ctx.comments,
            ctx.ids,
            mapped_comment_ids,
        )?;
    }

    let para_xml = refresh_para_id(&old_part_path, &para_xml, ctx.para_ids)?;
    let new_bindings = ctx.new_pkg.parts[new_part_idx]
        .tree
        .bindings(new_meta.range.start);
    let old_bindings = ctx.old_pkg.parts[old_part_idx].tree.bindings(anchor_byte);
    let para_xml =
        carry_missing_namespaces(&old_part_path, &para_xml, &new_bindings, &old_bindings)?;

    let (open_tag, ppr_xml, inner_xml, close_tag) = split_paragraph(&old_part_path, &para_xml)?;
    let marked_inner = wrap_inline_xml_tracked(
        &old_part_path,
        inner_xml,
        "ins",
        &word,
        &ctx.options.attribution,
        ctx.ids,
    )?;
    let wrapped = concat_parts(&[open_tag, ppr_xml, &marked_inner, close_tag]);
    inject_para_mark_change(
        &old_part_path,
        &wrapped,
        "ins",
        &word,
        &ctx.options.attribution,
        ctx.ids,
    )
}

pub(super) fn render_ppr_only_change(
    ctx: &mut DiffCtx<'_, '_, '_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
) -> EditResult<String> {
    let old_part = &ctx.old_pkg.parts[old_part_idx];
    let old_path = old_part.path.clone();
    let old_raw = slice_utf8(&old_part.bytes, old_meta.range.clone(), &old_path)?.to_owned();
    let word = old_part.tree.word_prefix(old_meta.range.start, "w");
    let (open_tag, old_ppr_xml, inner_xml, close_tag) = split_paragraph(&old_path, &old_raw)?;
    let new_ppr = build_ppr_with_change(
        ctx,
        old_part_idx,
        new_part_idx,
        old_meta,
        new_meta,
        old_ppr_xml,
        &word,
    )?;
    Ok(concat_parts(&[open_tag, &new_ppr, inner_xml, close_tag]))
}

#[inline(never)]
pub(super) fn build_ppr_with_change(
    ctx: &mut DiffCtx<'_, '_, '_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    old_ppr_xml: &str,
    word: &WordPrefix,
) -> EditResult<String> {
    let old_part = &ctx.old_pkg.parts[old_part_idx];
    let new_part = &ctx.new_pkg.parts[new_part_idx];
    if old_meta.has_sect_pr
        || new_meta.has_sect_pr
        || old_meta.has_ppr_change
        || new_meta.has_ppr_change
    {
        return Err(patch_err_cold(
            &old_part.path,
            crate::cold::DIFF_SECT_OR_PPR_CHANGE,
        ));
    }
    let mut new_ppr_raw = match &new_meta.ppr_range {
        Some(range) => slice_utf8(&new_part.bytes, range.clone(), &old_part.path)?.to_owned(),
        None => concat_parts(&["<", &word.prefix, "pPr></", &word.prefix, "pPr>"]),
    };
    if let Some(ref num_id) = new_meta.style.num_id {
        let bound_num = ctx.numbering.bind_num(num_id, &old_part.path)?;
        if bound_num != *num_id
            && let (Some(ppr_range), Some(num_range)) =
                (&new_meta.ppr_range, &new_meta.style.num_id_val_range)
            && num_range.start >= ppr_range.start
            && num_range.end <= ppr_range.end
        {
            let s = num_range.start - ppr_range.start;
            let e = num_range.end - ppr_range.start;
            new_ppr_raw = splice_str(&new_ppr_raw, s..e, &bound_num);
        }
    }
    let new_bindings = new_part.tree.bindings(new_meta.range.start);
    let old_bindings = old_part.tree.bindings(old_meta.range.start);
    let new_ppr_carried =
        carry_missing_namespaces(&old_part.path, &new_ppr_raw, &new_bindings, &old_bindings)?;

    let old_snapshot = if old_ppr_xml.is_empty() {
        concat_parts(&["<", &word.prefix, "pPr/>"])
    } else {
        old_ppr_xml.to_owned()
    };
    let change_id = ctx.ids.take()?;
    let mut ppr_change = String::new();
    push_parts(&mut ppr_change, &["<", &word.prefix, "pPrChange"]);
    ctx.options
        .attribution
        .push_attributes(word, change_id, &mut ppr_change);
    push_parts(
        &mut ppr_change,
        &[">", &old_snapshot, "</", &word.prefix, "pPrChange>"],
    );

    insert_before_root_close(&old_part.path, &new_ppr_carried, &ppr_change)
}

pub(super) fn render_filled_empty_paragraph(
    part: &PackagePart,
    meta: &ParaMeta,
    new_text: &str,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let raw = slice_utf8(&part.bytes, meta.range.clone(), &part.path)?;
    let word = part.tree.word_prefix(meta.range.start, "w");
    let ins_id = ids.take()?;
    let mut ins = String::new();
    push_parts(&mut ins, &["<", &word.prefix, "ins"]);
    attribution.push_attributes(&word, ins_id, &mut ins);
    push_parts(&mut ins, &["><", &word.prefix, "r>"]);
    push_literal_text(&word.prefix, new_text, &mut ins);
    push_parts(
        &mut ins,
        &["</", &word.prefix, "r></", &word.prefix, "ins>"],
    );

    if meta.content.start == meta.range.end {
        let trimmed = raw.trim_end();
        let open = trimmed.strip_suffix("/>").unwrap_or(trimmed);
        let p_name = first_tag_name(raw).unwrap_or("w:p");
        Ok(concat_parts(&[open, ">", &ins, "</", p_name, ">"]))
    } else {
        let insert_at = meta.content.end - meta.range.start;
        Ok(concat_parts(&[
            raw.get(..insert_at).unwrap_or_default(),
            &ins,
            raw.get(insert_at..).unwrap_or_default(),
        ]))
    }
}

pub(super) fn split_paragraph<'a>(
    path: &str,
    para_xml: &'a str,
) -> EditResult<(&'a str, &'a str, &'a str, &'a str)> {
    let mut scanner = Scanner::new(para_xml.as_bytes());
    let mut depth = 0usize;
    let mut open_end = None;
    let mut close_start = None;
    let mut ppr_range: Option<Range<usize>> = None;
    let mut ppr_start: Option<usize> = None;
    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = para_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                if depth == 0 {
                    if !is_start {
                        return Ok((para_xml, "", "", ""));
                    }
                    open_end = Some(end);
                } else if depth == 1 && ppr_range.is_none() {
                    let (qname, _) = xml_scan::split_name(body);
                    if local(qname) == "pPr" {
                        if is_start {
                            ppr_start = Some(start);
                        } else {
                            ppr_range = Some(start..end);
                        }
                    }
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some(ps) = ppr_start.take()
                {
                    ppr_range = Some(ps..end);
                } else if depth == 0 {
                    close_start = Some(start);
                }
            }
            _ => {}
        }
    }
    let (Some(o_end), Some(c_start)) = (open_end, close_start) else {
        return Err(DocxEditError::malformed(
            path,
            0,
            crate::cold::get(crate::cold::DIFF_MALFORMED_PARA),
        ));
    };
    let open = &para_xml[..o_end];
    let close = &para_xml[c_start..];
    match ppr_range {
        Some(r) => Ok((
            open,
            &para_xml[r.start..r.end],
            &para_xml[r.end..c_start],
            close,
        )),
        None => Ok((open, "", &para_xml[o_end..c_start], close)),
    }
}

pub(super) fn first_tag_name(xml: &str) -> Option<&str> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let token = scanner.read().ok()?;
    let body = xml.get(token.body)?;
    Some(xml_scan::split_name(body).0)
}

fn refresh_para_id(path: &str, para_xml: &str, para_ids: &mut FreshParaIds) -> EditResult<String> {
    let mut scanner = Scanner::new(para_xml.as_bytes());
    let token = read_token(&mut scanner, path)?;
    let body = para_xml.get(token.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let Some((_, val_range)) = find_attr(body, token.body.start, qname.len(), "paraId") else {
        return Ok(para_xml.to_owned());
    };
    let mut hex = String::with_capacity(8);
    push_hex8(&mut hex, para_ids.take(path)?);
    Ok(splice_str(para_xml, val_range, &hex))
}

pub(super) fn remap_comment_ids_with_map(
    path: &str,
    xml: &str,
    old_pkg: &Package<'_>,
    comments: &mut CommentBinder,
    ids: &mut FreshIds,
    mapped: &mut Vec<(String, String)>,
) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    loop {
        let token = read_token(&mut scanner, path)?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if matches!(
                    local(qname),
                    "commentRangeStart" | "commentRangeEnd" | "commentReference"
                ) && let Some((raw_id, val_range)) =
                    find_attr(body, body_start, qname.len(), "id")
                {
                    let old_id = decode_xml_attr(raw_id);
                    let fresh = if let Some(existing) = kv_get(mapped, old_id.as_ref()) {
                        existing.to_owned()
                    } else {
                        let id = comments.bind_comment(old_pkg, old_id.as_ref(), ids, path)?;
                        let mut s = String::new();
                        push_u64(&mut s, u64::from(id));
                        kv_set(mapped, old_id.into_owned(), s.clone());
                        s
                    };
                    edits.push((val_range, fresh));
                }
            }
            _ => {}
        }
    }
    Ok(apply_str_edits(xml, edits))
}

#[inline(never)]
pub(super) fn rewrite_inline_rels(
    part_path: &str,
    xml: &str,
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    new_rels: &RelLookup,
    media: &mut MediaBinder,
) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    loop {
        let token = read_token(&mut scanner, part_path)?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                match local(qname) {
                    "hyperlink" => {
                        if let Some((rid, val_range)) =
                            find_attr(body, body_start, qname.len(), "id")
                            && let Some((target_str, external)) =
                                new_rels.hyperlink_target(part_path, decode_xml_attr(rid).as_ref())
                        {
                            let target = HyperlinkTarget {
                                target: Some(target_str),
                                external,
                                anchor: None,
                            };
                            if let Some(bound) =
                                media.bind_hyperlink(old_pkg, part_path, &target)?
                            {
                                edits.push((val_range, bound));
                            }
                        }
                    }
                    "blip" => {
                        if let Some((rid, val_range)) =
                            find_attr(body, body_start, qname.len(), "embed")
                            && let Some(target_path) =
                                new_rels.internal_path(part_path, decode_xml_attr(rid).as_ref())
                            && let Some(img_bytes) = new_pkg.read_entry(&target_path)?
                        {
                            let digest = Sha256Digest::of(&img_bytes);
                            let bound = media.bind_image(
                                old_pkg,
                                new_pkg,
                                part_path,
                                &target_path,
                                digest,
                            )?;
                            edits.push((val_range, bound));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(apply_str_edits(xml, edits))
}

fn wrap_top_level_drawing_runs(
    path: &str,
    para_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let mut scanner = Scanner::new(para_xml.as_bytes());
    let mut depth = 0usize;
    let mut run_start: Option<usize> = None;
    let mut run_has_drawing = false;
    let mut run_ranges: Vec<Range<usize>> = Vec::new();
    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = para_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 1 && loc == "r" {
                    run_start = Some(start);
                    run_has_drawing = false;
                } else if run_start.is_some() && loc == "drawing" {
                    run_has_drawing = true;
                }
                depth += 1;
            }
            Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if run_start.is_some() && local(qname) == "drawing" {
                    run_has_drawing = true;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some(r_start) = run_start.take()
                    && run_has_drawing
                {
                    run_ranges.push(r_start..end);
                }
            }
            _ => {}
        }
    }
    if run_ranges.is_empty() {
        return Ok(para_xml.to_owned());
    }
    let mut out = String::with_capacity(para_xml.len() + run_ranges.len() * 80);
    let mut cursor = 0usize;
    for range in run_ranges {
        out.push_str(&para_xml[cursor..range.start]);
        push_tracked_wrap(
            &mut out,
            tag,
            &para_xml[range.clone()],
            word,
            attribution,
            ids,
        )?;
        cursor = range.end;
    }
    out.push_str(&para_xml[cursor..]);
    Ok(out)
}

#[inline(never)]
fn inject_para_mark_change(
    path: &str,
    para_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let mut mark = String::new();
    let id = ids.take()?;
    push_parts(&mut mark, &["<", &word.prefix, tag]);
    attribution.push_attributes(word, id, &mut mark);
    mark.push_str("/>");

    let mut scanner = Scanner::new(para_xml.as_bytes());
    let mut depth = 0usize;
    let mut p_open_end: Option<usize> = None;
    let mut p_empty_slash: Option<(usize, &str)> = None;
    let mut ppr_range: Option<Range<usize>> = None;
    let mut in_ppr = false;
    let mut ppr_empty_slash: Option<(usize, &str)> = None;
    let mut ppr_rpr_open_end: Option<usize> = None;
    let mut ppr_rpr_empty: Option<(usize, &str)> = None;

    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = para_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                let slash = end.saturating_sub(2);
                if depth == 0 {
                    if is_start {
                        p_open_end = Some(end);
                    } else {
                        p_empty_slash = Some((slash, qname));
                    }
                } else if depth == 1 && loc == "pPr" && ppr_range.is_none() {
                    ppr_range = Some(start..end);
                    if is_start {
                        in_ppr = true;
                    } else {
                        ppr_empty_slash = Some((slash, qname));
                    }
                } else if depth == 2 && in_ppr && loc == "rPr" {
                    if is_start {
                        ppr_rpr_open_end = Some(end);
                    } else {
                        ppr_rpr_empty = Some((slash, qname));
                    }
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1 && in_ppr {
                    in_ppr = false;
                    if let Some(r) = &mut ppr_range {
                        r.end = start;
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(at) = ppr_rpr_open_end {
        return Ok(concat_parts(&[&para_xml[..at], &mark, &para_xml[at..]]));
    }
    if let Some((slash, name)) = ppr_rpr_empty {
        return Ok(expand_empty_tag(para_xml, slash, name, &mark));
    }
    let rpr_block = concat_parts(&["<", &word.prefix, "rPr>", &mark, "</", &word.prefix, "rPr>"]);
    if let Some((slash, name)) = ppr_empty_slash {
        return Ok(expand_empty_tag(para_xml, slash, name, &rpr_block));
    }
    if let Some(r) = ppr_range {
        return Ok(concat_parts(&[
            &para_xml[..r.end],
            &rpr_block,
            &para_xml[r.end..],
        ]));
    }
    let ppr_block = concat_parts(&[
        "<",
        &word.prefix,
        "pPr>",
        &rpr_block,
        "</",
        &word.prefix,
        "pPr>",
    ]);
    if let Some(at) = p_open_end {
        return Ok(concat_parts(&[
            &para_xml[..at],
            &ppr_block,
            &para_xml[at..],
        ]));
    }
    if let Some((slash, name)) = p_empty_slash {
        return Ok(expand_empty_tag(para_xml, slash, name, &ppr_block));
    }
    Err(DocxEditError::malformed(
        path,
        0,
        crate::cold::get(crate::cold::DIFF_MISSING_PARA_ELEM),
    ))
}
