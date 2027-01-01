mod comment_emit;
mod comment_inline;
mod comment_story;
mod comments;
mod containers;
mod inspect;
mod media;
mod numbering;
mod plan;
mod render;
mod rich;
mod rich_atoms;
mod scan_para;

use std::ops::Range;

use weavon_archive::opc::rels_part_for;
use weavon_archive::zip::ArchiveLimits;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;

use super::attribution::Attribution;
use super::error::{DocxEditError, EditResult};
use super::index::{FreshIds, FreshParaIds, Package};
use super::output::{Budget, Sink};
use super::publish::{DocxEditOutput, Origin, PartEdit, publish};
use super::runs::{Cuts, InsertText, Markup, Runs, groups};
use comment_story::{StoryCommentPlan, plan_story_comments, verify_diff_comment_invariants};
use comments::CommentBinder;
use inspect::{ParaMeta, PartInspection, inspect_part, patch_err_cold, patch_err_parts};
use media::MediaBinder;
use numbering::{NumberingBinder, NumberingIndex};
use plan::{
    ContainerCtx, ParaAction, PendingInsert, PlainCut, PlainParaInput, collect_plain_para_cuts,
    plan_container, verify_plain_modifiable_pair, verify_rich_modifiable_pair,
};
use render::{
    VecSink, render_deleted_paragraph, render_filled_empty_paragraph, render_inserted_paragraph,
    render_ppr_only_change,
};
use rich::render_rich_modified_paragraph;

/// Options for [`diff_docx`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocxDiffOptions {
    /// The author and timestamp written on generated `<w:ins>` and `<w:del>` revisions.
    pub attribution: Attribution,
    /// When `true`, changed paragraphs emit word-level tracked edits instead of one full span.
    pub word_level: bool,
}

impl DocxDiffOptions {
    /// Creates options for a tracked Word comparison attributed to `attribution`.
    pub fn new(attribution: Attribution) -> Self {
        Self {
            attribution,
            word_level: true,
        }
    }

    /// Sets whether changed paragraphs are diffed at word granularity.
    #[must_use]
    pub fn with_word_level(mut self, word_level: bool) -> Self {
        self.word_level = word_level;
        self
    }
}

/// Compares `old_bytes` against `new_bytes` and patches `old_bytes` in place
/// with OOXML tracked changes (`<w:del>` and `<w:ins>`), keeping every
/// untouched OPC part byte-for-byte identical.
///
/// # Errors
///
/// Returns an error without writing output when either package is invalid,
/// when a text part is added or removed, when table or container structure
/// changes, or when a change overlaps an existing tracked revision, comment
/// range, or complex Word field.
pub fn diff_docx(
    old_bytes: &[u8],
    new_bytes: &[u8],
    source_id: &str,
    options: &DocxDiffOptions,
    limits: ArchiveLimits,
) -> Result<DocxEditOutput, DocxEditError> {
    diff_docx_inner(old_bytes, new_bytes, source_id, options, limits).map_err(|err| *err)
}

