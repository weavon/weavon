use std::collections::BTreeMap;
use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, FreshParaIds, Package, PackagePart};
use super::super::insert::push_text;
use super::super::output::{Sink, concat_parts, push_hex8, push_parts, push_u64};
use super::super::runs::{Cuts, Group, Markup, Runs};
use super::super::scan::WordPrefix;
use super::comments::{CommentBinder, carry_missing_namespaces};
use super::inspect::{
    HyperlinkTarget, ParaMeta, RelLookup, decode_xml_attr, find_attr, local, patch_err,
};
use super::media::MediaBinder;
use super::numbering::NumberingBinder;
use super::rich::wrap_inline_xml_tracked;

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
                DocxEditError::verify_box(Some(&part.path), "cannot mark deleted paragraph text")
            })?;
            let cuts = Cuts::from(vec![cut]);
            let mut sink = VecSink {
                source: &part.bytes,
                bytes: Vec::with_capacity(meta.range.len() + 128),
            };
            runs.write_marked(part, &cuts, Markup::Track(attribution), ids, &mut sink)?;
            String::from_utf8(sink.bytes).map_err(|_| {
                DocxEditError::verify_box(Some(&part.path), "deleted paragraph not UTF-8")
            })?
        } else {
            std::str::from_utf8(part.bytes.get(meta.range.clone()).unwrap_or_default())
                .map_err(|_| DocxEditError::verify_box(Some(&part.path), "paragraph not UTF-8"))?
                .to_owned()
        };
        if meta.images.is_empty() {
            with_text
        } else {
            wrap_top_level_drawing_runs(&part.path, &with_text, "del", &word, attribution, ids)?
        }
    } else {
        let raw = std::str::from_utf8(part.bytes.get(meta.range.clone()).unwrap_or_default())
            .map_err(|_| DocxEditError::verify_box(Some(&part.path), "paragraph not UTF-8"))?;
        let (open_tag, ppr_xml, inner_xml, close_tag) = split_paragraph(&part.path, raw)?;
        let marked =
            wrap_inline_xml_tracked(&part.path, inner_xml, "del", true, &word, attribution, ids)?;
        concat_parts(&[open_tag, ppr_xml, &marked, close_tag])
    };
    inject_para_mark_change(&part.path, &base_xml, "del", &word, attribution, ids)
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders an inserted tracked paragraph across source and target packages"
)]
#[inline(never)]
pub(super) fn render_inserted_paragraph(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    anchor_byte: usize,
    new_meta: &ParaMeta,
    attribution: &Attribution,
    ids: &mut FreshIds,
    para_ids: &mut FreshParaIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
) -> EditResult<String> {
    let old_part_path = old_pkg.parts[old_part_idx].path.clone();
    let word = old_pkg.parts[old_part_idx]
        .tree
        .word_prefix(anchor_byte, "w");

    let mut rewrites: Vec<(Range<usize>, String)> = Vec::new();
    for img in &new_meta.images {
        let rid = media.bind_image(
            old_pkg,
            new_pkg,
            &old_part_path,
            &img.target_path,
            img.digest,
        )?;
        rewrites.push((img.embed_value_range.clone(), rid));
    }
    for link in &new_meta.hyperlinks {
        if let Some(ref rid_range) = link.rid_val_range
            && let Some(new_rid) = media.bind_hyperlink(old_pkg, &old_part_path, &link.target)?
        {
            rewrites.push((rid_range.clone(), new_rid));
        }
    }
    if let Some(ref num_id) = new_meta.style.num_id {
        let bound_num = numbering.bind_num(num_id, &old_part_path)?;
        if bound_num != *num_id
            && let Some(ref num_range) = new_meta.style.num_id_val_range
        {
            rewrites.push((num_range.clone(), bound_num));
        }
    }
    rewrites.sort_cold_by_key(|(r, _)| r.start);

    let new_part = &new_pkg.parts[new_part_idx];
    let raw_bytes = new_part.bytes.get(new_meta.range.clone()).ok_or_else(|| {
        DocxEditError::verify_box(Some(&old_part_path), "missing inserted paragraph")
    })?;
    let raw_str = std::str::from_utf8(raw_bytes).map_err(|_| {
        DocxEditError::verify_box(Some(&old_part_path), "inserted paragraph not UTF-8")
    })?;
    let base_offset = new_meta.range.start;
    let mut para_xml = String::with_capacity(raw_bytes.len() + 64);
    let mut cursor = base_offset;
    for (range, replacement) in rewrites {
        if range.start >= cursor && range.end <= new_meta.range.end {
            para_xml.push_str(&raw_str[cursor - base_offset..range.start - base_offset]);
            para_xml.push_str(&replacement);
            cursor = range.end;
        }
    }
    para_xml.push_str(&raw_str[cursor - base_offset..]);

    if new_meta.has_comment_range {
        para_xml = remap_comment_ids(&old_part_path, &para_xml, old_pkg, comments, ids)?;
    }

    let para_xml = refresh_para_id(&old_part_path, &para_xml, para_ids)?;
    let new_bindings = new_pkg.parts[new_part_idx]
        .tree
        .bindings(new_meta.range.start);
    let old_bindings = old_pkg.parts[old_part_idx].tree.bindings(anchor_byte);
    let para_xml =
        carry_missing_namespaces(&old_part_path, &para_xml, &new_bindings, &old_bindings)?;

    let (open_tag, ppr_xml, inner_xml, close_tag) = split_paragraph(&old_part_path, &para_xml)?;
    let marked_inner = wrap_inline_xml_tracked(
        &old_part_path,
        inner_xml,
        "ins",
        false,
        &word,
        attribution,
        ids,
    )?;
    let wrapped = concat_parts(&[open_tag, ppr_xml, &marked_inner, close_tag]);
    inject_para_mark_change(&old_part_path, &wrapped, "ins", &word, attribution, ids)
}

