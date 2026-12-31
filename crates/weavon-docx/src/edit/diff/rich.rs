use weavon_archive::xml::escape_xml_text;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::{DocxEditError, EditResult};
use super::super::index::{FreshIds, Package};
use super::super::output::{concat_parts, push_parts};
use super::super::scan::WordPrefix;
use super::comments::{CommentBinder, carry_missing_namespaces};
use super::inspect::{ParaMeta, RelLookup, local};
use super::media::MediaBinder;
use super::numbering::NumberingBinder;
use super::plan::lcs_pairs;
use super::render::{
    build_ppr_with_change, first_tag_name, remap_comment_ids, rewrite_inline_rels, split_paragraph,
};
use super::rich_atoms::{InlineAtom, parse_inline_atoms};

#[allow(
    clippy::too_many_arguments,
    reason = "diffs rich inline paragraph content (formatting, math, links, fields, comments) across both packages"
)]
pub(super) fn render_rich_modified_paragraph(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    word_level: bool,
    attribution: &Attribution,
    ids: &mut FreshIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
) -> EditResult<String> {
    let old_part_path = old_pkg.parts[old_part_idx].path.clone();
    let old_raw = std::str::from_utf8(
        old_pkg.parts[old_part_idx]
            .bytes
            .get(old_meta.range.clone())
            .unwrap_or_default(),
    )
    .map_err(|_| DocxEditError::verify_box(Some(&old_part_path), "old paragraph not UTF-8"))?
    .to_owned();
    let new_raw = std::str::from_utf8(
        new_pkg.parts[new_part_idx]
            .bytes
            .get(new_meta.range.clone())
            .unwrap_or_default(),
    )
    .map_err(|_| DocxEditError::verify_box(Some(&old_part_path), "new paragraph not UTF-8"))?
    .to_owned();

    let (old_open, old_ppr_xml, old_inner, old_close) = split_paragraph(&old_part_path, &old_raw)?;
    let (old_open, old_close): (String, String) = if old_close.is_empty() {
        let trimmed = old_open.trim_end();
        let prefix = trimmed.strip_suffix("/>").unwrap_or(trimmed);
        let p_name = first_tag_name(&old_raw).unwrap_or("w:p");
        (
            concat_parts(&[prefix, ">"]),
            concat_parts(&["</", p_name, ">"]),
        )
    } else {
        (old_open.to_owned(), old_close.to_owned())
    };
    let (_, _, new_inner, _) = split_paragraph(&old_part_path, &new_raw)?;
    let word = old_pkg.parts[old_part_idx]
        .tree
        .word_prefix(old_meta.range.start, "w");

    let ppr_out = if old_meta.ppr_digest == new_meta.ppr_digest {
        old_ppr_xml.to_owned()
    } else {
        build_ppr_with_change(
            &old_pkg.parts[old_part_idx],
            &new_pkg.parts[new_part_idx],
            old_meta,
            new_meta,
            old_ppr_xml,
            &word,
            attribution,
            ids,
            numbering,
        )?
    };

    let old_rels = RelLookup::load(old_pkg, &old_part_path)?;
    let new_rels = RelLookup::load(new_pkg, &old_part_path)?;
    let new_bindings: Vec<(String, String)> = new_pkg.parts[new_part_idx]
        .tree
        .bindings(new_meta.range.start)
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let old_bindings: Vec<(String, String)> = old_pkg.parts[old_part_idx]
        .tree
        .bindings(old_meta.range.start)
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let new_bind_refs: Vec<(&str, &str)> = new_bindings
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let old_bind_refs: Vec<(&str, &str)> = old_bindings
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let inner_out = if old_meta.has_comment_range || new_meta.has_comment_range {
        let deleted = wrap_inline_xml_tracked(
            &old_part_path,
            old_inner,
            "del",
            true,
            &word,
            attribution,
            ids,
        )?;
        let mut rewritten_new = rewrite_inline_rels(
            &old_part_path,
            new_inner,
            old_pkg,
            new_pkg,
            &new_rels,
            media,
        )?;
        if new_meta.has_comment_range {
            rewritten_new =
                remap_comment_ids(&old_part_path, &rewritten_new, old_pkg, comments, ids)?;
        }
        let inserted = wrap_inline_xml_tracked_with_ns(
            &old_part_path,
            &rewritten_new,
            "ins",
            false,
            &word,
            attribution,
            ids,
            &new_bind_refs,
            &old_bind_refs,
        )?;
        concat_parts(&[&deleted, &inserted])
    } else {
        let old_atoms =
            parse_inline_atoms(&old_part_path, old_inner, &old_rels, old_pkg, word_level)?;
        let new_atoms =
            parse_inline_atoms(&old_part_path, new_inner, &new_rels, new_pkg, word_level)?;
        diff_inline_atoms(
            &old_part_path,
            &old_atoms,
            &new_atoms,
            &word,
            attribution,
            ids,
            old_pkg,
            new_pkg,
            media,
            &new_bind_refs,
            &old_bind_refs,
        )?
    };

    Ok(concat_parts(&[&old_open, &ppr_out, &inner_out, &old_close]))
}

