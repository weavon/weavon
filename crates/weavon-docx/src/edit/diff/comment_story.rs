use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::EditResult;
use super::super::index::{Package, PartKind};
use super::super::publish::PartEdit;
use super::DiffCtx;
use super::comment_emit::compute_preserved;
use super::comment_inline::{NodeSeq, build_seq_plan, parse_node_seq};
use super::inspect::{
    RelLookup, add_unique_str, comment_id_attr, has_str, local, patch_err_cold, slice_utf8,
};
use super::plan::ParaAction;
use super::render::split_paragraph;

#[derive(Default)]
pub(super) struct StoryCommentPlan {
    pub(super) unpreserved: Vec<String>,
    pub(super) mapped_new_ids: Vec<(String, String)>,
    forced_paragraphs: Vec<usize>,
}

impl StoryCommentPlan {
    pub(super) fn is_forced(&self, old_idx: usize) -> bool {
        self.forced_paragraphs.contains(&old_idx)
    }
}

#[inline(never)]
pub(super) fn plan_story_comments(
    ctx: &mut DiffCtx<'_, '_, '_>,
    plan: &mut super::PartPlan,
    story: &mut StoryCommentPlan,
) -> EditResult<()> {
    let old_part_idx = plan.old_idx;
    let new_part_idx = plan.new_idx;
    let old_metas = &plan.old_insp.paragraphs;
    let new_metas = &plan.new_insp.paragraphs;
    let any_touched = plan
        .inserts
        .iter()
        .any(|ins| new_metas[ins.new_idx].has_comment_range)
        || plan.actions.iter().flatten().any(|act| match *act {
            ParaAction::Delete { old_idx } => old_metas[old_idx].has_comment_range,
            ParaAction::Modify { old_idx, new_idx } => {
                old_metas[old_idx].has_comment_range || new_metas[new_idx].has_comment_range
            }
        });
    if !any_touched {
        return Ok(());
    }

    let part_path = &plan.old_part_path;
    for ins in &plan.inserts {
        let meta = &new_metas[ins.new_idx];
        if meta.has_comment_range {
            collect_para_ids(
                &ctx.new_pkg.parts[new_part_idx].bytes,
                meta.range.clone(),
                &mut story.unpreserved,
            );
        }
    }
    for act in plan.actions.iter().flatten() {
        if let ParaAction::Delete { old_idx } = *act {
            let meta = &old_metas[old_idx];
            if meta.has_comment_range {
                collect_para_ids(
                    &ctx.old_pkg.parts[old_part_idx].bytes,
                    meta.range.clone(),
                    &mut story.unpreserved,
                );
            }
        }
    }

    let old_rels = RelLookup::load(ctx.old_pkg, part_path)?;
    let new_rels = RelLookup::load(ctx.new_pkg, part_path)?;

    loop {
        let before = story.unpreserved.len();
        let mut promoted = false;

        for i in 0..plan.actions.len() {
            let Some(ParaAction::Modify { old_idx, new_idx }) = plan.actions[i] else {
                continue;
            };
            if !old_metas[old_idx].has_comment_range && !new_metas[new_idx].has_comment_range {
                continue;
            }
            let mut old_seq = parse_para_seq(
                ctx.old_pkg,
                old_part_idx,
                old_metas[old_idx].range.clone(),
                part_path,
                &old_rels,
            )?;
            let mut new_seq = parse_para_seq(
                ctx.new_pkg,
                new_part_idx,
                new_metas[new_idx].range.clone(),
                part_path,
                &new_rels,
            )?;
            let mut seq_plan = build_seq_plan(&mut old_seq, &mut new_seq, ctx.options.word_level);
            let preserved =
                compute_preserved(&mut seq_plan, &old_seq, &new_seq, &story.unpreserved);
            let mut all_ids = Vec::new();
            old_seq.collect_all_ids(&mut all_ids);
            new_seq.collect_all_ids(&mut all_ids);
            for id in all_ids {
                if !has_str(&preserved, &id) {
                    add_unique_str(&mut story.unpreserved, id);
                }
            }
        }

        for &(old_idx, new_idx) in &plan.retained {
            if plan.actions[old_idx].is_some()
                || (!old_metas[old_idx].has_comment_range && !new_metas[new_idx].has_comment_range)
            {
                continue;
            }
            let mut para_ids = Vec::new();
            collect_para_ids(
                &ctx.old_pkg.parts[old_part_idx].bytes,
                old_metas[old_idx].range.clone(),
                &mut para_ids,
            );
            collect_para_ids(
                &ctx.new_pkg.parts[new_part_idx].bytes,
                new_metas[new_idx].range.clone(),
                &mut para_ids,
            );
            if para_ids.iter().any(|id| has_str(&story.unpreserved, id)) {
                plan.actions[old_idx] = Some(ParaAction::Modify { old_idx, new_idx });
                if !story.forced_paragraphs.contains(&old_idx) {
                    story.forced_paragraphs.push(old_idx);
                }
                promoted = true;
            }
        }

        if story.unpreserved.len() == before && !promoted {
            break;
        }
    }
    Ok(())
}