fn diff_docx_inner(
    old_bytes: &[u8],
    new_bytes: &[u8],
    source_id: &str,
    options: &DocxDiffOptions,
    limits: ArchiveLimits,
) -> EditResult<DocxEditOutput> {
    let mut old_pkg = Package::open(old_bytes, source_id, limits)?;
    if old_bytes == new_bytes {
        return publish(old_pkg.source, &old_pkg.index.revision, Vec::new(), limits);
    }
    let mut new_pkg = Package::open(new_bytes, source_id, limits)?;
    old_pkg.load_unlinked_text_parts()?;
    new_pkg.load_unlinked_text_parts()?;

    let mut pairs = Vec::with_capacity(old_pkg.parts.len());
    let mut matched_new = vec![false; new_pkg.parts.len()];
    for (old_idx, part) in old_pkg.parts.iter().enumerate() {
        let Some(new_idx) = new_pkg
            .parts
            .iter()
            .position(|p| p.path.eq_ignore_ascii_case(&part.path))
        else {
            return Err(patch_err_parts(
                &part.path,
                &[
                    "part ",
                    &part.path,
                    crate::cold::get(crate::cold::DIFF_REMOVED_PART),
                ],
            ));
        };
        matched_new[new_idx] = true;
        pairs.push((old_idx, new_idx));
    }
    for (new_idx, seen) in matched_new.into_iter().enumerate() {
        if !seen && let Some(part) = new_pkg.parts.get(new_idx) {
            return Err(patch_err_parts(
                &part.path,
                &[
                    "part ",
                    &part.path,
                    crate::cold::get(crate::cold::DIFF_ADDED_PART),
                ],
            ));
        }
    }

    let media_identical = media_entries_identical(&mut old_pkg, &mut new_pkg)?;

    let old_num_idx = NumberingIndex::load(&mut old_pkg, limits)?;
    let new_num_idx = NumberingIndex::load(&mut new_pkg, limits)?;
    let mut numbering = NumberingBinder::new(old_num_idx, new_num_idx);
    let numbering_identical = numbering.is_identical();
    let mut comments = CommentBinder::load(&mut old_pkg, &mut new_pkg)?;

    let mut unchanged_flags = Vec::with_capacity(pairs.len());
    let mut any_part_changed = false;
    for &(old_idx, new_idx) in &pairs {
        let part_path = old_pkg.parts[old_idx].path.clone();
        let same_bytes = old_pkg.parts[old_idx].bytes == new_pkg.parts[new_idx].bytes;
        let rels_path = rels_part_for(&part_path);
        let same_rels = old_pkg.read_entry(&rels_path)? == new_pkg.read_entry(&rels_path)?;
        let unchanged = same_bytes && same_rels && media_identical && numbering_identical;
        if !unchanged {
            any_part_changed = true;
        }
        unchanged_flags.push(unchanged);
    }

    let mut part_plans: Vec<PartPlan> = Vec::new();
    for (&(old_idx, new_idx), unchanged) in pairs.iter().zip(unchanged_flags) {
        if unchanged {
            let has_num_id = any_part_changed
                && old_pkg.parts[old_idx]
                    .bytes
                    .windows(5)
                    .any(|w| w == b"numId");
            if !has_num_id {
                continue;
            }
        }
        let old_insp = inspect_part(&mut old_pkg, old_idx, numbering.old())?;
        let new_insp = inspect_part(&mut new_pkg, new_idx, numbering.new_idx())?;
        if old_insp.skeleton != new_insp.skeleton
            || old_insp.containers.len() != new_insp.containers.len()
        {
            let part_path = &old_pkg.parts[old_idx].path;
            return Err(patch_err_parts(
                part_path,
                &[
                    crate::cold::get(crate::cold::DIFF_STRUCTURAL_LAYOUT),
                    " ",
                    part_path,
                ],
            ));
        }
        part_plans.push(plan_part(
            &old_pkg, &new_pkg, old_idx, new_idx, old_insp, new_insp,
        )?);
    }

    let mut ids = old_pkg.fresh_ids();
    let mut para_ids = old_pkg.index.fresh_para_ids();
    let mut media = MediaBinder::new(&mut old_pkg, limits)?;

    resolve_numbering_across_parts(&mut part_plans, &mut numbering);

    struct PlannedPart {
        old_idx: usize,
        bytes: Vec<u8>,
        origins: Vec<Origin>,
    }
    let mut planned_parts: Vec<PlannedPart> = Vec::new();
    {
        let mut ctx = DiffCtx {
            old_pkg: &mut old_pkg,
            new_pkg: &mut new_pkg,
            options,
            ids: &mut ids,
            para_ids: &mut para_ids,
            media: &mut media,
            numbering: &mut numbering,
            comments: &mut comments,
        };
        for plan in part_plans {
            let old_idx = plan.old_idx;
            if let Some((bytes, origins)) = render_part(&mut ctx, plan)? {
                planned_parts.push(PlannedPart {
                    old_idx,
                    bytes,
                    origins,
                });
            }
        }
    }

    numbering.prepare_rels(&mut old_pkg, &mut media)?;
    comments.prepare_rels(&mut old_pkg, &mut media)?;

    let mut budget = Budget::new(limits);
    let mut edits = Vec::with_capacity(planned_parts.len() + 4);
    for planned in planned_parts {
        let part = old_pkg.parts.get(planned.old_idx).ok_or_else(|| {
            DocxEditError::verify_box(
                None,
                crate::cold::get(crate::cold::DIFF_MISSING_SOURCE_PART),
            )
        })?;
        let base = old_pkg.paragraphs(part);
        let mut out = budget.part(&part.path, &part.bytes);
        out.push(&planned.bytes)?;
        edits.push(PartEdit {
            path: part.path.clone(),
            kind: part.kind,
            source_bytes: Some(&part.bytes),
            base,
            bytes: out.into_bytes(),
            origins: planned.origins,
        });
    }
    edits.extend(numbering.into_edits(&old_pkg, &mut budget)?);
    comments.apply_to_edits(&old_pkg, &mut edits, &mut budget)?;
    verify_diff_comment_invariants(&old_pkg, &new_pkg, &edits)?;
    edits.extend(media.into_edits(&mut budget)?);
    publish(old_pkg.source, &old_pkg.index.revision, edits, limits)
}

