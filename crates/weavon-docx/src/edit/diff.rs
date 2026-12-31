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

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use weavon_archive::opc::rels_part_for;
use weavon_archive::zip::ArchiveLimits;
use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;

use super::attribution::Attribution;
use super::error::{DocxEditError, EditResult};
use super::index::{FreshIds, FreshParaIds, Package};
use super::output::{Budget, Sink, concat_parts};
use super::publish::{DocxEditOutput, Origin, PartEdit, publish};
use super::runs::{Cuts, Markup, Runs, groups};
use comments::CommentBinder;
use inspect::{ParaMeta, PartInspection, inspect_part};
use media::MediaBinder;
use numbering::{NumberingBinder, NumberingIndex};
use plan::{
    ParaAction, PendingInsert, check_fields_and_hyperlinks, diff_text, plan_container,
    verify_plain_modifiable_pair, verify_rich_modifiable_pair,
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

    let mut new_by_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, part) in new_pkg.parts.iter().enumerate() {
        new_by_key.insert(part.path.to_ascii_lowercase(), idx);
    }
    let mut pairs = Vec::with_capacity(old_pkg.parts.len());
    let mut matched_new = vec![false; new_pkg.parts.len()];
    for (old_idx, part) in old_pkg.parts.iter().enumerate() {
        let key = part.path.to_ascii_lowercase();
        let Some(&new_idx) = new_by_key.get(&key) else {
            return Err(DocxEditError::verify_owned(
                Some(&part.path),
                concat_parts(&[
                    "Cannot patch Word comparison: part ",
                    &part.path,
                    " was removed in the new document",
                ]),
            ));
        };
        if let Some(slot) = matched_new.get_mut(new_idx) {
            *slot = true;
        }
        pairs.push((old_idx, new_idx));
    }
    for (new_idx, seen) in matched_new.into_iter().enumerate() {
        if !seen && let Some(part) = new_pkg.parts.get(new_idx) {
            return Err(DocxEditError::verify_owned(
                Some(&part.path),
                concat_parts(&[
                    "Cannot patch Word comparison: part ",
                    &part.path,
                    " was added in the new document",
                ]),
            ));
        }
    }

    let media_identical = media_entries_identical(&mut old_pkg, &mut new_pkg)?;

    let old_num_idx = NumberingIndex::load(&mut old_pkg)?;
    let new_num_idx = NumberingIndex::load(&mut new_pkg)?;
    let mut numbering = NumberingBinder::new(old_num_idx, new_num_idx);
    let numbering_identical = numbering.is_identical();
    let mut comments = CommentBinder::load(&mut old_pkg, &mut new_pkg)?;

    let mut part_states = Vec::with_capacity(pairs.len());
    let mut any_part_changed = false;
    for &(old_idx, new_idx) in &pairs {
        let part_path = old_pkg
            .parts
            .get(old_idx)
            .map(|part| part.path.clone())
            .unwrap_or_default();
        let same_bytes = old_pkg
            .parts
            .get(old_idx)
            .zip(new_pkg.parts.get(new_idx))
            .is_some_and(|(a, b)| a.bytes == b.bytes);
        let rels_path = rels_part_for(&part_path);
        let same_rels = old_pkg.read_entry(&rels_path)? == new_pkg.read_entry(&rels_path)?;
        let unchanged = same_bytes && same_rels && media_identical && numbering_identical;
        if !unchanged {
            any_part_changed = true;
        }
        part_states.push((part_path, unchanged));
    }

    let mut inspections = Vec::with_capacity(pairs.len());
    for (&(old_idx, new_idx), (part_path, unchanged)) in pairs.iter().zip(part_states) {
        if unchanged {
            let has_num_id = any_part_changed
                && old_pkg
                    .parts
                    .get(old_idx)
                    .is_some_and(|part| part.bytes.windows(5).any(|w| w == b"numId"));
            if !has_num_id {
                inspections.push(None);
                continue;
            }
        }
        let old_insp = inspect_part(&mut old_pkg, old_idx, numbering.old(), &comments, true)?;
        let new_insp = inspect_part(
            &mut new_pkg,
            new_idx,
            numbering.new_idx(),
            &comments,
            unchanged,
        )?;
        if old_insp.skeleton != new_insp.skeleton
            || old_insp.containers.len() != new_insp.containers.len()
        {
            return Err(DocxEditError::verify_owned(
                Some(&part_path),
                concat_parts(&[
                    "Cannot patch Word comparison: structural layout (tables, entries, or sections) changed in ",
                    &part_path,
                ]),
            ));
        }
        inspections.push(Some((old_insp, new_insp)));
    }

    let mut ids = old_pkg.fresh_ids();
    let mut para_ids = old_pkg.index.fresh_para_ids();
    let mut media = MediaBinder::new(&mut old_pkg, limits)?;

    let mut part_plans: Vec<PartPlan> = Vec::new();
    for ((old_idx, new_idx), insp) in pairs.into_iter().zip(inspections) {
        let Some((old_insp, new_insp)) = insp else {
            continue;
        };
        part_plans.push(plan_part(
            &old_pkg, &new_pkg, old_idx, new_idx, old_insp, new_insp,
        )?);
    }

    resolve_numbering_across_parts(&mut part_plans, &mut numbering);

    struct PlannedPart {
        old_idx: usize,
        bytes: Vec<u8>,
        origins: Vec<Origin>,
    }
    let mut planned_parts: Vec<PlannedPart> = Vec::new();
    for plan in part_plans {
        let old_idx = plan.old_idx;
        if let Some((bytes, origins)) = render_part(
            &mut old_pkg,
            &mut new_pkg,
            plan,
            options,
            &mut ids,
            &mut para_ids,
            &mut media,
            &mut numbering,
            &mut comments,
        )? {
            planned_parts.push(PlannedPart {
                old_idx,
                bytes,
                origins,
            });
        }
    }

    numbering.prepare_rels(&mut old_pkg, &mut media)?;
    comments.prepare_rels(&mut old_pkg, &mut media)?;

    let mut budget = Budget::new(limits);
    let mut edits = Vec::with_capacity(planned_parts.len() + 4);
    for planned in planned_parts {
        let part = old_pkg
            .parts
            .get(planned.old_idx)
            .ok_or_else(|| DocxEditError::verify_box(None, "missing source part"))?;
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
    edits.extend(media.into_edits(&mut budget)?);
    publish(old_pkg.source, &old_pkg.index.revision, edits, limits)
}