fn parse_para_seq(
    pkg: &mut Package<'_>,
    part_idx: usize,
    range: Range<usize>,
    part_path: &str,
    rels: &RelLookup,
) -> EditResult<NodeSeq> {
    let raw = slice_utf8(&pkg.parts[part_idx].bytes, range, part_path)?.to_owned();
    let (_, _, inner, _) = split_paragraph(part_path, &raw)?;
    parse_node_seq(part_path, inner, rels, pkg)
}

fn for_each_comment_tag(
    bytes: &[u8],
    skip_rev: Option<&str>,
    def_only: bool,
    visit: &mut dyn FnMut(&str, String),
) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut scanner = Scanner::new(bytes);
    let mut depth = 0usize;
    let mut skip_depth: Option<usize> = None;
    while let Ok(token) = scanner.read() {
        let body = text.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if skip_depth.is_none() {
                    if skip_rev == Some(loc) {
                        if is_start {
                            skip_depth = Some(depth);
                        }
                    } else {
                        let matched = if def_only {
                            loc == "comment"
                        } else {
                            matches!(
                                loc,
                                "commentRangeStart" | "commentRangeEnd" | "commentReference"
                            )
                        };
                        if matched && let Some(id) = comment_id_attr(body, body_start, qname.len())
                        {
                            visit(loc, id);
                        }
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
                }
            }
            _ => {}
        }
    }
    true
}

fn collect_comment_tag_ids(bytes: &[u8], def_only: bool, out: &mut Vec<String>) {
    for_each_comment_tag(bytes, None, def_only, &mut |_, id| add_unique_str(out, id));
}

fn collect_para_ids(bytes: &[u8], range: Range<usize>, out: &mut Vec<String>) {
    if let Some(slice) = bytes.get(range) {
        collect_comment_tag_ids(slice, false, out);
    }
}

struct ProjectedMarkers {
    valid_order: bool,
    starts: Vec<String>,
    ends: Vec<String>,
    refs: Vec<String>,
}

impl ProjectedMarkers {
    fn is_balanced(&self) -> bool {
        self.valid_order && self.starts == self.ends && self.starts == self.refs
    }

    fn all_defined(&self, defs: &[String]) -> bool {
        [&self.starts, &self.ends, &self.refs]
            .iter()
            .all(|list| list.iter().all(|id| has_str(defs, id)))
    }
}

