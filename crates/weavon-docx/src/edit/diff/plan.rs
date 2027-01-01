use std::ops::Range;

use weavon_archive::ooxml::changed_span;

use super::super::error::EditResult;
use super::super::index::PackagePart;
use super::super::runs::{InsertText, Runs, groups};
use super::inspect::{Container, ParaMeta, patch_err_cold};

const MAX_LCS_CELLS: usize = 65_536;
const MAX_TOKEN_LCS_CELLS: usize = 16_384;

#[derive(Clone, Copy)]
pub(super) enum ParaAction {
    Modify { old_idx: usize, new_idx: usize },
    Delete { old_idx: usize },
}

pub(super) struct PendingInsert {
    pub(super) anchor_byte: usize,
    pub(super) new_idx: usize,
}

#[inline(never)]
pub(super) fn verify_plain_modifiable_pair(
    path: &str,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    num_id_changed: bool,
) -> EditResult<()> {
    if old_meta.style != new_meta.style
        || old_meta.ppr_digest != new_meta.ppr_digest
        || num_id_changed
    {
        return Err(patch_err_cold(path, crate::cold::DIFF_STYLE_NUM_CHANGED));
    }
    if old_meta.inline_structure_digest != new_meta.inline_structure_digest
        || old_meta.comments != new_meta.comments
    {
        return Err(patch_err_cold(path, crate::cold::DIFF_INLINE_STRUCT_NESTED));
    }
    if !old_meta.same_images(new_meta)
        || old_meta.has_complex_drawing
        || new_meta.has_complex_drawing
    {
        return Err(patch_err_cold(path, crate::cold::DIFF_DRAWING_CHANGED));
    }
    Ok(())
}

pub(super) fn verify_rich_modifiable_pair(
    path: &str,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    old_text: &str,
    new_text: &str,
) -> EditResult<()> {
    if old_meta.has_existing_revision || new_meta.has_existing_revision {
        return Err(patch_err_cold(path, crate::cold::DIFF_OVERLAP_REV));
    }
    if old_meta.has_complex_field || new_meta.has_complex_field {
        return Err(patch_err_cold(
            path,
            crate::cold::DIFF_OVERLAP_COMPLEX_FIELD,
        ));
    }
    if old_meta.has_complex_drawing
        || new_meta.has_complex_drawing
        || old_meta.has_ref_or_object
        || new_meta.has_ref_or_object
    {
        return Err(patch_err_cold(path, crate::cold::DIFF_UNSUPPORTED_MARKUP));
    }
    if old_meta.has_comment_range && old_text != new_text {
        let edited_in_place = old_meta.comments.iter().any(|oc| {
            let old_span = old_text.get(oc.start_text..oc.end_text).unwrap_or_default();
            new_meta.comments.iter().any(|nc| {
                nc.start_text == oc.start_text
                    && nc.id == oc.id
                    && new_text.get(nc.start_text..nc.end_text) != Some(old_span)
            })
        });
        if edited_in_place {
            return Err(patch_err_cold(path, crate::cold::DIFF_OVERLAP_COMMENT));
        }
    }
    Ok(())
}

pub(super) fn check_fields_and_hyperlinks(
    path: &str,
    meta: &ParaMeta,
    xml_range: &Range<usize>,
) -> EditResult<()> {
    for field in &meta.field_ranges {
        if xml_range.start < field.end && field.start < xml_range.end {
            return Err(patch_err_cold(path, crate::cold::DIFF_OVERLAP_FIELD));
        }
    }
    for link in &meta.hyperlinks {
        let overlaps = xml_range.start < link.range.end && link.range.start < xml_range.end;
        let inside = link.range.start <= xml_range.start && xml_range.end <= link.range.end;
        if overlaps && !inside {
            return Err(patch_err_cold(path, crate::cold::DIFF_CROSS_HYPERLINK));
        }
    }
    Ok(())
}

pub(super) struct ContainerCtx<'a> {
    pub(super) part_path: &'a str,
    pub(super) old_metas: &'a [ParaMeta],
    pub(super) new_metas: &'a [ParaMeta],
    pub(super) old_texts: &'a [String],
    pub(super) new_texts: &'a [String],
    pub(super) old_nested: &'a [Vec<usize>],
    pub(super) new_nested: &'a [Vec<usize>],
}

