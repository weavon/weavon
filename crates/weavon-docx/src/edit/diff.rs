mod inspect;
mod media;
mod render;

use std::collections::BTreeMap;
use std::ops::Range;

use weavon_archive::ooxml::changed_span;
use weavon_archive::opc::rels_part_for;
use weavon_archive::zip::ArchiveLimits;
use weavon_core::revision::Sha256Digest;

use super::attribution::Attribution;
use super::error::{DocxEditError, EditResult};
use super::index::{FreshIds, FreshParaIds, Package};
use super::output::{Budget, Sink, concat_parts};
use super::publish::{DocxEditOutput, Origin, PartEdit, publish};
use super::runs::{Cuts, Markup, Runs, groups};
use inspect::{Container, ParaMeta, PartInspection, inspect_part};
use media::MediaBinder;
use render::{
    VecSink, render_deleted_paragraph, render_filled_empty_paragraph, render_inserted_paragraph,
};

const MAX_LCS_CELLS: usize = 65_536;
const MAX_TOKEN_LCS_CELLS: usize = 16_384;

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
/// range, Word field, or hyperlink boundary.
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

    let media_identical = {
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
        old_media.sort();
        new_media.sort();
        if old_media != new_media {
            false
        } else {
            let mut same = true;
            for name in &old_media {
                if old_pkg.read_entry(name)? != new_pkg.read_entry(name)? {
                    same = false;
                    break;
                }
            }
            same
        }
    };

    let mut inspections = Vec::with_capacity(pairs.len());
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
        if same_bytes && same_rels && media_identical {
            inspections.push(None);
            continue;
        }
        let old_insp = inspect_part(&mut old_pkg, old_idx)?;
        let new_insp = inspect_part(&mut new_pkg, new_idx)?;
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

    struct PlannedPart {
        old_idx: usize,
        bytes: Vec<u8>,
        origins: Vec<Origin>,
    }
    let mut planned_parts: Vec<PlannedPart> = Vec::new();
    for ((old_idx, new_idx), insp) in pairs.into_iter().zip(inspections) {
        let Some((old_insp, new_insp)) = insp else {
            continue;
        };
        if let Some((bytes, origins)) = patch_part(
            &mut old_pkg,
            &mut new_pkg,
            old_idx,
            new_idx,
            &old_insp,
            &new_insp,
            options,
            &mut ids,
            &mut para_ids,
            &mut media,
        )? {
            planned_parts.push(PlannedPart {
                old_idx,
                bytes,
                origins,
            });
        }
    }

    let mut budget = Budget::new(limits);
    let mut edits = Vec::with_capacity(planned_parts.len());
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
    edits.extend(media.into_edits(&mut budget)?);
    publish(old_pkg.source, &old_pkg.index.revision, edits, limits)
}

#[derive(Debug)]
enum ParaAction {
    Modify { old_idx: usize, new_idx: usize },
    Delete { old_idx: usize },
}

#[derive(Debug)]
struct PendingInsert {
    anchor_byte: usize,
    new_idx: usize,
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal Word diff planner passes read-only part slices and mutable collectors"
)]
fn patch_part(
    old_pkg: &mut Package<'_>,
    new_pkg: &mut Package<'_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_insp: &PartInspection,
    new_insp: &PartInspection,
    options: &DocxDiffOptions,
    ids: &mut FreshIds,
    para_ids: &mut FreshParaIds,
    media: &mut MediaBinder,
) -> EditResult<Option<(Vec<u8>, Vec<Origin>)>> {
    let old_part_path = old_pkg.parts[old_part_idx].path.clone();
    let old_texts: Vec<String> = old_pkg
        .paragraphs(&old_pkg.parts[old_part_idx])
        .iter()
        .map(|p| p.text.clone())
        .collect();
    let new_texts: Vec<String> = new_pkg
        .paragraphs(&new_pkg.parts[new_part_idx])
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
            &mut actions,
            &mut inserts,
        )?;
    }

    if actions.is_empty() && inserts.is_empty() {
        return Ok(None);
    }

    let rendered_inserts = render_pending_inserts(
        old_pkg,
        new_pkg,
        old_part_idx,
        new_part_idx,
        &old_part_path,
        &new_insp.paragraphs,
        &new_texts,
        &new_nested,
        inserts,
        &options.attribution,
        ids,
        para_ids,
        media,
    )?;

    let old_part = &old_pkg.parts[old_part_idx];
    let old_paras = old_pkg.paragraphs(old_part);
    let ranges: Vec<Range<usize>> = old_paras.iter().map(|p| p.xml_range.clone()).collect();
    let mut splices: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
    let mut base_origins: Vec<Origin> = old_paras
        .iter()
        .enumerate()
        .map(|(at, p)| Origin {
            source_paragraph: Some(at),
            text_sha256: p.text_sha256,
        })
        .collect();

    apply_group_edits(
        old_part,
        &ranges,
        &old_insp.paragraphs,
        &new_insp.paragraphs,
        &old_texts,
        &new_texts,
        &old_nested,
        &actions,
        options,
        ids,
        &mut splices,
        &mut base_origins,
    )?;

    assemble_patched_part(old_part, &ranges, splices, base_origins, rendered_inserts).map(Some)
}