fn media_entries_identical(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
) -> EditResult<bool> {
    let mut old_media: Vec<String> = old_pkg
        .entry_names()
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().starts_with("word/media/"))
        .collect();
    let mut new_media: Vec<String> = new_pkg
        .entry_names()
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().starts_with("word/media/"))
        .collect();
    old_media.sort_cold();
    new_media.sort_cold();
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

struct PartPlan {
    old_idx: usize,
    new_idx: usize,
    old_part_path: String,
    old_insp: PartInspection,
    new_insp: PartInspection,
    old_texts: Vec<String>,
    new_texts: Vec<String>,
    old_nested: BTreeMap<usize, Vec<usize>>,
    new_nested: BTreeMap<usize, Vec<usize>>,
    retained: Vec<(usize, usize)>,
    actions: BTreeMap<usize, ParaAction>,
    inserts: Vec<PendingInsert>,
}

fn plan_part(
    old_pkg: &Package<'_>,
    new_pkg: &Package<'_>,
    old_idx: usize,
    new_idx: usize,
    old_insp: PartInspection,
    new_insp: PartInspection,
) -> EditResult<PartPlan> {
    let old_part_path = old_pkg.parts[old_idx].path.clone();
    let old_texts: Vec<String> = old_pkg
        .paragraphs(&old_pkg.parts[old_idx])
        .iter()
        .map(|p| p.text.clone())
        .collect();
    let new_texts: Vec<String> = new_pkg
        .paragraphs(&new_pkg.parts[new_idx])
        .iter()
        .map(|p| p.text.clone())
        .collect();

    let mut old_nested: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for meta in &old_insp.paragraphs {
        if let Some(parent) = meta.nested_in_para {
            old_nested.entry(parent).or_default().push(meta.index);
        }
    }
    let mut new_nested: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for meta in &new_insp.paragraphs {
        if let Some(parent) = meta.nested_in_para {
            new_nested.entry(parent).or_default().push(meta.index);
        }
    }

    let mut retained: Vec<(usize, usize)> = Vec::new();
    let mut actions: BTreeMap<usize, ParaAction> = BTreeMap::new();
    let mut inserts: Vec<PendingInsert> = Vec::new();

    for (old_c, new_c) in old_insp.containers.iter().zip(&new_insp.containers) {
        plan_container(
            &old_part_path,
            old_c,
            new_c,
            &old_insp.paragraphs,
            &new_insp.paragraphs,
            &old_texts,
            &new_texts,
            &old_nested,
            &new_nested,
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

fn resolve_numbering_across_parts(plans: &mut [PartPlan], numbering: &mut NumberingBinder) {
    let mut retained_votes: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut modify_votes: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut active_new_ids: BTreeSet<String> = BTreeSet::new();

    for plan in plans.iter() {
        for &(old_idx, new_idx) in &plan.retained {
            if let Some(ref new_id) = plan.new_insp.paragraphs[new_idx].style.num_id {
                active_new_ids.insert(new_id.clone());
                if let Some(ref old_id) = plan.old_insp.paragraphs[old_idx].style.num_id {
                    *retained_votes
                        .entry((new_id.clone(), old_id.clone()))
                        .or_insert(0) += 1;
                }
            }
        }
        for action in plan.actions.values() {
            if let ParaAction::Modify { old_idx, new_idx } = *action
                && let Some(ref new_id) = plan.new_insp.paragraphs[new_idx].style.num_id
            {
                active_new_ids.insert(new_id.clone());
                if let Some(ref old_id) = plan.old_insp.paragraphs[old_idx].style.num_id {
                    *modify_votes
                        .entry((new_id.clone(), old_id.clone()))
                        .or_insert(0) += 1;
                }
            }
        }
        for ins in &plan.inserts {
            if let Some(ref new_id) = plan.new_insp.paragraphs[ins.new_idx].style.num_id {
                active_new_ids.insert(new_id.clone());
            }
        }
    }

    numbering.plan_bindings(&retained_votes, &modify_votes, &active_new_ids);

    for plan in plans.iter_mut() {
        for &(old_idx, new_idx) in &plan.retained {
            let old_num = plan.old_insp.paragraphs[old_idx].style.num_id.as_deref();
            let new_num = plan.new_insp.paragraphs[new_idx].style.num_id.as_deref();
            if numbering.num_id_changes(old_num, new_num) {
                plan.actions
                    .insert(old_idx, ParaAction::Modify { old_idx, new_idx });
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders one planned OOXML part across old and new packages using shared binders"
)]
fn render_part(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    plan: PartPlan,
    options: &DocxDiffOptions,
    ids: &mut FreshIds,
    para_ids: &mut FreshParaIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
) -> EditResult<Option<(Vec<u8>, Vec<Origin>)>> {
    if plan.actions.is_empty() && plan.inserts.is_empty() {
        return Ok(None);
    }

    let rendered_inserts = render_pending_inserts(
        old_pkg,
        new_pkg,
        plan.old_idx,
        plan.new_idx,
        &plan.old_part_path,
        &plan.new_insp.paragraphs,
        &plan.new_texts,
        &plan.new_nested,
        plan.inserts,
        &options.attribution,
        ids,
        para_ids,
        media,
        numbering,
        comments,
    )?;

    let (ranges, mut base_origins): (Vec<Range<usize>>, Vec<Origin>) = {
        let old_part = &old_pkg.parts[plan.old_idx];
        let old_paras = old_pkg.paragraphs(old_part);
        (
            old_paras.iter().map(|p| p.xml_range.clone()).collect(),
            old_paras
                .iter()
                .enumerate()
                .map(|(at, p)| Origin {
                    source_paragraph: Some(at),
                    text_sha256: p.text_sha256,
                })
                .collect(),
        )
    };
    let mut splices: Vec<(Range<usize>, Vec<u8>)> = Vec::new();

    apply_group_edits(
        old_pkg,
        new_pkg,
        plan.old_idx,
        plan.new_idx,
        &ranges,
        &plan.old_insp.paragraphs,
        &plan.new_insp.paragraphs,
        &plan.old_texts,
        &plan.new_texts,
        &plan.old_nested,
        &plan.actions,
        options,
        ids,
        media,
        numbering,
        comments,
        &mut splices,
        &mut base_origins,
    )?;

    let old_part = &old_pkg.parts[plan.old_idx];
    assemble_patched_part(old_part, &ranges, splices, base_origins, rendered_inserts).map(Some)
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders validated paragraph insertions using both packages and resource binders"
)]
fn render_pending_inserts(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_part_path: &str,
    new_metas: &[ParaMeta],
    new_texts: &[String],
    new_nested: &BTreeMap<usize, Vec<usize>>,
    inserts: Vec<PendingInsert>,
    attribution: &Attribution,
    ids: &mut FreshIds,
    para_ids: &mut FreshParaIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
) -> EditResult<Vec<(usize, String, Sha256Digest)>> {
    let mut rendered = Vec::with_capacity(inserts.len());
    for ins in inserts {
        let new_meta = &new_metas[ins.new_idx];
        let new_text = &new_texts[ins.new_idx];
        if new_meta.has_sect_pr
            || new_meta.has_existing_revision
            || new_meta.has_complex_field
            || new_meta.has_complex_drawing
            || new_meta.has_ref_or_object
            || new_nested.contains_key(&ins.new_idx)
        {
            return Err(DocxEditError::verify_owned(
                Some(old_part_path),
                "Cannot patch Word comparison: inserted paragraph contains unsupported fields, sections, or review markup".to_owned(),
            ));
        }
        let xml = render_inserted_paragraph(
            old_pkg,
            new_pkg,
            old_part_idx,
            new_part_idx,
            ins.anchor_byte,
            new_meta,
            attribution,
            ids,
            para_ids,
            media,
            numbering,
            comments,
        )?;
        rendered.push((ins.anchor_byte, xml, Sha256Digest::of(new_text.as_bytes())));
    }
    Ok(rendered)
}

#[allow(
    clippy::too_many_arguments,
    reason = "applies paragraph-group edits while updating XML splices and text origins"
)]
fn apply_group_edits(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    ranges: &[Range<usize>],
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    old_nested: &BTreeMap<usize, Vec<usize>>,
    actions: &BTreeMap<usize, ParaAction>,
    options: &DocxDiffOptions,
    ids: &mut FreshIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
    splices: &mut Vec<(Range<usize>, Vec<u8>)>,
    base_origins: &mut [Origin],
) -> EditResult<()> {
    for group in groups(ranges) {
        if !group.paragraphs.clone().any(|i| actions.contains_key(&i)) {
            continue;
        }
        let group_start = group.paragraphs.start;
        let outer_range = ranges[group_start].clone();
        if group.paragraphs.len() == 1
            && let Some(action) = actions.get(&group_start)
            && apply_single_para_action(
                old_pkg,
                new_pkg,
                old_part_idx,
                new_part_idx,
                &group,
                &outer_range,
                action,
                old_metas,
                new_metas,
                old_texts,
                new_texts,
                old_nested,
                options,
                ids,
                media,
                numbering,
                comments,
                splices,
                base_origins,
            )?
        {
            continue;
        }

        let old_part = &old_pkg.parts[old_part_idx];
        let runs = Runs::read(&old_part.bytes, &old_part.path, &old_part.tree, &group)?;
        let mut owned_cuts: Vec<(usize, Range<usize>, String)> = Vec::new();
        for at in group.paragraphs.clone() {
            let Some(action) = actions.get(&at) else {
                continue;
            };
            match action {
                ParaAction::Delete { .. } => {
                    return Err(DocxEditError::verify_owned(
                        Some(&old_part.path),
                        "Cannot patch Word comparison: cannot delete a paragraph with nested text boxes".to_owned(),
                    ));
                }
                ParaAction::Modify { old_idx, new_idx } => {
                    let old_meta = &old_metas[*old_idx];
                    let new_meta = &new_metas[*new_idx];
                    let num_changed = numbering.num_id_changes(
                        old_meta.style.num_id.as_deref(),
                        new_meta.style.num_id.as_deref(),
                    );
                    verify_plain_modifiable_pair(&old_part.path, old_meta, new_meta, num_changed)?;
                    let old_t = &old_texts[*old_idx];
                    let new_t = &new_texts[*new_idx];
                    if old_t == new_t {
                        continue;
                    }
                    if old_t.is_empty() {
                        return Err(DocxEditError::verify_owned(
                            Some(&old_part.path),
                            "Cannot patch Word comparison: cannot insert into an empty nested paragraph".to_owned(),
                        ));
                    }
                    let own = at - group_start;
                    for (span, repl) in diff_text(old_t, new_t, options.word_level) {
                        let cut = runs.cut(own, span.clone(), &repl).ok_or_else(|| {
                            DocxEditError::verify_box(
                                Some(&old_part.path),
                                "Cannot patch Word comparison: changed span crosses a nested paragraph boundary",
                            )
                        })?;
                        let xml_range = runs.xml_range(&cut).ok_or_else(|| {
                            DocxEditError::verify_box(
                                Some(&old_part.path),
                                "Cannot patch Word comparison: changed span has no XML range",
                            )
                        })?;
                        old_part
                            .tree
                            .check_review(xml_range.clone(), &old_part.path)?;
                        check_fields_and_hyperlinks(&old_part.path, old_meta, &xml_range)?;
                        owned_cuts.push((own, span, repl));
                    }
                    base_origins[*old_idx].text_sha256 = Sha256Digest::of(new_t.as_bytes());
                }
            }
        }
        if owned_cuts.is_empty() {
            continue;
        }
        let mut cuts = Vec::with_capacity(owned_cuts.len());
        for (own, span, repl) in &owned_cuts {
            let cut = runs.cut(*own, span.clone(), repl.as_str()).ok_or_else(|| {
                DocxEditError::verify_box(
                    Some(&old_part.path),
                    "Cannot patch Word comparison: changed span is not in one segment",
                )
            })?;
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
            Markup::Track(&options.attribution),
            ids,
            &mut sink,
        )?;
        splices.push((outer_range, sink.bytes));
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "handles standalone delete, pPrChange, rich inline, or empty-fill actions for one paragraph"
)]
fn apply_single_para_action(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    group: &super::runs::Group,
    outer_range: &Range<usize>,
    action: &ParaAction,
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    old_nested: &BTreeMap<usize, Vec<usize>>,
    options: &DocxDiffOptions,
    ids: &mut FreshIds,
    media: &mut MediaBinder,
    numbering: &mut NumberingBinder,
    comments: &mut CommentBinder,
    splices: &mut Vec<(Range<usize>, Vec<u8>)>,
    base_origins: &mut [Origin],
) -> EditResult<bool> {
    let old_part_path = old_pkg.parts[old_part_idx].path.clone();
    match action {
        ParaAction::Delete { old_idx } => {
            let meta = &old_metas[*old_idx];
            if meta.has_sect_pr
                || meta.has_existing_revision
                || meta.has_comment_range
                || meta.has_complex_field
                || meta.has_complex_drawing
                || meta.has_ref_or_object
                || old_nested.contains_key(old_idx)
            {
                return Err(DocxEditError::verify_owned(
                    Some(&old_part_path),
                    "Cannot patch Word comparison: deleted paragraph contains unsupported fields, sections, drawings, or review markup".to_owned(),
                ));
            }
            let old_part = &old_pkg.parts[old_part_idx];
            old_part
                .tree
                .check_review(meta.range.clone(), &old_part.path)?;
            let deleted = render_deleted_paragraph(
                old_part,
                meta,
                group,
                &old_texts[*old_idx],
                &options.attribution,
                ids,
            )?;
            splices.push((outer_range.clone(), deleted.into_bytes()));
            base_origins[*old_idx].text_sha256 = Sha256Digest::of(b"");
            Ok(true)
        }
        ParaAction::Modify { old_idx, new_idx } => {
            let old_meta = &old_metas[*old_idx];
            let new_meta = &new_metas[*new_idx];
            let num_changed = numbering.num_id_changes(
                old_meta.style.num_id.as_deref(),
                new_meta.style.num_id.as_deref(),
            );
            let ppr_changed = old_meta.ppr_digest != new_meta.ppr_digest || num_changed;
            let inline_changed = old_meta.inline_digest != new_meta.inline_digest;
            let struct_changed =
                old_meta.inline_structure_digest != new_meta.inline_structure_digest;

            if ppr_changed && !inline_changed {
                let updated = render_ppr_only_change(
                    old_pkg,
                    new_pkg,
                    old_part_idx,
                    new_part_idx,
                    old_meta,
                    new_meta,
                    &options.attribution,
                    ids,
                    numbering,
                )?;
                splices.push((outer_range.clone(), updated.into_bytes()));
                return Ok(true);
            }

            if ppr_changed || struct_changed {
                verify_rich_modifiable_pair(
                    &old_part_path,
                    old_meta,
                    new_meta,
                    &old_texts[*old_idx],
                    &new_texts[*new_idx],
                )?;
                let updated = render_rich_modified_paragraph(
                    old_pkg,
                    new_pkg,
                    old_part_idx,
                    new_part_idx,
                    old_meta,
                    new_meta,
                    options.word_level,
                    &options.attribution,
                    ids,
                    media,
                    numbering,
                    comments,
                )?;
                splices.push((outer_range.clone(), updated.into_bytes()));
                base_origins[*old_idx].text_sha256 =
                    Sha256Digest::of(new_texts[*new_idx].as_bytes());
                return Ok(true);
            }

            if old_texts[*old_idx].is_empty() && !new_texts[*new_idx].is_empty() {
                verify_plain_modifiable_pair(&old_part_path, old_meta, new_meta, num_changed)?;
                if !old_meta.field_ranges.is_empty() {
                    return Err(DocxEditError::verify_owned(
                        Some(&old_part_path),
                        "Cannot patch Word comparison: edit overlaps a Word field".to_owned(),
                    ));
                }
                let old_part = &old_pkg.parts[old_part_idx];
                old_part
                    .tree
                    .check_review(old_meta.content.end..old_meta.content.end, &old_part.path)?;
                let updated = render_filled_empty_paragraph(
                    old_part,
                    old_meta,
                    &new_texts[*new_idx],
                    &options.attribution,
                    ids,
                )?;
                splices.push((outer_range.clone(), updated.into_bytes()));
                base_origins[*old_idx].text_sha256 =
                    Sha256Digest::of(new_texts[*new_idx].as_bytes());
                return Ok(true);
            }
            Ok(false)
        }
    }
}

fn assemble_patched_part(
    old_part: &super::index::PackagePart,
    ranges: &[Range<usize>],
    mut splices: Vec<(Range<usize>, Vec<u8>)>,
    base_origins: Vec<Origin>,
    rendered_inserts: Vec<(usize, String, Sha256Digest)>,
) -> EditResult<(Vec<u8>, Vec<Origin>)> {
    let mut inserts_by_before: BTreeMap<Option<usize>, Vec<(usize, Sha256Digest)>> =
        BTreeMap::new();
    for (anchor_byte, xml, digest) in rendered_inserts {
        let before_para = ranges.iter().position(|r| r.start >= anchor_byte);
        splices.push((anchor_byte..anchor_byte, xml.into_bytes()));
        inserts_by_before
            .entry(before_para)
            .or_default()
            .push((anchor_byte, digest));
    }

    splices.sort_cold_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut final_bytes = Vec::with_capacity(old_part.bytes.len() + 512);
    let mut cursor = 0usize;
    for (range, replacement) in splices {
        if range.start < cursor {
            return Err(DocxEditError::verify_box(
                Some(&old_part.path),
                "Cannot patch Word comparison: overlapping XML edits",
            ));
        }
        final_bytes.extend_from_slice(&old_part.bytes[cursor..range.start]);
        final_bytes.extend_from_slice(&replacement);
        cursor = range.end;
    }
    final_bytes.extend_from_slice(&old_part.bytes[cursor..]);

    let mut final_origins = Vec::with_capacity(base_origins.len() + inserts_by_before.len());
    for (idx, origin) in base_origins.into_iter().enumerate() {
        if let Some(before) = inserts_by_before.remove(&Some(idx)) {
            for (_, digest) in before {
                final_origins.push(Origin {
                    source_paragraph: None,
                    text_sha256: digest,
                });
            }
        }
        final_origins.push(origin);
    }
    if let Some(mut trailing) = inserts_by_before.remove(&None) {
        trailing.sort_cold_by_key(|(anchor, _)| *anchor);
        for (_, digest) in trailing {
            final_origins.push(Origin {
                source_paragraph: None,
                text_sha256: digest,
            });
        }
    }

    Ok((final_bytes, final_origins))
}