#[inline(never)]
pub(super) fn plan_container(
    cctx: &ContainerCtx<'_>,
    old_c: &Container,
    new_c: &Container,
    retained: &mut Vec<(usize, usize)>,
    actions: &mut [Option<ParaAction>],
    inserts: &mut Vec<PendingInsert>,
) -> EditResult<()> {
    let old_ids = &old_c.paragraphs;
    let new_ids = &new_c.paragraphs;

    let same_para = |o: usize, n: usize| -> bool {
        let om = &cctx.old_metas[o];
        let nm = &cctx.new_metas[n];
        cctx.old_texts[o] == cctx.new_texts[n]
            && om.style == nm.style
            && om.ppr_digest == nm.ppr_digest
            && om.inline_digest == nm.inline_digest
            && om.same_images(nm)
            && om.has_complex_drawing == nm.has_complex_drawing
            && nested_equal(cctx, o, n)
    };

    let anchors = lcs_pairs(old_ids.len(), new_ids.len(), &|i, j| {
        same_para(old_ids[i], new_ids[j])
    });

    let mut o_pos = 0usize;
    let mut n_pos = 0usize;
    for g in 0..=anchors.len() {
        let (o_anchor, n_anchor) = if g < anchors.len() {
            anchors[g]
        } else {
            (old_ids.len(), new_ids.len())
        };
        let old_hunk = &old_ids[o_pos..o_anchor];
        let new_hunk = &new_ids[n_pos..n_anchor];
        let anchor_byte = if o_anchor < old_ids.len() {
            cctx.old_metas[old_ids[o_anchor]].range.start
        } else {
            old_c.insert_before
        };

        if !old_hunk.is_empty() || !new_hunk.is_empty() {
            let mut has_image_only = false;
            for &idx in old_hunk {
                if cctx.old_texts[idx].is_empty() && !cctx.old_metas[idx].images.is_empty() {
                    has_image_only = true;
                }
            }
            for &idx in new_hunk {
                if cctx.new_texts[idx].is_empty() && !cctx.new_metas[idx].images.is_empty() {
                    has_image_only = true;
                }
            }
            if has_image_only {
                for &old_idx in old_hunk {
                    actions[old_idx] = Some(ParaAction::Delete { old_idx });
                }
                for &new_idx in new_hunk {
                    inserts.push(PendingInsert {
                        anchor_byte,
                        new_idx,
                    });
                }
            } else {
                let paired = old_hunk.len().min(new_hunk.len());
                for j in 0..paired {
                    let old_idx = old_hunk[j];
                    let new_idx = new_hunk[j];
                    plan_nested_pair(cctx, old_idx, new_idx, retained, actions)?;
                    actions[old_idx] = Some(ParaAction::Modify { old_idx, new_idx });
                }
                for &old_idx in &old_hunk[paired..] {
                    actions[old_idx] = Some(ParaAction::Delete { old_idx });
                }
                for &new_idx in &new_hunk[paired..] {
                    inserts.push(PendingInsert {
                        anchor_byte,
                        new_idx,
                    });
                }
            }
        }
        if o_anchor < old_ids.len() {
            let old_idx = old_ids[o_anchor];
            let new_idx = new_ids[n_anchor];
            retained.push((old_idx, new_idx));
            for (&o, &n) in cctx.old_nested[old_idx]
                .iter()
                .zip(&cctx.new_nested[new_idx])
            {
                retained.push((o, n));
            }
        }
        o_pos = o_anchor + 1;
        n_pos = n_anchor + 1;
    }
    Ok(())
}

fn nested_equal(cctx: &ContainerCtx<'_>, old_parent: usize, new_parent: usize) -> bool {
    let o_kids = cctx.old_nested[old_parent].as_slice();
    let n_kids = cctx.new_nested[new_parent].as_slice();
    if o_kids.len() != n_kids.len() {
        return false;
    }
    for i in 0..o_kids.len() {
        let (o, n) = (o_kids[i], n_kids[i]);
        if cctx.old_texts[o] != cctx.new_texts[n]
            || cctx.old_metas[o].style != cctx.new_metas[n].style
            || cctx.old_metas[o].ppr_digest != cctx.new_metas[n].ppr_digest
            || cctx.old_metas[o].inline_digest != cctx.new_metas[n].inline_digest
        {
            return false;
        }
    }
    true
}