pub(super) fn wrap_inline_xml_tracked(
    path: &str,
    inner_xml: &str,
    tag: &str,
    convert_to_del_text: bool,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    wrap_inline_xml_tracked_with_ns(
        path,
        inner_xml,
        tag,
        convert_to_del_text,
        word,
        attribution,
        ids,
        &[],
        &[],
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "wraps top-level paragraph inline items in ECMA-376 valid tracked changes"
)]
pub(super) fn wrap_inline_xml_tracked_with_ns(
    path: &str,
    inner_xml: &str,
    tag: &str,
    convert_to_del_text: bool,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
) -> EditResult<String> {
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";
    let mut out = String::with_capacity(inner_xml.len() + 128);
    let mut run_batch = String::new();

    let flush_batch =
        |batch: &mut String, out: &mut String, ids: &mut FreshIds| -> EditResult<()> {
            if batch.is_empty() {
                return Ok(());
            }
            let id = ids.take()?;
            push_parts(out, &["<", &word.prefix, tag]);
            attribution.push_attributes(word, id, out);
            out.push('>');
            out.push_str(batch);
            push_parts(out, &["</", &word.prefix, tag, ">"]);
            batch.clear();
            Ok(())
        };

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
        let end = scanner.position();
        let body = inner_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    elem_start = start;
                    elem_open_end = end;
                    elem_local = local(qname);
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    let loc = local(qname);
                    let raw = &inner_xml[start..end];
                    let carried = carry_missing_namespaces(path, raw, new_bindings, old_bindings)?;
                    if matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr") {
                        flush_batch(&mut run_batch, &mut out, ids)?;
                        out.push_str(&carried);
                    } else {
                        run_batch.push_str(&carried);
                    }
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if matches!(elem_local, "hyperlink" | "fldSimple") {
                        flush_batch(&mut run_batch, &mut out, ids)?;
                        let open_raw = &inner_xml[elem_start..elem_open_end];
                        let child_raw = &inner_xml[elem_open_end..start];
                        let close_raw = &inner_xml[start..end];
                        let open_carried = carry_missing_namespaces(
                            path,
                            &concat_parts(&[open_raw, close_raw]),
                            new_bindings,
                            old_bindings,
                        )?;
                        let (open_part, close_part) = open_carried
                            .rsplit_once("</")
                            .map_or((open_carried.as_str(), ""), |(a, b)| {
                                (a, &open_carried[a.len()..a.len() + 2 + b.len()])
                            });
                        let inner_tracked = wrap_inline_xml_tracked_with_ns(
                            path,
                            child_raw,
                            tag,
                            convert_to_del_text,
                            word,
                            attribution,
                            ids,
                            new_bindings,
                            old_bindings,
                        )?;
                        push_parts(&mut out, &[open_part, &inner_tracked, close_part]);
                    } else {
                        let raw = &inner_xml[elem_start..end];
                        let carried =
                            carry_missing_namespaces(path, raw, new_bindings, old_bindings)?;
                        let transformed = if convert_to_del_text {
                            to_deleted_runs(path, &carried)?
                        } else {
                            carried
                        };
                        run_batch.push_str(&transformed);
                    }
                }
            }
            _ => {}
        }
    }
    flush_batch(&mut run_batch, &mut out, ids)?;
    Ok(out)
}