fn sorted_media_names(pkg: &Package<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for name in pkg.entry_names() {
        if name.to_ascii_lowercase().starts_with("word/media/") {
            names.push(name);
        }
    }
    names.sort_cold();
    names
}

fn media_entries_identical(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
) -> EditResult<bool> {
    let old_media = sorted_media_names(old_pkg);
    let new_media = sorted_media_names(new_pkg);
    if old_media != new_media {
        return Ok(false);
    }
    for name in &old_media {
        if old_pkg.read_entry(name)? != new_pkg.read_entry(name)? {
            return Ok(false);
        }
    }
    Ok(true)
}

struct DiffCtx<'a, 'o, 'n> {
    old_pkg: &'a mut Package<'o>,
    new_pkg: &'a mut Package<'n>,
    options: &'a DocxDiffOptions,
    ids: &'a mut FreshIds,
    para_ids: &'a mut FreshParaIds,
    media: &'a mut MediaBinder,
    numbering: &'a mut NumberingBinder,
    comments: &'a mut CommentBinder,
}

struct PartPlan {
    old_idx: usize,
    new_idx: usize,
    old_part_path: String,
    old_insp: PartInspection,
    new_insp: PartInspection,
    old_texts: Vec<String>,
    new_texts: Vec<String>,
    old_nested: Vec<Vec<usize>>,
    new_nested: Vec<Vec<usize>>,
    retained: Vec<(usize, usize)>,
    actions: Vec<Option<ParaAction>>,
    inserts: Vec<PendingInsert>,
}

fn part_texts(pkg: &Package<'_>, idx: usize) -> Vec<String> {
    let paras = pkg.paragraphs(&pkg.parts[idx]);
    let mut out = Vec::with_capacity(paras.len());
    for p in paras {
        out.push(p.text.clone());
    }
    out
}

fn part_ranges(pkg: &Package<'_>, idx: usize) -> Vec<Range<usize>> {
    let paras = pkg.paragraphs(&pkg.parts[idx]);
    let mut out = Vec::with_capacity(paras.len());
    for p in paras {
        out.push(p.xml_range.clone());
    }
    out
}

fn build_nested(metas: &[ParaMeta]) -> Vec<Vec<usize>> {
    let mut nested: Vec<Vec<usize>> = vec![Vec::new(); metas.len()];
    for meta in metas {
        if let Some(parent) = meta.nested_in_para {
            nested[parent].push(meta.index);
        }
    }
    nested
}

#[inline(never)]
fn plan_part(
    old_pkg: &Package<'_>,
    new_pkg: &Package<'_>,
    old_idx: usize,
    new_idx: usize,
    old_insp: PartInspection,
    new_insp: PartInspection,
) -> EditResult<PartPlan> {
    let old_part_path = old_pkg.parts[old_idx].path.clone();
    let old_texts = part_texts(old_pkg, old_idx);
    let new_texts = part_texts(new_pkg, new_idx);
    let old_nested = build_nested(&old_insp.paragraphs);
    let new_nested = build_nested(&new_insp.paragraphs);

    let mut retained: Vec<(usize, usize)> = Vec::new();
    let mut actions: Vec<Option<ParaAction>> = vec![None; old_insp.paragraphs.len()];
    let mut inserts: Vec<PendingInsert> = Vec::new();

    let cctx = ContainerCtx {
        part_path: &old_part_path,
        old_metas: &old_insp.paragraphs,
        new_metas: &new_insp.paragraphs,
        old_texts: &old_texts,
        new_texts: &new_texts,
        old_nested: &old_nested,
        new_nested: &new_nested,
    };
    for (old_c, new_c) in old_insp.containers.iter().zip(&new_insp.containers) {
        plan_container(
            &cctx,
            old_c,
            new_c,
            &mut retained,
            &mut actions,
            &mut inserts,
        )?;
    }

    Ok(PartPlan {
        old_idx,
        new_idx,
        old_part_path,
        old_insp,
        new_insp,
        old_texts,
        new_texts,
        old_nested,
        new_nested,
        retained,
        actions,
        inserts,
    })
}