#[allow(
    clippy::too_many_arguments,
    reason = "rewrites paragraph properties with OOXML pPrChange while keeping existing runs intact"
)]
pub(super) fn render_ppr_only_change(
    old_pkg: &Package<'_>,
    new_pkg: &Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    attribution: &Attribution,
    ids: &mut FreshIds,
    numbering: &mut NumberingBinder,
) -> EditResult<String> {
    let old_part = &old_pkg.parts[old_part_idx];
    let new_part = &new_pkg.parts[new_part_idx];
    let old_raw = std::str::from_utf8(
        old_part
            .bytes
            .get(old_meta.range.clone())
            .unwrap_or_default(),
    )
    .map_err(|_| DocxEditError::verify_box(Some(&old_part.path), "paragraph not UTF-8"))?;
    let (open_tag, old_ppr_xml, inner_xml, close_tag) = split_paragraph(&old_part.path, old_raw)?;
    let word = old_part.tree.word_prefix(old_meta.range.start, "w");
    let new_ppr = build_ppr_with_change(
        old_part,
        new_part,
        old_meta,
        new_meta,
        old_ppr_xml,
        &word,
        attribution,
        ids,
        numbering,
    )?;
    Ok(concat_parts(&[open_tag, &new_ppr, inner_xml, close_tag]))
}

