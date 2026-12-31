use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::xml::escape_xml_attr;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, Package, PartKind, index_part};
use super::super::output::{Budget, Sink, concat_parts, push_parts, push_u64};
use super::super::publish::{Origin, PartEdit};
use super::super::scan::{STRICT_WORD_URI, WORD_URI, WordPrefix};
use super::inspect::{
    RelLookup, append_canonical_tag, decode_xml_attr, find_attr, local, patch_err_parts,
    push_xml_ref,
};
use super::media::{MediaBinder, insert_before_root_close};
use super::numbering::rewrite_first_attr;
use super::plan::lcs_pairs;
use super::render::{remap_comment_ids, rewrite_inline_rels};
use super::rich::{wrap_inline_xml_tracked, wrap_inline_xml_tracked_with_ns};

const COMMENTS_PART: &str = "word/comments.xml";

pub(super) struct CommentBinder {
    part_path: String,
    new_comments: BTreeMap<String, String>,
    added_xml: Vec<String>,
    new_bindings: Vec<(String, String)>,
}

impl CommentBinder {
    pub(super) fn load(old_pkg: &mut Package<'_>, new_pkg: &mut Package<'_>) -> EditResult<Self> {
        let part_path = old_pkg
            .parts
            .iter()
            .find(|p| p.kind == PartKind::Comments)
            .map(|p| p.path.clone())
            .unwrap_or_else(|| COMMENTS_PART.to_owned());
        let parsed_new = parse_comments_part_with_bindings(new_pkg, &part_path)?;
        Ok(Self {
            part_path,
            new_comments: parsed_new.entries,
            added_xml: Vec::new(),
            new_bindings: parsed_new.bindings,
        })
    }

    pub(super) fn bind_comment(
        &mut self,
        old_pkg: &Package<'_>,
        new_comment_id: &str,
        ids: &mut FreshIds,
        part_path: &str,
    ) -> EditResult<u32> {
        let Some(raw) = self.new_comments.get(new_comment_id) else {
            return Err(patch_err_parts(
                part_path,
                &["comment ", new_comment_id, " is missing from comments part"],
            ));
        };
        let fresh = ids.take()?;
        let mut id_str = String::new();
        push_u64(&mut id_str, u64::from(fresh));
        let rewritten = rewrite_first_attr(raw, "id", &id_str)?;
        let old_bindings: Vec<(&str, &str)> = old_pkg
            .parts
            .iter()
            .find(|p| p.kind == PartKind::Comments)
            .map(|p| p.tree.root_bindings())
            .unwrap_or_default();
        let new_bind_refs: Vec<(&str, &str)> = self
            .new_bindings
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let carried =
            carry_missing_namespaces(&self.part_path, &rewritten, &new_bind_refs, &old_bindings)?;
        self.added_xml.push(carried);
        Ok(fresh)
    }

    pub(super) fn prepare_rels(
        &self,
        old_pkg: &mut Package<'_>,
        media: &mut MediaBinder,
    ) -> EditResult<()> {
        if self.added_xml.is_empty()
            || old_pkg
                .parts
                .iter()
                .any(|p| p.path.eq_ignore_ascii_case(&self.part_path))
        {
            return Ok(());
        }
        let strict = old_pkg.main_part()?.tree.strict;
        let main_path = old_pkg.main_part()?.path.clone();
        let rel_type = if strict {
            crate::cold::get(crate::cold::REL_COMMENTS_STRICT)
        } else {
            crate::cold::get(crate::cold::REL_COMMENTS)
        };
        media.bind_part_rel(old_pkg, &main_path, rel_type, &self.part_path)?;
        media.add_content_type_override(
            &concat_parts(&["/", &self.part_path]),
            crate::cold::get(crate::cold::MIME_COMMENTS),
        );
        Ok(())
    }