#[inline(never)]
fn scan_projected_markers(bytes: &[u8], skip_rev: Option<&str>) -> ProjectedMarkers {
    let mut starts: Vec<String> = Vec::new();
    let mut ends: Vec<String> = Vec::new();
    let mut refs: Vec<String> = Vec::new();
    let mut valid_order = true;
    if !for_each_comment_tag(bytes, skip_rev, false, &mut |loc, id| match loc {
        "commentRangeStart" => {
            if skip_rev.is_some() && has_str(&starts, &id) {
                valid_order = false;
            }
            starts.push(id);
        }
        "commentRangeEnd" => {
            if !has_str(&starts, &id) || (skip_rev.is_some() && has_str(&ends, &id)) {
                valid_order = false;
            }
            ends.push(id);
        }
        _ => refs.push(id),
    }) {
        valid_order = false;
    }
    starts.sort_cold();
    ends.sort_cold();
    refs.sort_cold();
    ProjectedMarkers {
        valid_order,
        starts,
        ends,
        refs,
    }
}

fn pkg_comment_defs(pkg: &Package<'_>) -> Vec<String> {
    let mut defs = Vec::new();
    if let Some(part) = pkg.parts.iter().find(|p| p.kind == PartKind::Comments) {
        collect_comment_tag_ids(&part.bytes, true, &mut defs);
    }
    defs
}

fn has_comment_marker_bytes(bytes: &[u8]) -> bool {
    bytes.windows(8).any(|w| w == b"commentR")
}

#[inline(never)]
pub(super) fn verify_diff_comment_invariants(
    old_pkg: &Package<'_>,
    new_pkg: &Package<'_>,
    edits: &[PartEdit<'_>],
) -> EditResult<()> {
    let is_story = |kind: PartKind| {
        !matches!(
            kind,
            PartKind::Comments | PartKind::Binary | PartKind::Other
        )
    };
    let any_comment_story = edits.iter().any(|edit| {
        is_story(edit.kind)
            && (has_comment_marker_bytes(&edit.bytes)
                || edit.source_bytes.is_some_and(has_comment_marker_bytes))
    });
    if !any_comment_story {
        return Ok(());
    }

    let old_defs = pkg_comment_defs(old_pkg);
    let new_defs = pkg_comment_defs(new_pkg);
    let final_defs = if let Some(e) = edits.iter().find(|e| e.kind == PartKind::Comments) {
        let mut defs = Vec::new();
        collect_comment_tag_ids(&e.bytes, true, &mut defs);
        defs
    } else {
        old_defs.clone()
    };

    for edit in edits {
        if !is_story(edit.kind) {
            continue;
        }
        let old_bytes = edit.source_bytes.unwrap_or_default();
        let new_bytes = new_pkg
            .parts
            .iter()
            .find(|p| p.path.eq_ignore_ascii_case(&edit.path))
            .map(|p| p.bytes.as_slice())
            .unwrap_or_default();
        if !has_comment_marker_bytes(&edit.bytes)
            && !has_comment_marker_bytes(old_bytes)
            && !has_comment_marker_bytes(new_bytes)
        {
            continue;
        }

        let old_rej = scan_projected_markers(old_bytes, Some("ins"));
        let new_acc = scan_projected_markers(new_bytes, Some("del"));
        let out_rej = scan_projected_markers(&edit.bytes, Some("ins"));
        let out_acc = scan_projected_markers(&edit.bytes, Some("del"));
        let out_all = scan_projected_markers(&edit.bytes, None);

        let rej_ok = !old_rej.is_balanced() || out_rej.is_balanced();
        let acc_ok = !new_acc.is_balanced() || out_acc.is_balanced();
        let all_ok = !(old_rej.is_balanced() && new_acc.is_balanced())
            || (out_all.starts == out_all.ends && out_all.starts == out_all.refs);
        let defs_ok = (!old_rej.all_defined(&old_defs) || out_rej.all_defined(&final_defs))
            && (!new_acc.all_defined(&new_defs) || out_acc.all_defined(&final_defs));

        if !rej_ok || !acc_ok || !all_ok || !defs_ok {
            return Err(patch_err_cold(
                &edit.path,
                crate::cold::DIFF_COMMENT_UNBALANCED,
            ));
        }
    }
    Ok(())
}