#[allow(
    clippy::too_many_arguments,
    reason = "builds updated paragraph properties with tracked pPrChange from both packages"
)]
#[inline(never)]
pub(super) fn build_ppr_with_change(
    old_part: &PackagePart,
    new_part: &PackagePart,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    old_ppr_xml: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    numbering: &mut NumberingBinder,
) -> EditResult<String> {
    if old_meta.has_sect_pr
        || new_meta.has_sect_pr
        || old_meta.has_ppr_change
        || new_meta.has_ppr_change
    {
        return Err(patch_err(
            &old_part.path,
            "paragraph section properties or existing property revision changed",
        ));
    }
    let mut new_ppr_raw = match &new_meta.ppr_range {
        Some(range) => std::str::from_utf8(new_part.bytes.get(range.clone()).unwrap_or_default())
            .map_err(|_| DocxEditError::verify_box(Some(&old_part.path), "pPr not UTF-8"))?
            .to_owned(),
        None => concat_parts(&["<", &word.prefix, "pPr></", &word.prefix, "pPr>"]),
    };
    if let Some(ref num_id) = new_meta.style.num_id {
        let bound_num = numbering.bind_num(num_id, &old_part.path)?;
        if bound_num != *num_id
            && let (Some(ppr_range), Some(num_range)) =
                (&new_meta.ppr_range, &new_meta.style.num_id_val_range)
            && num_range.start >= ppr_range.start
            && num_range.end <= ppr_range.end
        {
            let s = num_range.start - ppr_range.start;
            let e = num_range.end - ppr_range.start;
            new_ppr_raw = concat_parts(&[&new_ppr_raw[..s], &bound_num, &new_ppr_raw[e..]]);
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
    let change_id = ids.take()?;
    let mut ppr_change = String::new();
    push_parts(&mut ppr_change, &["<", &word.prefix, "pPrChange"]);
    attribution.push_attributes(word, change_id, &mut ppr_change);
    push_parts(
        &mut ppr_change,
        &[">", &old_snapshot, "</", &word.prefix, "pPrChange>"],
    );

    insert_at_end_of_element(&old_part.path, &new_ppr_carried, &ppr_change)
}

fn insert_at_end_of_element(path: &str, elem_xml: &str, child: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(elem_xml.as_bytes());
    let mut depth = 0usize;
    let mut close_start = None;
    let mut empty_slash = None;
    let mut root_name = None;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let end = scanner.position();
        let body = elem_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    root_name = Some(xml_scan::split_name(body).0.to_owned());
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    root_name = Some(xml_scan::split_name(body).0.to_owned());
                    empty_slash = Some(end.saturating_sub(2));
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close_start = Some(start);
                }
            }
            _ => {}
        }
    }
    if let Some(at) = close_start {
        Ok(concat_parts(&[&elem_xml[..at], child, &elem_xml[at..]]))
    } else if let (Some(slash), Some(name)) = (empty_slash, root_name) {
        Ok(concat_parts(&[
            &elem_xml[..slash],
            ">",
            child,
            "</",
            &name,
            ">",
            &elem_xml[slash + 2..],
        ]))
    } else {
        Err(DocxEditError::malformed(path, 0, "missing element"))
    }
}