    #[inline(never)]
    pub(super) fn apply_to_edits<'p>(
        self,
        old_pkg: &'p Package<'_>,
        edits: &mut Vec<PartEdit<'p>>,
        budget: &mut Budget,
    ) -> EditResult<()> {
        if self.added_xml.is_empty() {
            return Ok(());
        }
        let joined = self.added_xml.concat();
        let source_id = old_pkg.index.revision.source_id.clone();
        if let Some(existing) = edits
            .iter_mut()
            .find(|edit| edit.path.eq_ignore_ascii_case(&self.part_path))
        {
            let text = std::str::from_utf8(&existing.bytes).map_err(|e| {
                DocxEditError::malformed(&existing.path, e.valid_up_to(), "not UTF-8")
            })?;
            let updated = insert_before_root_close(&existing.path, text, &joined)?;
            let updated_bytes = updated.into_bytes();
            let (_, paras) = index_part(
                &source_id,
                &existing.path,
                PartKind::Comments,
                &updated_bytes,
            )?;
            let old_len = existing.origins.len();
            for p in paras.get(old_len..).unwrap_or_default() {
                existing.origins.push(Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                });
            }
            existing.bytes = updated_bytes;
            return Ok(());
        }

        let existing_idx = old_pkg
            .parts
            .iter()
            .position(|p| p.path.eq_ignore_ascii_case(&self.part_path));
        if let Some(part_idx) = existing_idx {
            let part = &old_pkg.parts[part_idx];
            let path = part.path.clone();
            let text = std::str::from_utf8(&part.bytes)
                .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
            let updated = insert_before_root_close(&path, text, &joined)?;
            let updated_bytes = updated.into_bytes();
            let (_, paras) = index_part(&source_id, &path, PartKind::Comments, &updated_bytes)?;
            let base = old_pkg.paragraphs(part);
            let mut origins: Vec<Origin> = base
                .iter()
                .enumerate()
                .map(|(at, p)| Origin {
                    source_paragraph: Some(at),
                    text_sha256: p.text_sha256,
                })
                .collect();
            for p in paras.get(base.len()..).unwrap_or_default() {
                origins.push(Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                });
            }
            let mut out = budget.part(&path, &part.bytes);
            out.push(&updated_bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path,
                kind: PartKind::Comments,
                source_bytes: Some(&part.bytes),
                base,
                bytes,
                origins,
            });
        } else {
            let strict = old_pkg.main_part()?.tree.strict;
            let w_uri = if strict { STRICT_WORD_URI } else { WORD_URI };
            let xml = concat_parts(&[
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
                "<w:comments xmlns:w=\"",
                w_uri,
                "\">",
                &joined,
                "</w:comments>",
            ]);
            let raw_bytes = xml.into_bytes();
            let (_, paras) =
                index_part(&source_id, &self.part_path, PartKind::Comments, &raw_bytes)?;
            let origins = paras
                .iter()
                .map(|p| Origin {
                    source_paragraph: None,
                    text_sha256: p.text_sha256,
                })
                .collect();
            let mut out = budget.part(&self.part_path, &[]);
            out.push(&raw_bytes)?;
            let bytes = out.into_bytes();
            edits.push(PartEdit {
                path: self.part_path,
                kind: PartKind::Comments,
                source_bytes: None,
                base: &[],
                bytes,
                origins,
            });
        }
        Ok(())
    }
}

struct ParsedComments {
    entries: BTreeMap<String, String>,
    bindings: Vec<(String, String)>,
}