#[inline(never)]
fn resolve_numbering_across_parts(plans: &mut [PartPlan], numbering: &mut NumberingBinder) {
    let mut raw_votes: Vec<(&str, &str, bool)> = Vec::new();
    let mut active_new_ids: Vec<&str> = Vec::new();

    for plan in plans.iter() {
        for &(old_idx, new_idx) in &plan.retained {
            if let Some(new_id) = plan.new_insp.paragraphs[new_idx].style.num_id.as_deref() {
                active_new_ids.push(new_id);
                if let Some(old_id) = plan.old_insp.paragraphs[old_idx].style.num_id.as_deref() {
                    raw_votes.push((new_id, old_id, true));
                }
            }
        }
        for action in plan.actions.iter().flatten() {
            if let ParaAction::Modify { old_idx, new_idx } = *action
                && let Some(new_id) = plan.new_insp.paragraphs[new_idx].style.num_id.as_deref()
            {
                active_new_ids.push(new_id);
                if let Some(old_id) = plan.old_insp.paragraphs[old_idx].style.num_id.as_deref() {
                    raw_votes.push((new_id, old_id, false));
                }
            }
        }
        for ins in &plan.inserts {
            if let Some(new_id) = plan.new_insp.paragraphs[ins.new_idx]
                .style
                .num_id
                .as_deref()
            {
                active_new_ids.push(new_id);
            }
        }
    }

    active_new_ids.sort_cold();
    active_new_ids.dedup();
    raw_votes.sort_cold_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));
    let mut votes: Vec<(&str, &str, usize, usize)> = Vec::new();
    for (new_id, old_id, is_retained) in raw_votes {
        if let Some(last) = votes.last_mut()
            && last.0 == new_id
            && last.1 == old_id
        {
            if is_retained {
                last.2 += 1;
            } else {
                last.3 += 1;
            }
        } else {
            votes.push((
                new_id,
                old_id,
                usize::from(is_retained),
                usize::from(!is_retained),
            ));
        }
    }

    numbering.plan_bindings(&votes, &active_new_ids);

    for plan in plans.iter_mut() {
        for &(old_idx, new_idx) in &plan.retained {
            let old_num = plan.old_insp.paragraphs[old_idx].style.num_id.as_deref();
            let new_num = plan.new_insp.paragraphs[new_idx].style.num_id.as_deref();
            if numbering.num_id_changes(old_num, new_num) {
                plan.actions[old_idx] = Some(ParaAction::Modify { old_idx, new_idx });
            }
        }
    }
}

#[inline(never)]
fn render_part(
    ctx: &mut DiffCtx<'_, '_, '_>,
    mut plan: PartPlan,
) -> EditResult<Option<(Vec<u8>, Vec<Origin>)>> {
    if plan.actions.iter().all(Option::is_none) && plan.inserts.is_empty() {
        return Ok(None);
    }

    let mut story_comments = StoryCommentPlan::default();
    plan_story_comments(ctx, &mut plan, &mut story_comments)?;

    let rendered_inserts = render_pending_inserts(ctx, &plan, &mut story_comments)?;

    let ranges = part_ranges(ctx.old_pkg, plan.old_idx);
    let mut base_origins = Vec::with_capacity(ranges.len());
    for (at, p) in ctx
        .old_pkg
        .paragraphs(&ctx.old_pkg.parts[plan.old_idx])
        .iter()
        .enumerate()
    {
        base_origins.push(Origin {
            source_paragraph: Some(at),
            text_sha256: p.text_sha256,
        });
    }
    let new_ranges = part_ranges(ctx.new_pkg, plan.new_idx);
    let mut splices: Vec<(Range<usize>, Vec<u8>)> = Vec::new();

    apply_group_edits(
        ctx,
        &plan,
        &ranges,
        &new_ranges,
        &mut story_comments,
        &mut splices,
        &mut base_origins,
    )?;

    let old_part = &ctx.old_pkg.parts[plan.old_idx];
    assemble_patched_part(old_part, &ranges, splices, base_origins, rendered_inserts).map(Some)
}