fn to_deleted_runs(path: &str, xml: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut math_depth = 0usize;
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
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
                let loc = local(qname);
                if matches!(loc, "oMath" | "oMathPara") && token.kind == Kind::Start {
                    math_depth += 1;
                    continue;
                }
                if math_depth == 0
                    && let Some(new_local) = deleted_run_local(loc)
                {
                    let prefix_len = qname.len() - loc.len();
                    let name_start = token.body.start;
                    let local_start = name_start + prefix_len;
                    out.push_str(&xml[cursor..local_start]);
                    out.push_str(new_local);
                    cursor = name_start + qname.len();
                }
            }
            Kind::End => {
                let qname = xml_scan::end_name(body);
                let loc = local(qname);
                if matches!(loc, "oMath" | "oMathPara") {
                    math_depth = math_depth.saturating_sub(1);
                    continue;
                }
                if math_depth == 0
                    && let Some(new_local) = deleted_run_local(loc)
                {
                    let prefix_len = qname.len() - loc.len();
                    let name_offset = body.find(qname).unwrap_or(0);
                    let local_start = token.body.start + name_offset + prefix_len;
                    out.push_str(&xml[cursor..local_start]);
                    out.push_str(new_local);
                    cursor = local_start + loc.len();
                }
            }
            _ => {}
        }
    }
    out.push_str(&xml[cursor..]);
    Ok(out)
}