pub(super) fn render_filled_empty_paragraph(
    part: &PackagePart,
    meta: &ParaMeta,
    new_text: &str,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let raw = std::str::from_utf8(part.bytes.get(meta.range.clone()).unwrap_or_default())
        .map_err(|_| DocxEditError::verify_box(Some(&part.path), "paragraph not UTF-8"))?;
    let word = part.tree.word_prefix(meta.range.start, "w");
    let ins_id = ids.take()?;
    let mut ins = String::new();
    push_parts(&mut ins, &["<", &word.prefix, "ins"]);
    attribution.push_attributes(&word, ins_id, &mut ins);
    push_parts(&mut ins, &["><", &word.prefix, "r>"]);
    push_text(&word.prefix, new_text, &mut ins);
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
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let end = scanner.position();
        let body = para_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    open_end = Some(end);
                } else if depth == 1 && ppr_range.is_none() {
                    let (qname, _) = xml_scan::split_name(body);
                    if local(qname) == "pPr" {
                        ppr_start = Some(start);
                    }
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    return Ok((para_xml, "", "", ""));
                } else if depth == 1 && ppr_range.is_none() {
                    let (qname, _) = xml_scan::split_name(body);
                    if local(qname) == "pPr" {
                        ppr_range = Some(start..end);
                    }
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
        return Err(DocxEditError::malformed(path, 0, "malformed paragraph"));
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
    let token = scanner
        .read()
        .map_err(|e| DocxEditError::malformed(path, 0, e.message()))?;
    let body = para_xml.get(token.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let Some((_, val_range)) = find_attr(body, token.body.start, qname.len(), "paraId") else {
        return Ok(para_xml.to_owned());
    };
    let mut hex = String::with_capacity(8);
    push_hex8(&mut hex, para_ids.take(path)?);
    Ok(concat_parts(&[
        para_xml.get(..val_range.start).unwrap_or_default(),
        &hex,
        para_xml.get(val_range.end..).unwrap_or_default(),
    ]))
}

pub(super) fn remap_comment_ids(
    path: &str,
    xml: &str,
    old_pkg: &Package<'_>,
    comments: &mut CommentBinder,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut mapped: BTreeMap<String, String> = BTreeMap::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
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
                    let fresh = if let Some(existing) = mapped.get(old_id.as_ref()) {
                        existing.clone()
                    } else {
                        let id = comments.bind_comment(old_pkg, old_id.as_ref(), ids, path)?;
                        let mut s = String::new();
                        push_u64(&mut s, u64::from(id));
                        mapped.insert(old_id.into_owned(), s.clone());
                        s
                    };
                    edits.push((val_range, fresh));
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    for (range, val) in edits {
        out.push_str(xml.get(cursor..range.start).unwrap_or_default());
        out.push_str(&val);
        cursor = range.end;
    }
    out.push_str(xml.get(cursor..).unwrap_or_default());
    Ok(out)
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
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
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
    if edits.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    for (range, val) in edits {
        out.push_str(xml.get(cursor..range.start).unwrap_or_default());
        out.push_str(&val);
        cursor = range.end;
    }
    out.push_str(xml.get(cursor..).unwrap_or_default());
    Ok(out)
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
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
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
        let id = ids.take()?;
        push_parts(&mut out, &["<", &word.prefix, tag]);
        attribution.push_attributes(word, id, &mut out);
        out.push('>');
        out.push_str(&para_xml[range.clone()]);
        push_parts(&mut out, &["</", &word.prefix, tag, ">"]);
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
    let mut p_empty_slash: Option<(usize, String)> = None;
    let mut ppr_range: Option<Range<usize>> = None;
    let mut ppr_open_end: Option<usize> = None;
    let mut ppr_empty_slash: Option<(usize, String)> = None;
    let mut ppr_rpr_open_end: Option<usize> = None;
    let mut ppr_rpr_empty: Option<(Range<usize>, String)> = None;

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let end = scanner.position();
        let body = para_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 {
                    p_open_end = Some(end);
                } else if depth == 1 && loc == "pPr" && ppr_range.is_none() {
                    ppr_range = Some(start..end);
                    ppr_open_end = Some(end);
                } else if depth == 2
                    && ppr_open_end.is_some()
                    && ppr_range
                        .as_ref()
                        .is_some_and(|r| r.end == ppr_open_end.unwrap_or(0))
                    && loc == "rPr"
                {
                    ppr_rpr_open_end = Some(end);
                }
                depth += 1;
            }
            Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 0 {
                    p_empty_slash = Some((end.saturating_sub(2), qname.to_owned()));
                } else if depth == 1 && loc == "pPr" && ppr_range.is_none() {
                    ppr_empty_slash = Some((end.saturating_sub(2), qname.to_owned()));
                    ppr_range = Some(start..end);
                } else if depth == 2
                    && ppr_open_end.is_some()
                    && ppr_range
                        .as_ref()
                        .is_some_and(|r| r.end == ppr_open_end.unwrap_or(0))
                    && loc == "rPr"
                {
                    ppr_rpr_empty = Some((start..end, qname.to_owned()));
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some(r) = &mut ppr_range
                    && ppr_open_end == Some(r.end)
                {
                    r.end = start;
                }
            }
            _ => {}
        }
    }

    if let Some(at) = ppr_rpr_open_end {
        return Ok(concat_parts(&[&para_xml[..at], &mark, &para_xml[at..]]));
    }
    if let Some((range, name)) = ppr_rpr_empty {
        let open = para_xml[range.start..range.end]
            .trim_end()
            .strip_suffix("/>")
            .unwrap_or(&para_xml[range.start..range.end]);
        return Ok(concat_parts(&[
            &para_xml[..range.start],
            open,
            ">",
            &mark,
            "</",
            &name,
            ">",
            &para_xml[range.end..],
        ]));
    }
    let rpr_block = concat_parts(&["<", &word.prefix, "rPr>", &mark, "</", &word.prefix, "rPr>"]);
    if let Some((slash, name)) = ppr_empty_slash {
        return Ok(concat_parts(&[
            &para_xml[..slash],
            ">",
            &rpr_block,
            "</",
            &name,
            ">",
            &para_xml[slash + 2..],
        ]));
    }
    if let Some(r) = ppr_range
        && ppr_open_end.is_some()
    {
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
        return Ok(concat_parts(&[
            &para_xml[..slash],
            ">",
            &ppr_block,
            "</",
            &name,
            ">",
            &para_xml[slash + 2..],
        ]));
    }
    Err(DocxEditError::malformed(
        path,
        0,
        "missing paragraph element",
    ))
}