fn render_pending_inserts(
    ctx: &mut DiffCtx<'_, '_, '_>,
    plan: &PartPlan,
    story_comments: &mut StoryCommentPlan,
) -> EditResult<Vec<(usize, String, Sha256Digest)>> {
    let mut rendered = Vec::with_capacity(plan.inserts.len());
    for ins in &plan.inserts {
        let new_meta = &plan.new_insp.paragraphs[ins.new_idx];
        let new_text = &plan.new_texts[ins.new_idx];
        if new_meta.has_sect_pr
            || new_meta.has_existing_revision
            || new_meta.has_complex_field
            || new_meta.has_complex_drawing
            || new_meta.has_ref_or_object
            || !plan.new_nested[ins.new_idx].is_empty()
        {
            return Err(patch_err_cold(
                &plan.old_part_path,
                crate::cold::DIFF_INS_UNSUPPORTED,
            ));
        }
        let xml = render_inserted_paragraph(
            ctx,
            plan.old_idx,
            plan.new_idx,
            ins.anchor_byte,
            new_meta,
            &mut story_comments.mapped_new_ids,
        )?;
        rendered.push((ins.anchor_byte, xml, Sha256Digest::of(new_text.as_bytes())));
    }
    Ok(rendered)
}

#[inline(never)]
fn apply_group_edits(
    ctx: &mut DiffCtx<'_, '_, '_>,
    plan: &PartPlan,
    ranges: &[Range<usize>],
    new_ranges: &[Range<usize>],
    story_comments: &mut StoryCommentPlan,
    splices: &mut Vec<(Range<usize>, Vec<u8>)>,
    base_origins: &mut [Origin],
) -> EditResult<()> {
    let old_metas = &plan.old_insp.paragraphs;
    let new_metas = &plan.new_insp.paragraphs;
    for group in groups(ranges) {
        if !group.paragraphs.clone().any(|i| plan.actions[i].is_some()) {
            continue;
        }
        let group_start = group.paragraphs.start;
        let outer_range = ranges[group_start].clone();
        if group.paragraphs.len() == 1
            && let Some(action) = plan.actions[group_start].as_ref()
            && let Some(bytes) =
                apply_single_para_action(ctx, plan, &group, action, story_comments, base_origins)?
        {
            splices.push((outer_range, bytes));
            continue;
        }

        let old_part = &ctx.old_pkg.parts[plan.old_idx];
        let new_part = &ctx.new_pkg.parts[plan.new_idx];
        let runs = Runs::read(&old_part.bytes, &old_part.path, &old_part.tree, &group)?;
        let mut owned_cuts: Vec<PlainCut> = Vec::new();
        for at in group.paragraphs.clone() {
            let Some(action) = plan.actions[at].as_ref() else {
                continue;
            };
            match action {
                ParaAction::Delete { .. } => {
                    return Err(patch_err_cold(&old_part.path, crate::cold::DIFF_DEL_NESTED));
                }
                ParaAction::Modify { old_idx, new_idx } => {
                    if story_comments.is_forced(*old_idx) {
                        return Err(patch_err_cold(
                            &old_part.path,
                            crate::cold::DIFF_COMMENT_NESTED,
                        ));
                    }
                    let old_meta = &old_metas[*old_idx];
                    let new_meta = &new_metas[*new_idx];
                    let num_changed = ctx.numbering.num_id_changes(
                        old_meta.style.num_id.as_deref(),
                        new_meta.style.num_id.as_deref(),
                    );
                    verify_plain_modifiable_pair(&old_part.path, old_meta, new_meta, num_changed)?;
                    let old_t = &plan.old_texts[*old_idx];
                    let new_t = &plan.new_texts[*new_idx];
                    if old_t == new_t {
                        continue;
                    }
                    if old_t.is_empty() {
                        return Err(patch_err_cold(
                            &old_part.path,
                            crate::cold::DIFF_INS_EMPTY_NESTED,
                        ));
                    }
                    let own = at - group_start;
                    collect_plain_para_cuts(
                        &PlainParaInput {
                            old_part,
                            new_part,
                            runs: &runs,
                            new_ranges,
                            own,
                            new_idx: *new_idx,
                            old_meta,
                            new_meta,
                            old_t,
                            new_t,
                            word_level: ctx.options.word_level,
                        },
                        &mut owned_cuts,
                    )?;
                    base_origins[*old_idx].text_sha256 = Sha256Digest::of(new_t.as_bytes());
                }
            }
        }
        if owned_cuts.is_empty() {
            continue;
        }
        let mut cuts = Vec::with_capacity(owned_cuts.len());
        for pc in &owned_cuts {
            let insert = if pc.run_xml.is_empty() {
                InsertText::Literal(pc.repl.as_str())
            } else {
                InsertText::RunXml {
                    text: pc.repl.as_str(),
                    xml: pc.run_xml.as_str(),
                }
            };
            let cut = runs
                .cut_with(pc.own, pc.span.clone(), insert)
                .ok_or_else(|| patch_err_cold(&old_part.path, crate::cold::DIFF_SPAN_SEGMENT))?;
            cuts.push(cut);
        }
        let cuts = Cuts::from(cuts);
        let mut sink = VecSink {
            source: &old_part.bytes,
            bytes: Vec::with_capacity(outer_range.len() + 128),
        };
        runs.write_marked(
            old_part,
            &cuts,
            Markup::Track(&ctx.options.attribution),
            ctx.ids,
            &mut sink,
        )?;
        splices.push((outer_range, sink.bytes));
    }
    Ok(())
}