fn parse_comments_part_with_bindings(
    pkg: &mut Package<'_>,
    fallback_path: &str,
) -> EditResult<ParsedComments> {
    let found = pkg
        .parts
        .iter()
        .find(|p| p.kind == PartKind::Comments)
        .map(|p| {
            (
                p.path.clone(),
                p.bytes.clone(),
                p.tree
                    .root_bindings()
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect::<Vec<_>>(),
            )
        });
    let (path, bytes, bindings) = match found {
        Some(v) => v,
        None => match pkg.read_entry(fallback_path)? {
            Some(bytes) => (fallback_path.to_owned(), bytes, Vec::new()),
            None => {
                return Ok(ParsedComments {
                    entries: BTreeMap::new(),
                    bindings: Vec::new(),
                });
            }
        },
    };
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| DocxEditError::malformed(&path, e.valid_up_to(), "not UTF-8"))?;
    let mut map = BTreeMap::new();
    let mut scanner = Scanner::new(text.as_bytes());
    let mut depth = 0usize;
    let mut cur: Option<(usize, String)> = None;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(&path, start, e.message()))?;
        let end = scanner.position();
        let body = text.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if depth == 1
                    && local(qname) == "comment"
                    && let Some((id, _)) = find_attr(body, body_start, qname.len(), "id")
                {
                    let id = decode_xml_attr(id).into_owned();
                    if token.kind == Kind::Start {
                        cur = Some((start, id));
                    } else {
                        map.insert(id, text[start..end].to_owned());
                    }
                }
                if token.kind == Kind::Start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1
                    && let Some((c_start, id)) = cur.take()
                {
                    map.insert(id, text[c_start..end].to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(ParsedComments {
        entries: map,
        bindings,
    })
}

#[inline(never)]
pub(super) fn carry_missing_namespaces(
    path: &str,
    xml: &str,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
) -> EditResult<String> {
    if new_bindings.is_empty() {
        return Ok(xml.to_owned());
    }
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut local_stack: Vec<Vec<String>> = Vec::new();
    let mut needed: Vec<(String, String)> = Vec::new();
    let mut root_insert_at: Option<usize> = None;

    fn resolve_in<'a>(bindings: &[(&str, &'a str)], prefix: &str) -> Option<&'a str> {
        bindings
            .iter()
            .rev()
            .find(|(p, _)| *p == prefix)
            .map(|(_, uri)| *uri)
    }

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                if root_insert_at.is_none() {
                    root_insert_at = Some(token.body.start + qname.len());
                }
                let mut declared_here = Vec::new();
                let mut used_here: Vec<&str> = Vec::new();
                if let Some((prefix, _)) = qname.split_once(':') {
                    used_here.push(prefix);
                }
                let mut attrs = Attributes::new(body, qname.len());
                while let Ok(Some(attr)) = attrs.read() {
                    if let Some(("xmlns", prefix)) = attr.name.split_once(':') {
                        declared_here.push(prefix.to_owned());
                    } else if attr.name != "xmlns"
                        && let Some((prefix, _)) = attr.name.split_once(':')
                        && prefix.as_bytes() != b"xml"
                    {
                        used_here.push(prefix);
                    }
                }
                local_stack.push(declared_here);
                for prefix in used_here {
                    let locally_declared = local_stack
                        .iter()
                        .any(|frame| frame.iter().any(|p| p == prefix));
                    if locally_declared || needed.iter().any(|(p, _)| p == prefix) {
                        continue;
                    }
                    if let Some(new_uri) = resolve_in(new_bindings, prefix)
                        && resolve_in(old_bindings, prefix) != Some(new_uri)
                    {
                        needed.push((prefix.to_owned(), new_uri.to_owned()));
                    }
                }
                if token.kind == Kind::Empty {
                    local_stack.pop();
                }
            }
            Kind::End => {
                local_stack.pop();
            }
            _ => {}
        }
    }

    if needed.is_empty() {
        return Ok(xml.to_owned());
    }
    let Some(at) = root_insert_at else {
        return Ok(xml.to_owned());
    };
    let mut decls = String::new();
    for (prefix, uri) in needed {
        push_parts(&mut decls, &[" xmlns:", &prefix, "=\""]);
        escape_xml_attr(&uri, &mut decls);
        decls.push('"');
    }
    Ok(concat_parts(&[
        xml.get(..at).unwrap_or_default(),
        &decls,
        xml.get(at..).unwrap_or_default(),
    ]))
}

struct CommentChunk {
    range: Range<usize>,
    key: Sha256Digest,
    has_comment: bool,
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
    let old_chunks = parse_comment_chunks(ctx.part_path, ctx.old_inner, ctx.old_rels, old_pkg)?;
    let new_chunks = parse_comment_chunks(ctx.part_path, ctx.new_inner, ctx.new_rels, new_pkg)?;
    let matches = lcs_pairs(old_chunks.len(), new_chunks.len(), |i, j| {
        old_chunks[i].key == new_chunks[j].key
    });

    let mut out = String::with_capacity(ctx.old_inner.len().max(ctx.new_inner.len()) + 128);
    let mut oi = 0usize;
    let mut ni = 0usize;
    let mut m_idx = 0usize;
    while m_idx <= matches.len() {
        let (om, nm) = if m_idx < matches.len() {
            matches[m_idx]
        } else {
            (old_chunks.len(), new_chunks.len())
        };
        if oi < om {
            let del_slice =
                &ctx.old_inner[old_chunks[oi].range.start..old_chunks[om - 1].range.end];
            out.push_str(&wrap_inline_xml_tracked(
                ctx.part_path,
                del_slice,
                "del",
                true,
                ctx.word,
                ctx.attribution,
                ids,
            )?);
        }
        if ni < nm {
            let ins_slice =
                &ctx.new_inner[new_chunks[ni].range.start..new_chunks[nm - 1].range.end];
            let mut rewritten = rewrite_inline_rels(
                ctx.part_path,
                ins_slice,
                old_pkg,
                new_pkg,
                ctx.new_rels,
                media,
            )?;
            if new_chunks[ni..nm].iter().any(|c| c.has_comment) {
                rewritten = remap_comment_ids(ctx.part_path, &rewritten, old_pkg, comments, ids)?;
            }
            out.push_str(&wrap_inline_xml_tracked_with_ns(
                ctx.part_path,
                &rewritten,
                "ins",
                false,
                ctx.word,
                ctx.attribution,
                ids,
                ctx.new_bindings,
                ctx.old_bindings,
            )?);
        }
        if m_idx == matches.len() {
            break;
        }
        let mut keep_len = 1usize;
        while m_idx + keep_len < matches.len()
            && matches[m_idx + keep_len].0 == om + keep_len
            && matches[m_idx + keep_len].1 == nm + keep_len
        {
            keep_len += 1;
        }
        let keep_slice =
            &ctx.old_inner[old_chunks[om].range.start..old_chunks[om + keep_len - 1].range.end];
        out.push_str(keep_slice);
        oi = om + keep_len;
        ni = nm + keep_len;
        m_idx += keep_len;
    }
    Ok(out)
}