fn deleted_run_local(loc: &str) -> Option<&'static str> {
    match loc {
        "t" => Some("delText"),
        "instrText" => Some("delInstrText"),
        _ => None,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders word-level and inline-level tracked changes across old and new inline atoms"
)]
fn diff_inline_atoms(
    part_path: &str,
    old_atoms: &[InlineAtom],
    new_atoms: &[InlineAtom],
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    media: &mut MediaBinder,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
) -> EditResult<String> {
    let matches = lcs_pairs(old_atoms.len(), new_atoms.len(), |i, j| {
        old_atoms[i].same(&new_atoms[j])
    });

    let mut out = String::with_capacity(256);
    let mut oi = 0usize;
    let mut ni = 0usize;
    let mut m_idx = 0usize;
    while m_idx <= matches.len() {
        let (om, nm) = if m_idx < matches.len() {
            matches[m_idx]
        } else {
            (old_atoms.len(), new_atoms.len())
        };
        if oi < om {
            emit_atom_hunk(
                part_path,
                &old_atoms[oi..om],
                AtomMode::Delete,
                word,
                attribution,
                ids,
                old_pkg,
                new_pkg,
                media,
                &[],
                &[],
                &mut out,
            )?;
        }
        if ni < nm {
            emit_atom_hunk(
                part_path,
                &new_atoms[ni..nm],
                AtomMode::Insert,
                word,
                attribution,
                ids,
                old_pkg,
                new_pkg,
                media,
                new_bindings,
                old_bindings,
                &mut out,
            )?;
        }
        if m_idx == matches.len() {
            break;
        }
        let keep_start = om;
        let mut keep_len = 1usize;
        while m_idx + keep_len < matches.len()
            && matches[m_idx + keep_len].0 == om + keep_len
            && matches[m_idx + keep_len].1 == nm + keep_len
        {
            keep_len += 1;
        }
        emit_atom_hunk(
            part_path,
            &old_atoms[keep_start..keep_start + keep_len],
            AtomMode::Keep,
            word,
            attribution,
            ids,
            old_pkg,
            new_pkg,
            media,
            &[],
            &[],
            &mut out,
        )?;
        oi = om + keep_len;
        ni = nm + keep_len;
        m_idx += keep_len;
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtomMode {
    Keep,
    Delete,
    Insert,
}

#[allow(
    clippy::too_many_arguments,
    reason = "emits coalesced runs, math, links, fields, and images for keep/del/ins hunks"
)]
fn emit_atom_hunk(
    part_path: &str,
    atoms: &[InlineAtom],
    mode: AtomMode,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    media: &mut MediaBinder,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
    out: &mut String,
) -> EditResult<()> {
    let tag = match mode {
        AtomMode::Keep => "",
        AtomMode::Delete => "del",
        AtomMode::Insert => "ins",
    };
    let mut run_batch = String::new();
    let mut idx = 0usize;

    while idx < atoms.len() {
        match &atoms[idx] {
            InlineAtom::Text { .. } | InlineAtom::Tab { .. } | InlineAtom::Br { .. } => {
                idx = emit_text_run_group(
                    part_path,
                    atoms,
                    idx,
                    mode,
                    word,
                    new_bindings,
                    old_bindings,
                    &mut run_batch,
                )?;
            }
            InlineAtom::Math { raw_xml, .. } => {
                if mode == AtomMode::Insert {
                    run_batch.push_str(&carry_missing_namespaces(
                        part_path,
                        raw_xml,
                        new_bindings,
                        old_bindings,
                    )?);
                } else {
                    run_batch.push_str(raw_xml);
                }
                idx += 1;
            }
            InlineAtom::Image {
                raw_xml,
                embed_val_range,
                target_path,
                digest,
            } => {
                if mode == AtomMode::Insert {
                    let rid =
                        media.bind_image(old_pkg, new_pkg, part_path, target_path, *digest)?;
                    let rewritten = concat_parts(&[
                        &raw_xml[..embed_val_range.start],
                        &rid,
                        &raw_xml[embed_val_range.end..],
                    ]);
                    run_batch.push_str(&carry_missing_namespaces(
                        part_path,
                        &rewritten,
                        new_bindings,
                        old_bindings,
                    )?);
                } else {
                    run_batch.push_str(raw_xml);
                }
                idx += 1;
            }
            InlineAtom::Hyperlink {
                open_tag,
                close_tag,
                rid_val_range,
                target,
                inner_xml,
                ..
            } => {
                flush_atom_batch(&mut run_batch, mode, tag, word, attribution, ids, out)?;
                let mut open = open_tag.clone();
                if mode == AtomMode::Insert
                    && let Some(range) = rid_val_range
                    && let Some(rid) = media.bind_hyperlink(old_pkg, part_path, target)?
                {
                    open = concat_parts(&[&open[..range.start], &rid, &open[range.end..]]);
                }
                emit_container_atom(
                    part_path,
                    open,
                    close_tag,
                    inner_xml,
                    mode,
                    word,
                    attribution,
                    ids,
                    new_bindings,
                    old_bindings,
                    out,
                )?;
                idx += 1;
            }
            InlineAtom::SimpleField {
                open_tag,
                close_tag,
                inner_xml,
                ..
            } => {
                flush_atom_batch(&mut run_batch, mode, tag, word, attribution, ids, out)?;
                emit_container_atom(
                    part_path,
                    open_tag.clone(),
                    close_tag,
                    inner_xml,
                    mode,
                    word,
                    attribution,
                    ids,
                    new_bindings,
                    old_bindings,
                    out,
                )?;
                idx += 1;
            }
            InlineAtom::Bookmark { raw_xml } => {
                if mode == AtomMode::Keep {
                    flush_atom_batch(&mut run_batch, mode, tag, word, attribution, ids, out)?;
                    out.push_str(raw_xml);
                }
                idx += 1;
            }
        }
    }
    flush_atom_batch(&mut run_batch, mode, tag, word, attribution, ids, out)
}