#[inline(never)]
fn apply_single_para_action(
    ctx: &mut DiffCtx<'_, '_, '_>,
    plan: &PartPlan,
    group: &super::runs::Group,
    action: &ParaAction,
    story_comments: &mut StoryCommentPlan,
    base_origins: &mut [Origin],
) -> EditResult<Option<Vec<u8>>> {
    let old_part_path = &plan.old_part_path;
    let old_metas = &plan.old_insp.paragraphs;
    let new_metas = &plan.new_insp.paragraphs;
    match action {
        ParaAction::Delete { old_idx } => {
            let meta = &old_metas[*old_idx];
            if meta.has_sect_pr
                || meta.has_existing_revision
                || meta.has_comment_range
                || meta.has_complex_field
                || meta.has_complex_drawing
                || meta.has_ref_or_object
                || !plan.old_nested[*old_idx].is_empty()
            {
                return Err(patch_err_cold(
                    old_part_path,
                    crate::cold::DIFF_DEL_UNSUPPORTED,
                ));
            }
            let old_part = &ctx.old_pkg.parts[plan.old_idx];
            old_part
                .tree
                .check_review(meta.range.clone(), &old_part.path)?;
            let deleted = render_deleted_paragraph(
                old_part,
                meta,
                group,
                &plan.old_texts[*old_idx],
                &ctx.options.attribution,
                ctx.ids,
            )?;
            base_origins[*old_idx].text_sha256 = Sha256Digest::of(b"");
            Ok(Some(deleted.into_bytes()))
        }
        ParaAction::Modify { old_idx, new_idx } => {
            let old_meta = &old_metas[*old_idx];
            let new_meta = &new_metas[*new_idx];
            let num_changed = ctx.numbering.num_id_changes(
                old_meta.style.num_id.as_deref(),
                new_meta.style.num_id.as_deref(),
            );
            let ppr_changed = old_meta.ppr_digest != new_meta.ppr_digest || num_changed;
            let inline_changed = old_meta.inline_digest != new_meta.inline_digest;
            let rich_eligible = !old_meta.has_complex_field
                && !new_meta.has_complex_field
                && !old_meta.has_ref_or_object
                && !new_meta.has_ref_or_object
                && !old_meta.has_existing_revision
                && !new_meta.has_existing_revision
                && !old_meta.has_complex_drawing
                && !new_meta.has_complex_drawing;
            let ws_elem_changed = (old_meta.has_run_ws_elem || new_meta.has_run_ws_elem)
                && old_meta.ws_digest != new_meta.ws_digest;
            let forced_comment = story_comments.is_forced(*old_idx);
            let struct_changed = forced_comment
                || old_meta.inline_structure_digest != new_meta.inline_structure_digest
                || old_meta.comments != new_meta.comments
                || (inline_changed && plan.old_texts[*old_idx] == plan.new_texts[*new_idx])
                || (ws_elem_changed && rich_eligible);

            if ppr_changed && !inline_changed && !forced_comment {
                let updated =
                    render_ppr_only_change(ctx, plan.old_idx, plan.new_idx, old_meta, new_meta)?;
                return Ok(Some(updated.into_bytes()));
            }

            if ppr_changed || struct_changed {
                verify_rich_modifiable_pair(
                    old_part_path,
                    old_meta,
                    new_meta,
                    &plan.old_texts[*old_idx],
                    &plan.new_texts[*new_idx],
                )?;
                let updated = render_rich_modified_paragraph(
                    ctx,
                    plan.old_idx,
                    plan.new_idx,
                    old_meta,
                    new_meta,
                    story_comments,
                )?;
                base_origins[*old_idx].text_sha256 =
                    Sha256Digest::of(plan.new_texts[*new_idx].as_bytes());
                return Ok(Some(updated.into_bytes()));
            }

            if plan.old_texts[*old_idx].is_empty() && !plan.new_texts[*new_idx].is_empty() {
                verify_plain_modifiable_pair(old_part_path, old_meta, new_meta, num_changed)?;
                if !old_meta.field_ranges.is_empty() {
                    return Err(patch_err_cold(
                        old_part_path,
                        crate::cold::DIFF_OVERLAP_FIELD,
                    ));
                }
                let old_part = &ctx.old_pkg.parts[plan.old_idx];
                old_part
                    .tree
                    .check_review(old_meta.content.end..old_meta.content.end, &old_part.path)?;
                let updated = render_filled_empty_paragraph(
                    old_part,
                    old_meta,
                    &plan.new_texts[*new_idx],
                    &ctx.options.attribution,
                    ctx.ids,
                )?;
                base_origins[*old_idx].text_sha256 =
                    Sha256Digest::of(plan.new_texts[*new_idx].as_bytes());
                return Ok(Some(updated.into_bytes()));
            }
            Ok(None)
        }
    }
}

