use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::ooxml::changed_span;

use super::super::error::{DocxEditError, EditResult};
use super::inspect::{Container, ParaMeta};

const MAX_LCS_CELLS: usize = 65_536;
const MAX_TOKEN_LCS_CELLS: usize = 16_384;

pub(super) enum ParaAction {
    Modify { old_idx: usize, new_idx: usize },
    Delete { old_idx: usize },
}

pub(super) struct PendingInsert {
    pub(super) anchor_byte: usize,
    pub(super) new_idx: usize,
}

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
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: paragraph style or numbering changed".to_owned(),
        ));
    }
    if old_meta.inline_structure_digest != new_meta.inline_structure_digest {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: inline structure changed in nested paragraph".to_owned(),
        ));
    }
    if old_meta.image_digests() != new_meta.image_digests()
        || old_meta.has_complex_drawing
        || new_meta.has_complex_drawing
    {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: inline drawing or image changed".to_owned(),
        ));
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
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: edit overlaps an existing tracked revision".to_owned(),
        ));
    }
    if old_meta.has_complex_field || new_meta.has_complex_field {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: edit overlaps a complex Word field".to_owned(),
        ));
    }
    if old_meta.has_complex_drawing
        || new_meta.has_complex_drawing
        || old_meta.has_ref_or_object
        || new_meta.has_ref_or_object
    {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: paragraph contains unsupported drawing, footnote, or object markup".to_owned(),
        ));
    }
    if old_meta.has_comment_range && old_text != new_text {
        let edited_in_place = old_meta.comments.iter().any(|oc| {
            let old_span = old_text.get(oc.start_text..oc.end_text).unwrap_or_default();
            new_meta.comments.iter().any(|nc| {
                nc.start_text == oc.start_text
                    && nc.digest == oc.digest
                    && new_text.get(nc.start_text..nc.end_text) != Some(old_span)
            })
        });
        if edited_in_place {
            return Err(DocxEditError::verify_owned(
                Some(path),
                "Cannot patch Word comparison: edit overlaps an existing comment range".to_owned(),
            ));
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
            return Err(DocxEditError::verify_owned(
                Some(path),
                "Cannot patch Word comparison: edit overlaps a Word field".to_owned(),
            ));
        }
    }
    for link in &meta.hyperlinks {
        let overlaps = xml_range.start < link.range.end && link.range.start < xml_range.end;
        let inside = link.range.start <= xml_range.start && xml_range.end <= link.range.end;
        if overlaps && !inside {
            return Err(DocxEditError::verify_owned(
                Some(path),
                "Cannot patch Word comparison: edit crosses a hyperlink boundary".to_owned(),
            ));
        }
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal Word diff planner passes read-only part slices and mutable collectors"
)]
pub(super) fn plan_container(
    part_path: &str,
    old_c: &Container,
    new_c: &Container,
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    old_nested: &BTreeMap<usize, Vec<usize>>,
    new_nested: &BTreeMap<usize, Vec<usize>>,
    retained: &mut Vec<(usize, usize)>,
    actions: &mut BTreeMap<usize, ParaAction>,
    inserts: &mut Vec<PendingInsert>,
) -> EditResult<()> {
    let old_ids = &old_c.paragraphs;
    let new_ids = &new_c.paragraphs;

    let same_para = |o: usize, n: usize| -> bool {
        let om = &old_metas[o];
        let nm = &new_metas[n];
        old_texts[o] == new_texts[n]
            && om.style == nm.style
            && om.ppr_digest == nm.ppr_digest
            && om.inline_digest == nm.inline_digest
            && om.image_digests() == nm.image_digests()
            && om.has_complex_drawing == nm.has_complex_drawing
            && nested_equal(
                o, n, old_nested, new_nested, old_texts, new_texts, old_metas, new_metas,
            )
    };

    let anchors = lcs_pairs(old_ids.len(), new_ids.len(), |i, j| {
        same_para(old_ids[i], new_ids[j])
    });

    let mut o_pos = 0usize;
    let mut n_pos = 0usize;
    for (o_anchor, n_anchor) in anchors
        .into_iter()
        .chain(std::iter::once((old_ids.len(), new_ids.len())))
    {
        let old_hunk = &old_ids[o_pos..o_anchor];
        let new_hunk = &new_ids[n_pos..n_anchor];
        let anchor_byte = if o_anchor < old_ids.len() {
            old_metas[old_ids[o_anchor]].range.start
        } else {
            old_c.insert_before
        };

        if !old_hunk.is_empty() || !new_hunk.is_empty() {
            let has_image_only = old_hunk
                .iter()
                .any(|&idx| old_texts[idx].is_empty() && !old_metas[idx].images.is_empty())
                || new_hunk
                    .iter()
                    .any(|&idx| new_texts[idx].is_empty() && !new_metas[idx].images.is_empty());
            if has_image_only {
                for &old_idx in old_hunk {
                    actions.insert(old_idx, ParaAction::Delete { old_idx });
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
                    plan_nested_pair(
                        part_path, old_idx, new_idx, old_nested, new_nested, old_metas, new_metas,
                        old_texts, new_texts, retained, actions,
                    )?;
                    actions.insert(old_idx, ParaAction::Modify { old_idx, new_idx });
                }
                for &old_idx in &old_hunk[paired..] {
                    actions.insert(old_idx, ParaAction::Delete { old_idx });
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
            if let (Some(ok), Some(nk)) = (old_nested.get(&old_idx), new_nested.get(&new_idx)) {
                for (&o, &n) in ok.iter().zip(nk) {
                    retained.push((o, n));
                }
            }
        }
        o_pos = o_anchor + 1;
        n_pos = n_anchor + 1;
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal Word diff planner passes read-only part slices and mutable collectors"
)]
fn nested_equal(
    old_parent: usize,
    new_parent: usize,
    old_nested: &BTreeMap<usize, Vec<usize>>,
    new_nested: &BTreeMap<usize, Vec<usize>>,
    old_texts: &[String],
    new_texts: &[String],
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
) -> bool {
    let o_kids = old_nested.get(&old_parent).map_or(&[][..], Vec::as_slice);
    let n_kids = new_nested.get(&new_parent).map_or(&[][..], Vec::as_slice);
    if o_kids.len() != n_kids.len() {
        return false;
    }
    o_kids.iter().zip(n_kids).all(|(&o, &n)| {
        old_texts[o] == new_texts[n]
            && old_metas[o].style == new_metas[n].style
            && old_metas[o].ppr_digest == new_metas[n].ppr_digest
            && old_metas[o].inline_digest == new_metas[n].inline_digest
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal Word diff planner passes read-only part slices and mutable collectors"
)]
fn plan_nested_pair(
    part_path: &str,
    old_parent: usize,
    new_parent: usize,
    old_nested: &BTreeMap<usize, Vec<usize>>,
    new_nested: &BTreeMap<usize, Vec<usize>>,
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    retained: &mut Vec<(usize, usize)>,
    actions: &mut BTreeMap<usize, ParaAction>,
) -> EditResult<()> {
    let o_kids = old_nested.get(&old_parent).map_or(&[][..], Vec::as_slice);
    let n_kids = new_nested.get(&new_parent).map_or(&[][..], Vec::as_slice);
    if o_kids.len() != n_kids.len() {
        return Err(DocxEditError::verify_owned(
            Some(part_path),
            "Cannot patch Word comparison: nested text box paragraph structure changed".to_owned(),
        ));
    }
    for (&o, &n) in o_kids.iter().zip(n_kids) {
        if old_texts[o] != new_texts[n]
            || old_metas[o].style != new_metas[n].style
            || old_metas[o].ppr_digest != new_metas[n].ppr_digest
            || old_metas[o].inline_digest != new_metas[n].inline_digest
        {
            actions.insert(
                o,
                ParaAction::Modify {
                    old_idx: o,
                    new_idx: n,
                },
            );
        } else {
            retained.push((o, n));
        }
    }
    Ok(())
}

pub(super) fn lcs_pairs(
    n: usize,
    m: usize,
    eq: impl Fn(usize, usize) -> bool,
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

pub(super) fn diff_text(old: &str, new: &str, word_level: bool) -> Vec<(Range<usize>, String)> {
    if old == new {
        return Vec::new();
    }
    if !word_level {
        let (span, repl) = changed_span(old, new);
        return vec![(span, repl.to_owned())];
    }
    let old_toks = tokenize(old);
    let new_toks = tokenize(new);
    if old_toks.len().saturating_mul(new_toks.len()) > MAX_TOKEN_LCS_CELLS {
        let (span, repl) = changed_span(old, new);
        return vec![(span, repl.to_owned())];
    }
    let matches = lcs_pairs(old_toks.len(), new_toks.len(), |i, j| {
        old[old_toks[i].clone()] == new[new_toks[j].clone()]
    });
    let mut cuts = Vec::new();
    let mut oi = 0usize;
    let mut ni = 0usize;
    for (om, nm) in matches
        .into_iter()
        .chain(std::iter::once((old_toks.len(), new_toks.len())))
    {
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
            cuts.push((old_start..old_end, new[new_start..new_end].to_owned()));
        }
        oi = om + 1;
        ni = nm + 1;
    }
    cuts
}