#[allow(
    clippy::too_many_arguments,
    reason = "renders validated paragraph insertions using both packages and media binder"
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
) -> EditResult<Vec<(usize, String, Sha256Digest)>> {
    let mut rendered = Vec::with_capacity(inserts.len());
    for ins in inserts {
        let new_meta = &new_metas[ins.new_idx];
        let new_text = &new_texts[ins.new_idx];
        if new_meta.has_sect_pr
            || new_meta.has_revision_or_comment
            || !new_meta.field_ranges.is_empty()
            || !new_meta.hyperlinks.is_empty()
            || new_meta.has_complex_drawing
            || new_meta.has_ref_or_object
            || new_nested.contains_key(&ins.new_idx)
        {
            return Err(DocxEditError::verify_owned(
                Some(old_part_path),
                "Cannot patch Word comparison: inserted paragraph contains unsupported fields, hyperlinks, sections, or review markup".to_owned(),
            ));
        }
        let xml = render_inserted_paragraph(
            old_pkg,
            new_pkg,
            old_part_idx,
            new_part_idx,
            new_meta,
            attribution,
            ids,
            para_ids,
            media,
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
    old_part: &super::index::PackagePart,
    ranges: &[Range<usize>],
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    old_nested: &BTreeMap<usize, Vec<usize>>,
    actions: &BTreeMap<usize, ParaAction>,
    options: &DocxDiffOptions,
    ids: &mut FreshIds,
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
        {
            match action {
                ParaAction::Delete { old_idx } => {
                    let meta = &old_metas[*old_idx];
                    if meta.has_sect_pr
                        || meta.has_revision_or_comment
                        || !meta.field_ranges.is_empty()
                        || meta.has_complex_drawing
                        || meta.has_ref_or_object
                        || old_nested.contains_key(old_idx)
                    {
                        return Err(DocxEditError::verify_owned(
                            Some(&old_part.path),
                            "Cannot patch Word comparison: deleted paragraph contains unsupported fields, sections, drawings, or review markup".to_owned(),
                        ));
                    }
                    old_part
                        .tree
                        .check_review(meta.range.clone(), &old_part.path)?;
                    let deleted = render_deleted_paragraph(
                        old_part,
                        meta,
                        &group,
                        &old_texts[*old_idx],
                        &options.attribution,
                        ids,
                    )?;
                    splices.push((outer_range, deleted.into_bytes()));
                    base_origins[*old_idx].text_sha256 = Sha256Digest::of(b"");
                    continue;
                }
                ParaAction::Modify { old_idx, new_idx }
                    if old_texts[*old_idx].is_empty() && !new_texts[*new_idx].is_empty() =>
                {
                    let old_meta = &old_metas[*old_idx];
                    let new_meta = &new_metas[*new_idx];
                    verify_modifiable_pair(&old_part.path, old_meta, new_meta)?;
                    if !old_meta.field_ranges.is_empty() {
                        return Err(DocxEditError::verify_owned(
                            Some(&old_part.path),
                            "Cannot patch Word comparison: edit overlaps a Word field".to_owned(),
                        ));
                    }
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
                    splices.push((outer_range, updated.into_bytes()));
                    base_origins[*old_idx].text_sha256 =
                        Sha256Digest::of(new_texts[*new_idx].as_bytes());
                    continue;
                }
                _ => {}
            }
        }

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
                    verify_modifiable_pair(&old_part.path, old_meta, new_meta)?;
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

    splices.sort_by(|(a, _), (b, _)| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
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
        trailing.sort_by_key(|(anchor, _)| *anchor);
        for (_, digest) in trailing {
            final_origins.push(Origin {
                source_paragraph: None,
                text_sha256: digest,
            });
        }
    }

    Ok((final_bytes, final_origins))
}

fn verify_modifiable_pair(path: &str, old_meta: &ParaMeta, new_meta: &ParaMeta) -> EditResult<()> {
    if old_meta.style != new_meta.style {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: paragraph style or numbering changed".to_owned(),
        ));
    }
    if old_meta.hyperlink_targets() != new_meta.hyperlink_targets() {
        return Err(DocxEditError::verify_owned(
            Some(path),
            "Cannot patch Word comparison: hyperlink target changed".to_owned(),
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

fn check_fields_and_hyperlinks(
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
fn plan_container(
    part_path: &str,
    old_c: &Container,
    new_c: &Container,
    old_metas: &[ParaMeta],
    new_metas: &[ParaMeta],
    old_texts: &[String],
    new_texts: &[String],
    old_nested: &BTreeMap<usize, Vec<usize>>,
    new_nested: &BTreeMap<usize, Vec<usize>>,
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
            && om.hyperlink_targets() == nm.hyperlink_targets()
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
                        old_texts, new_texts, actions,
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
            && old_metas[o].hyperlink_targets() == new_metas[n].hyperlink_targets()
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
            || old_metas[o].hyperlink_targets() != new_metas[n].hyperlink_targets()
        {
            actions.insert(
                o,
                ParaAction::Modify {
                    old_idx: o,
                    new_idx: n,
                },
            );
        }
    }
    Ok(())
}

fn lcs_pairs(n: usize, m: usize, eq: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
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

fn tokenize(text: &str) -> Vec<Range<usize>> {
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

fn diff_text(old: &str, new: &str, word_level: bool) -> Vec<(Range<usize>, String)> {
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