#[inline(never)]
fn assemble_patched_part(
    old_part: &super::index::PackagePart,
    ranges: &[Range<usize>],
    mut splices: Vec<(Range<usize>, Vec<u8>)>,
    base_origins: Vec<Origin>,
    rendered_inserts: Vec<(usize, String, Sha256Digest)>,
) -> EditResult<(Vec<u8>, Vec<Origin>)> {
    let mut inserts_by_before: Vec<Vec<(usize, Sha256Digest)>> = vec![Vec::new(); ranges.len() + 1];
    for (anchor_byte, xml, digest) in rendered_inserts {
        let slot = ranges
            .iter()
            .position(|r| r.start >= anchor_byte)
            .unwrap_or(ranges.len());
        splices.push((anchor_byte..anchor_byte, xml.into_bytes()));
        inserts_by_before[slot].push((anchor_byte, digest));
    }

    splices.sort_cold_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut final_bytes = Vec::with_capacity(old_part.bytes.len() + 512);
    let mut cursor = 0usize;
    for (range, replacement) in splices {
        if range.start < cursor {
            return Err(patch_err_cold(
                &old_part.path,
                crate::cold::DIFF_OVERLAP_XML,
            ));
        }
        final_bytes.extend_from_slice(&old_part.bytes[cursor..range.start]);
        final_bytes.extend_from_slice(&replacement);
        cursor = range.end;
    }
    final_bytes.extend_from_slice(&old_part.bytes[cursor..]);

    let mut final_origins = Vec::with_capacity(base_origins.len() + 8);
    for (idx, origin) in base_origins.into_iter().enumerate() {
        for &(_, digest) in &inserts_by_before[idx] {
            final_origins.push(Origin {
                source_paragraph: None,
                text_sha256: digest,
            });
        }
        final_origins.push(origin);
    }
    let trailing = &mut inserts_by_before[ranges.len()];
    trailing.sort_cold_by_key(|(anchor, _)| *anchor);
    for &(_, digest) in trailing.iter() {
        final_origins.push(Origin {
            source_paragraph: None,
            text_sha256: digest,
        });
    }

    Ok((final_bytes, final_origins))
}