#[inline(never)]
fn parse_comment_chunks(
    part_path: &str,
    inner_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
) -> EditResult<Vec<CommentChunk>> {
    let mut elems: Vec<(Range<usize>, Vec<String>)> = Vec::new();
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_ids: Vec<String> = Vec::new();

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
            Kind::Start => {
                if depth == 0 {
                    elem_start = start;
                    elem_ids.clear();
                }
                let (qname, _) = xml_scan::split_name(body);
                if matches!(
                    local(qname),
                    "commentRangeStart" | "commentRangeEnd" | "commentReference"
                ) && let Some((raw_id, _)) = find_attr(body, body_start, qname.len(), "id")
                {
                    elem_ids.push(decode_xml_attr(raw_id).into_owned());
                }
                depth += 1;
            }
            Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let cid = if matches!(
                    local(qname),
                    "commentRangeStart" | "commentRangeEnd" | "commentReference"
                ) {
                    find_attr(body, body_start, qname.len(), "id")
                        .map(|(raw_id, _)| decode_xml_attr(raw_id).into_owned())
                } else {
                    None
                };
                if depth == 0 {
                    let ids_here = cid.into_iter().collect();
                    elems.push((start..end, ids_here));
                } else if let Some(id) = cid {
                    elem_ids.push(id);
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    elems.push((elem_start..end, std::mem::take(&mut elem_ids)));
                }
            }
            _ => {}
        }
    }

    let mut spans_by_id: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (idx, (_, cids)) in elems.iter().enumerate() {
        for cid in cids {
            spans_by_id
                .entry(cid.clone())
                .and_modify(|span| span.1 = idx)
                .or_insert((idx, idx));
        }
    }

    let mut intervals: Vec<(usize, usize)> = spans_by_id.into_values().collect();
    intervals.sort_cold();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (lo, hi) in intervals {
        if let Some(last) = merged.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
        } else {
            merged.push((lo, hi));
        }
    }

    let mut chunks = Vec::with_capacity(elems.len());
    let mut m_pos = 0usize;
    let mut i = 0usize;
    while i < elems.len() {
        let (end_idx, has_comment) = if m_pos < merged.len() && merged[m_pos].0 == i {
            let hi = merged[m_pos].1;
            m_pos += 1;
            (hi, true)
        } else {
            (i, false)
        };
        let range = elems[i].0.start..elems[end_idx].0.end;
        let key = canonical_chunk_digest(part_path, &inner_xml[range.clone()], rels, pkg)?;
        chunks.push(CommentChunk {
            range,
            key,
            has_comment,
        });
        i = end_idx + 1;
    }
    Ok(chunks)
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
                        let rid = find_attr(body, body_start, qname.len(), "id")
                            .map(|(v, _)| decode_xml_attr(v));
                        let anchor = find_attr(body, body_start, qname.len(), "anchor")
                            .map(|(v, _)| decode_xml_attr(v));
                        out.push_str("<hyperlink ");
                        if let Some((target, external)) = rid
                            .as_deref()
                            .and_then(|id| rels.hyperlink_target(part_path, id))
                        {
                            out.push_str(if external { "ext:" } else { "int:" });
                            out.push_str(&target);
                        }
                        if let Some(a) = anchor {
                            out.push('#');
                            out.push_str(&a);
                        }
                        out.push('>');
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
                    } else {
                        append_canonical_tag(
                            &mut out,
                            loc,
                            body,
                            qname.len(),
                            &["paraId", "textId"],
                            &["rsid"],
                        );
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