fn flush_atom_batch(
    batch: &mut String,
    mode: AtomMode,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    out: &mut String,
) -> EditResult<()> {
    if batch.is_empty() {
        return Ok(());
    }
    if mode == AtomMode::Keep {
        out.push_str(batch);
    } else {
        let id = ids.take()?;
        push_parts(out, &["<", &word.prefix, tag]);
        attribution.push_attributes(word, id, out);
        out.push('>');
        out.push_str(batch);
        push_parts(out, &["</", &word.prefix, tag, ">"]);
    }
    batch.clear();
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "coalesces consecutive text/tab/break atoms sharing one run property key"
)]
fn emit_text_run_group(
    part_path: &str,
    atoms: &[InlineAtom],
    mut idx: usize,
    mode: AtomMode,
    word: &WordPrefix,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
    run_batch: &mut String,
) -> EditResult<usize> {
    let (rpr_xml, group_key) = match &atoms[idx] {
        InlineAtom::Text {
            rpr_xml, rpr_key, ..
        }
        | InlineAtom::Tab { rpr_xml, rpr_key }
        | InlineAtom::Br {
            rpr_xml, rpr_key, ..
        } => (rpr_xml.as_str(), rpr_key.as_str()),
        _ => return Ok(idx),
    };
    let group_rpr = if mode == AtomMode::Insert && !rpr_xml.is_empty() {
        carry_missing_namespaces(part_path, rpr_xml, new_bindings, old_bindings)?
    } else {
        rpr_xml.to_owned()
    };
    push_parts(run_batch, &["<", &word.prefix, "r>", &group_rpr]);
    let mut text_acc = String::new();
    let flush_text = |acc: &mut String, dst: &mut String| {
        if acc.is_empty() {
            return;
        }
        let t_name = if mode == AtomMode::Delete {
            "delText"
        } else {
            "t"
        };
        let preserve = acc
            .chars()
            .next()
            .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
            || acc
                .chars()
                .next_back()
                .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
        let sp = if preserve {
            " xml:space=\"preserve\""
        } else {
            ""
        };
        push_parts(dst, &["<", &word.prefix, t_name, sp, ">"]);
        escape_xml_text(acc, dst);
        push_parts(dst, &["</", &word.prefix, t_name, ">"]);
        acc.clear();
    };
    while idx < atoms.len() {
        match &atoms[idx] {
            InlineAtom::Text {
                rpr_key: k, text, ..
            } if k == group_key => {
                text_acc.push_str(text);
                idx += 1;
            }
            InlineAtom::Tab { rpr_key: k, .. } if k == group_key => {
                flush_text(&mut text_acc, run_batch);
                push_parts(run_batch, &["<", &word.prefix, "tab/>"]);
                idx += 1;
            }
            InlineAtom::Br {
                rpr_key: k,
                raw_tag,
                ..
            } if k == group_key => {
                flush_text(&mut text_acc, run_batch);
                run_batch.push_str(raw_tag);
                idx += 1;
            }
            _ => break,
        }
    }
    flush_text(&mut text_acc, run_batch);
    push_parts(run_batch, &["</", &word.prefix, "r>"]);
    Ok(idx)
}

#[allow(
    clippy::too_many_arguments,
    reason = "emits hyperlink or simple-field wrapper with ECMA-376 tracked child markup"
)]
fn emit_container_atom(
    part_path: &str,
    mut open: String,
    close_tag: &str,
    inner_xml: &str,
    mode: AtomMode,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
    out: &mut String,
) -> EditResult<()> {
    if mode == AtomMode::Insert {
        let combined = carry_missing_namespaces(
            part_path,
            &concat_parts(&[&open, close_tag]),
            new_bindings,
            old_bindings,
        )?;
        if let Some((o, _)) = combined.rsplit_once("</") {
            open = o.to_owned();
        }
    }
    match mode {
        AtomMode::Keep => push_parts(out, &[&open, inner_xml, close_tag]),
        AtomMode::Delete => {
            let marked =
                wrap_inline_xml_tracked(part_path, inner_xml, "del", true, word, attribution, ids)?;
            push_parts(out, &[&open, &marked, close_tag]);
        }
        AtomMode::Insert => {
            let marked = wrap_inline_xml_tracked_with_ns(
                part_path,
                inner_xml,
                "ins",
                false,
                word,
                attribution,
                ids,
                new_bindings,
                old_bindings,
            )?;
            push_parts(out, &[&open, &marked, close_tag]);
        }
    }
    Ok(())
}