fn plan_nested_pair(
    cctx: &ContainerCtx<'_>,
    old_parent: usize,
    new_parent: usize,
    retained: &mut Vec<(usize, usize)>,
    actions: &mut [Option<ParaAction>],
) -> EditResult<()> {
    let o_kids = cctx.old_nested[old_parent].as_slice();
    let n_kids = cctx.new_nested[new_parent].as_slice();
    if o_kids.len() != n_kids.len() {
        return Err(patch_err_cold(
            cctx.part_path,
            crate::cold::DIFF_NESTED_TBOX_STRUCT,
        ));
    }
    for (&o, &n) in o_kids.iter().zip(n_kids) {
        if cctx.old_texts[o] != cctx.new_texts[n]
            || cctx.old_metas[o].style != cctx.new_metas[n].style
            || cctx.old_metas[o].ppr_digest != cctx.new_metas[n].ppr_digest
            || cctx.old_metas[o].inline_digest != cctx.new_metas[n].inline_digest
        {
            actions[o] = Some(ParaAction::Modify {
                old_idx: o,
                new_idx: n,
            });
        } else {
            retained.push((o, n));
        }
    }
    Ok(())
}

#[inline(never)]
pub(super) fn lcs_pairs(
    n: usize,
    m: usize,
    eq: &dyn Fn(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let mut prefix = 0usize;
    while prefix < n && prefix < m && eq(prefix, prefix) {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while prefix + suffix < n && prefix + suffix < m && eq(n - 1 - suffix, m - 1 - suffix) {
        suffix += 1;
    }
    let mut out = Vec::with_capacity(prefix + suffix + 8);
    for i in 0..prefix {
        out.push((i, i));
    }
    let rn = n - prefix - suffix;
    let rm = m - prefix - suffix;
    if rn > 0 && rm > 0 && rn.saturating_mul(rm) <= MAX_LCS_CELLS {
        let cols = rm + 1;
        let mut dp = vec![0u32; (rn + 1) * cols];
        for i in (0..rn).rev() {
            for j in (0..rm).rev() {
                dp[i * cols + j] = if eq(prefix + i, prefix + j) {
                    dp[(i + 1) * cols + (j + 1)] + 1
                } else {
                    dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rn && j < rm {
            if eq(prefix + i, prefix + j) {
                out.push((prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    for k in 0..suffix {
        let oi = n - suffix + k;
        let ni = m - suffix + k;
        out.push((oi, ni));
    }
    out
}

#[inline(never)]
pub(super) fn tokenize(text: &str) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let kind = if ch.is_whitespace() {
            0u8
        } else if ch.is_alphanumeric() || ch == '_' {
            1u8
        } else {
            2u8
        };
        let mut end = start + ch.len_utf8();
        if kind != 2 {
            while let Some(&(next_at, next_ch)) = chars.peek() {
                let next_kind = if next_ch.is_whitespace() {
                    0u8
                } else if next_ch.is_alphanumeric() || next_ch == '_' {
                    1u8
                } else {
                    2u8
                };
                if next_kind != kind {
                    break;
                }
                end = next_at + next_ch.len_utf8();
                chars.next();
            }
        }
        tokens.push(start..end);
    }
    tokens
}

fn whole_text_span(old: &str, new: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let (old_span, repl) = changed_span(old, new);
    let new_start = old_span.start;
    vec![(old_span, new_start..new_start + repl.len())]
}

#[inline(never)]
pub(super) fn diff_text(
    old: &str,
    new: &str,
    word_level: bool,
) -> Vec<(Range<usize>, Range<usize>)> {
    if old == new {
        return Vec::new();
    }
    if !word_level {
        return whole_text_span(old, new);
    }
    let old_toks = tokenize(old);
    let new_toks = tokenize(new);
    if old_toks.len().saturating_mul(new_toks.len()) > MAX_TOKEN_LCS_CELLS {
        return whole_text_span(old, new);
    }
    let matches = lcs_pairs(old_toks.len(), new_toks.len(), &|i, j| {
        old[old_toks[i].clone()] == new[new_toks[j].clone()]
    });
    let mut cuts = Vec::new();
    let mut oi = 0usize;
    let mut ni = 0usize;
    for g in 0..=matches.len() {
        let (om, nm) = if g < matches.len() {
            matches[g]
        } else {
            (old_toks.len(), new_toks.len())
        };
        if oi < om || ni < nm {
            let old_start = if oi < old_toks.len() {
                old_toks[oi].start
            } else {
                old.len()
            };
            let old_end = if om > oi {
                old_toks[om - 1].end
            } else {
                old_start
            };
            let new_start = if ni < new_toks.len() {
                new_toks[ni].start
            } else {
                new.len()
            };
            let new_end = if nm > ni {
                new_toks[nm - 1].end
            } else {
                new_start
            };
            cuts.push((old_start..old_end, new_start..new_end));
        }
        oi = om + 1;
        ni = nm + 1;
    }
    cuts
}

pub(super) struct PlainParaInput<'a> {
    pub(super) old_part: &'a PackagePart,
    pub(super) new_part: &'a PackagePart,
    pub(super) runs: &'a Runs,
    pub(super) new_ranges: &'a [Range<usize>],
    pub(super) own: usize,
    pub(super) new_idx: usize,
    pub(super) old_meta: &'a ParaMeta,
    pub(super) new_meta: &'a ParaMeta,
    pub(super) old_t: &'a str,
    pub(super) new_t: &'a str,
    pub(super) word_level: bool,
}

pub(super) struct PlainCut {
    pub(super) own: usize,
    pub(super) span: Range<usize>,
    pub(super) repl: String,
    pub(super) run_xml: String,
}

fn load_new_runs(
    new_part: &PackagePart,
    new_ranges: &[Range<usize>],
    new_idx: usize,
    cache: &mut Option<(Runs, usize)>,
) -> EditResult<()> {
    if cache.is_some() {
        return Ok(());
    }
    for ng in groups(new_ranges) {
        if ng.paragraphs.contains(&new_idx) {
            let own_new = new_idx - ng.paragraphs.start;
            let nr = Runs::read(&new_part.bytes, &new_part.path, &new_part.tree, &ng)?;
            *cache = Some((nr, own_new));
            break;
        }
    }
    Ok(())
}

#[inline(never)]
pub(super) fn collect_plain_para_cuts(
    input: &PlainParaInput<'_>,
    owned_cuts: &mut Vec<PlainCut>,
) -> EditResult<()> {
    let PlainParaInput {
        old_part,
        new_part,
        runs,
        new_ranges,
        own,
        new_idx,
        old_meta,
        new_meta,
        old_t,
        new_t,
        word_level,
    } = *input;
    let mut new_runs_cache: Option<(Runs, usize)> = None;
    let word_prefix = old_part.tree.word_prefix(old_meta.range.start, "w").prefix;
    let text_cuts = diff_text(old_t, new_t, word_level);
    if (old_meta.has_run_ws_elem || new_meta.has_run_ws_elem)
        && old_meta.ws_digest != new_meta.ws_digest
    {
        load_new_runs(new_part, new_ranges, new_idx, &mut new_runs_cache)?;
        if let Some((nr, own_new)) = new_runs_cache.as_ref() {
            let mut oc = 0usize;
            let mut nc = 0usize;
            for i in 0..=text_cuts.len() {
                let (o_start, o_end, n_start, n_end) = if i < text_cuts.len() {
                    let (ref os, ref ns) = text_cuts[i];
                    (os.start, os.end, ns.start, ns.end)
                } else {
                    (old_t.len(), old_t.len(), new_t.len(), new_t.len())
                };
                if oc < o_start
                    && old_t[oc..o_start].contains(['\n', '\t'])
                    && runs.ws_kinds_in_span(&old_part.bytes, own, oc..o_start)
                        != nr.ws_kinds_in_span(&new_part.bytes, *own_new, nc..n_start)
                {
                    return Err(patch_err_cold(
                        &old_part.path,
                        crate::cold::DIFF_WS_PROTECTED,
                    ));
                }
                oc = o_end;
                nc = n_end;
            }
        }
    }
    for (span, new_span) in text_cuts {
        let repl = &new_t[new_span.clone()];
        let cut = runs
            .cut_with(own, span.clone(), InsertText::Literal(repl))
            .ok_or_else(|| patch_err_cold(&old_part.path, crate::cold::DIFF_SPAN_NESTED))?;
        let xml_range = runs
            .xml_range(&cut)
            .ok_or_else(|| patch_err_cold(&old_part.path, crate::cold::DIFF_SPAN_NO_XML))?;
        old_part
            .tree
            .check_review(xml_range.clone(), &old_part.path)?;
        check_fields_and_hyperlinks(&old_part.path, old_meta, &xml_range)?;
        let run_xml = if new_meta.has_run_ws_elem && repl.contains(['\n', '\t']) {
            load_new_runs(new_part, new_ranges, new_idx, &mut new_runs_cache)?;
            new_runs_cache
                .as_ref()
                .and_then(|(nr, own_new)| {
                    nr.render_run_children(&new_part.bytes, *own_new, new_span, &word_prefix)
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        owned_cuts.push(PlainCut {
            own,
            span,
            repl: repl.to_owned(),
            run_xml,
        });
    }
    Ok(())
}
