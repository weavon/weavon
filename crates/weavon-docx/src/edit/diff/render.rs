use std::ops::Range;

use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, FreshParaIds, Package, PackagePart};
use super::super::insert::push_text;
use super::super::output::{Sink, concat_parts, push_hex8, push_parts};
use super::super::runs::{Cuts, Group, Markup, Runs};
use super::super::scan::WordPrefix;
use super::inspect::{ParaMeta, find_attr, local};
use super::media::MediaBinder;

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

pub(super) fn render_deleted_paragraph(
    part: &PackagePart,
    meta: &ParaMeta,
    group: &Group<'_>,
    old_text: &str,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    let base_xml = if !old_text.is_empty() {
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

    let word = part.tree.word_prefix(meta.range.start, "w");
    let wrapped_drawings = if meta.images.is_empty() {
        base_xml
    } else {
        wrap_top_level_drawing_runs(&part.path, &base_xml, "del", &word, attribution, ids)?
    };
    inject_para_mark_change(
        &part.path,
        &wrapped_drawings,
        "del",
        &word,
        attribution,
        ids,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders an inserted tracked paragraph across source and target packages"
)]
pub(super) fn render_inserted_paragraph(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    new_meta: &ParaMeta,
    attribution: &Attribution,
    ids: &mut FreshIds,
    para_ids: &mut FreshParaIds,
    media: &mut MediaBinder,
) -> EditResult<String> {
    let old_part_path = old_pkg.parts[old_part_idx].path.clone();
    let word = old_pkg.parts[old_part_idx]
        .tree
        .word_prefix(old_pkg.parts[old_part_idx].bytes.len(), "w");

    let mut embed_rewrites: Vec<(Range<usize>, String)> = Vec::with_capacity(new_meta.images.len());
    for img in &new_meta.images {
        let rid = media.bind_image(
            old_pkg,
            new_pkg,
            &old_part_path,
            &img.target_path,
            img.digest,
        )?;
        embed_rewrites.push((img.embed_value_range.clone(), rid));
    }
    embed_rewrites.sort_by_key(|(r, _)| r.start);

    let new_part = &new_pkg.parts[new_part_idx];
    let raw_bytes = new_part.bytes.get(new_meta.range.clone()).ok_or_else(|| {
        DocxEditError::verify_box(Some(&old_part_path), "missing inserted paragraph")
    })?;
    let mut para_xml = String::with_capacity(raw_bytes.len() + 64);
    let base_offset = new_meta.range.start;
    let raw_str = std::str::from_utf8(raw_bytes).map_err(|_| {
        DocxEditError::verify_box(Some(&old_part_path), "inserted paragraph not UTF-8")
    })?;
    let mut cursor = base_offset;
    for (range, rid) in embed_rewrites {
        if range.start >= cursor && range.end <= new_meta.range.end {
            para_xml.push_str(&raw_str[cursor - base_offset..range.start - base_offset]);
            para_xml.push_str(&rid);
            cursor = range.end;
        }
    }
    para_xml.push_str(&raw_str[cursor - base_offset..]);

    let para_xml = refresh_para_id(&old_part_path, &para_xml, para_ids)?;
    let wrapped = wrap_all_runs(&old_part_path, &para_xml, "ins", &word, attribution, ids)?;
    inject_para_mark_change(&old_part_path, &wrapped, "ins", &word, attribution, ids)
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

fn first_tag_name(xml: &str) -> Option<&str> {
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

fn wrap_top_level_drawing_runs(
    path: &str,
    para_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    wrap_runs_matching(path, para_xml, tag, word, attribution, ids, true)
}

fn wrap_all_runs(
    path: &str,
    para_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    wrap_runs_matching(path, para_xml, tag, word, attribution, ids, false)
}

fn wrap_runs_matching(
    path: &str,
    para_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    drawing_only: bool,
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
                let loc = local(qname);
                if run_start.is_some() && loc == "drawing" {
                    run_has_drawing = true;
                } else if depth == 1 && loc == "r" && !drawing_only {
                    run_ranges.push(start..end);
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some(r_start) = run_start.take()
                    && (!drawing_only || run_has_drawing)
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
