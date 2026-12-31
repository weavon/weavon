use core::cmp::Ordering;
use weavon_base::{BoundedVec, Fuel};

use crate::cover::{
    AssignedOwnerRef, SemanticTally, build_visual_only_cover, compute_semantic_scores,
    validate_owner_inventory, validate_page_cover,
};
use crate::error::{Error, Result};
use crate::exact_dec::shift_norm;
use crate::exact_dec::{AtomExactDec, ExactDec, evaluate_pair_exact};
use crate::ids::{AtomId, Point2D, RuleId, TolerancePt, normalize_zero};
use crate::model::{
    AtomKind, CoordOrigin, DiffProfile, DocumentPin, ExactCoverPartition, LedgerEntry,
    OwnerInventory, PageAtom, PageDiff, PageDiffDocument, PageRasterMetrics, PageSummary,
    PathPaintOp, RedrawMetrics, check_pos_finite,
};

/// Optional rule identifiers attached to non-`Same` ledger entries produced by the matcher.
#[derive(Debug, Clone, Default)]
pub struct MatcherRules {
    pub moved_rule: Option<RuleId>,
    pub input_only_rule: Option<RuleId>,
    pub reference_only_rule: Option<RuleId>,
}

/// Kind of visual visibility or occlusion hazard detected when comparing two page atom streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityHazardKind {
    /// Candidate atoms differ in their resolved clip chain.
    ClipMismatch,
    /// An atom's bounding box misses the intersection of its active clip boxes.
    ClippedOut,
    /// Two overlapping painted atoms swapped paint order between input and reference.
    PaintOrderOcclusion,
    /// Overlapping text and a later fill or image have different match status.
    AddedOccluder,
}

/// One visibility or occlusion hazard recorded during matching or visibility auditing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibilityHazard {
    pub kind: VisibilityHazardKind,
    pub atom_id: AtomId,
    pub occluder_atom_id: Option<AtomId>,
}

/// Page-level visibility and occlusion summary returned alongside [`PageMatchResult`] and by
/// [`audit_page_visibility`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageVisibilityReport {
    pub clip_mismatches: u64,
    pub clipped_out_atoms: u64,
    pub paint_order_inversions: u64,
    pub occluded_text_atoms: u64,
    pub hazards: Vec<VisibilityHazard>,
}

/// Output of matching one page's `input_atoms` against `reference_atoms`.
#[derive(Debug, Clone, PartialEq)]
pub struct PageMatchResult {
    pub ledger: Vec<LedgerEntry>,
    pub summary: PageSummary,
    pub visibility: PageVisibilityReport,
}

/// Input bundle for a single page passed to [`build_page_diff_document`].
#[derive(Debug, Clone)]
pub struct PageInput {
    pub page: u64,
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub input_atoms: Vec<PageAtom>,
    pub reference_atoms: Vec<PageAtom>,
    /// Optional exact-cover partition. When `None`, every atom is assigned
    /// `Residual { residual_reason: UnassignedVisualOnly }`.
    pub exact_cover: Option<ExactCoverPartition>,
    pub raster: Option<PageRasterMetrics>,
}

/// Complete request to construct a validated RFC 6 [`PageDiffDocument`].
#[derive(Debug, Clone)]
pub struct DiffBuildRequest {
    pub profile: DiffProfile,
    pub input: DocumentPin,
    pub reference: DocumentPin,
    pub tolerance_pt: TolerancePt,
    pub coord_origin: CoordOrigin,
    pub pages: Vec<PageInput>,
    pub page_subset: Option<Vec<u64>>,
    pub owner_inventory: Option<OwnerInventory>,
    /// When `true` (or when `profile == DiffProfile::FigureCover`), emit
    /// `data_role_explained_atoms` and `data_role_total_atoms` on `semantic_scores`.
    pub include_data_role_scores: bool,
    pub rules: MatcherRules,
}

/// Validate one page side's atom stream: contiguous `paint_order`, unique `atom_id`,
/// valid atom fields, and backward-only `clip_id` links pointing to earlier `Clip` atoms.
pub fn validate_atom_stream(atoms: &[PageAtom], path: &str, fuel: &mut Fuel) -> Result<()> {
    let _ = validate_and_resolve_clips(atoms, path, &mut ClipPaths::new(), fuel)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct ClipLink {
    index: usize,
    chain: usize,
    bounds: [f64; 4],
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ClipKey {
    parent: Option<usize>,
    rule: crate::ClipRule,
    digest: crate::Sha256Hex,
    linear: [u64; 4],
    bounds: [u64; 4],
}

type ClipPaths = std::collections::BTreeMap<ClipKey, usize>;

fn validate_and_resolve_clips(
    atoms: &[PageAtom],
    path: &str,
    paths: &mut ClipPaths,
    fuel: &mut Fuel,
) -> Result<BoundedVec<Option<ClipLink>>> {
    fuel.step(atoms.len().max(1))?;
    let mut id_index: BoundedVec<(&str, usize)> = BoundedVec::new();
    id_index.try_reserve_exact(atoms.len(), fuel)?;
    for (idx, atom) in atoms.iter().enumerate() {
        if atom.paint_order() != idx as u64 {
            return Err(Error::SemanticViolation {
                path: format!("{path}[{idx}].paint_order"),
                detail: format!(
                    "expected contiguous paint_order {idx}, got {}",
                    atom.paint_order()
                ),
            });
        }
        atom.validate_fields_at(path, Some(idx))?;
        id_index.push((atom.atom_id().as_str(), idx), fuel)?;
    }

    charge_sort_steps(id_index.len(), fuel)?;
    id_index.sort_unstable_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
    for pair in id_index.windows(2) {
        if pair[0].0 == pair[1].0 {
            return Err(Error::SemanticViolation {
                path: format!("{path}[{}].atom_id", pair[1].1),
                detail: format!("duplicate atom_id '{}'", pair[1].0),
            });
        }
    }

    let mut clip_parents: BoundedVec<Option<ClipLink>> = BoundedVec::new();
    clip_parents.try_reserve_exact(atoms.len(), fuel)?;
    for (idx, atom) in atoms.iter().enumerate() {
        if let Some(clip_id) = atom.clip_id() {
            fuel.step(1)?;
            let found = id_index.binary_search_by(|entry| entry.0.cmp(clip_id.as_str()));
            let Ok(pos) = found else {
                return Err(Error::SemanticViolation {
                    path: format!("{path}[{idx}].clip_id"),
                    detail: format!("unknown or forward clip_id '{}'", clip_id.as_str()),
                });
            };
            let target_idx = id_index[pos].1;
            if target_idx >= idx {
                return Err(Error::SemanticViolation {
                    path: format!("{path}[{idx}].clip_id"),
                    detail: format!(
                        "target '{}' must have strictly lower paint_order",
                        clip_id.as_str()
                    ),
                });
            }
            let PageAtom::Clip {
                clip_rule,
                path_digest_sha256,
                bbox_pt,
                ..
            } = &atoms[target_idx]
            else {
                return Err(Error::SemanticViolation {
                    path: format!("{path}[{idx}].clip_id"),
                    detail: format!(
                        "target '{}' has kind '{}', expected 'clip'",
                        clip_id.as_str(),
                        atoms[target_idx].kind().as_str()
                    ),
                });
            };
            let parent = clip_parents[target_idx];
            let key = ClipKey {
                parent: parent.map(|p| p.chain),
                rule: *clip_rule,
                digest: *path_digest_sha256,
                linear: atoms[target_idx].linear_transform().map(f64::to_bits),
                bounds: bbox_pt.as_array().map(f64::to_bits),
            };
            let next = paths.len();
            fuel.step((next + 1).ilog2() as usize + 1)?;
            let chain = match paths.entry(key) {
                std::collections::btree_map::Entry::Occupied(e) => *e.get(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    fuel.reserve(3 * core::mem::size_of::<ClipKey>())?;
                    *e.insert(next)
                }
            };
            let mut bounds = bbox_pt.as_array();
            if let Some(p) = parent {
                for k in 0..2 {
                    bounds[k] = bounds[k].max(p.bounds[k]);
                    bounds[k + 2] = bounds[k + 2].min(p.bounds[k + 2]);
                }
            }
            clip_parents.push(
                Some(ClipLink {
                    index: target_idx,
                    chain,
                    bounds,
                }),
                fuel,
            )?;
        } else {
            clip_parents.push(None, fuel)?;
        }
    }
    Ok(clip_parents)
}

/// Match page atoms under `Fuel`. Exact pairs seed a maximum matching within
/// the tolerance. A spatial index pairs the remaining moves. Visibility
/// checks can demote pairs when a clip or overlying mark hides text.
pub fn diff_page_atoms(
    input_atoms: &[PageAtom],
    reference_atoms: &[PageAtom],
    tolerance_pt: TolerancePt,
    rules: &MatcherRules,
    fuel: &mut Fuel,
) -> Result<PageMatchResult> {
    let mut paths = ClipPaths::new();
    let in_clips = validate_and_resolve_clips(input_atoms, "input_atoms", &mut paths, fuel)?;
    let ref_clips =
        validate_and_resolve_clips(reference_atoms, "reference_atoms", &mut paths, fuel)?;
    match_atoms_internal(
        &MatchInput {
            input_atoms,
            reference_atoms,
            in_clips: Some(&in_clips),
            ref_clips: Some(&ref_clips),
            tolerance_pt,
            rules,
            enforce_visibility: true,
        },
        fuel,
    )
}

/// Audit a [`PageDiff`] (including documents parsed from JSON) for clipped-out atoms, clip-chain
/// mismatches on paired entries, overlapping paint-order inversions, and added occluders over text.
pub fn audit_page_visibility(page: &PageDiff, fuel: &mut Fuel) -> Result<PageVisibilityReport> {
    let mut paths = ClipPaths::new();
    let in_clips = validate_and_resolve_clips(&page.input_atoms, "input_atoms", &mut paths, fuel)?;
    let ref_clips =
        validate_and_resolve_clips(&page.reference_atoms, "reference_atoms", &mut paths, fuel)?;

    let mut in_id_index: BoundedVec<(&str, usize)> = BoundedVec::new();
    in_id_index.try_reserve_exact(page.input_atoms.len(), fuel)?;
    for (i, a) in page.input_atoms.iter().enumerate() {
        in_id_index.push((a.atom_id().as_str(), i), fuel)?;
    }
    charge_sort_steps(in_id_index.len(), fuel)?;
    in_id_index.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut ref_id_index: BoundedVec<(&str, usize)> = BoundedVec::new();
    ref_id_index.try_reserve_exact(page.reference_atoms.len(), fuel)?;
    for (j, a) in page.reference_atoms.iter().enumerate() {
        ref_id_index.push((a.atom_id().as_str(), j), fuel)?;
    }
    charge_sort_steps(ref_id_index.len(), fuel)?;
    ref_id_index.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut matched_ref_for_in: BoundedVec<Option<usize>> = BoundedVec::new();
    matched_ref_for_in.try_reserve_exact(page.input_atoms.len(), fuel)?;
    for _ in 0..page.input_atoms.len() {
        matched_ref_for_in.push(None, fuel)?;
    }
    let mut matched_in_for_ref: BoundedVec<Option<usize>> = BoundedVec::new();
    matched_in_for_ref.try_reserve_exact(page.reference_atoms.len(), fuel)?;
    for _ in 0..page.reference_atoms.len() {
        matched_in_for_ref.push(None, fuel)?;
    }

    let mut report = PageVisibilityReport::default();
    let mut hazards: BoundedVec<VisibilityHazard> = BoundedVec::new();

    for entry in &page.ledger {
        fuel.step(1)?;
        match entry {
            LedgerEntry::Same {
                input_atom_id,
                reference_atom_id,
                ..
            }
            | LedgerEntry::Moved {
                input_atom_id,
                reference_atom_id,
                ..
            } => {
                let in_pos = in_id_index
                    .binary_search_by(|e| e.0.cmp(input_atom_id.as_str()))
                    .ok()
                    .map(|p| in_id_index[p].1);
                let ref_pos = ref_id_index
                    .binary_search_by(|e| e.0.cmp(reference_atom_id.as_str()))
                    .ok()
                    .map(|p| ref_id_index[p].1);
                if let (Some(i), Some(j)) = (in_pos, ref_pos) {
                    matched_ref_for_in[i] = Some(j);
                    matched_in_for_ref[j] = Some(i);
                    if !clips_match_exact(
                        &ClipMatchPair {
                            in_atoms: &page.input_atoms,
                            in_parents: &in_clips,
                            in_idx: i,
                            ref_atoms: &page.reference_atoms,
                            ref_parents: &ref_clips,
                            ref_idx: j,
                            exact_zero: false,
                        },
                        fuel,
                    )? {
                        report.clip_mismatches += 1;
                        hazards.push(
                            VisibilityHazard {
                                kind: VisibilityHazardKind::ClipMismatch,
                                atom_id: page.input_atoms[i].atom_id().clone(),
                                occluder_atom_id: page.input_atoms[i].clip_id().cloned(),
                            },
                            fuel,
                        )?;
                    }
                }
            }
            LedgerEntry::InputOnly { .. } | LedgerEntry::ReferenceOnly { .. } => {}
        }
    }

    scan_clipped_out_atoms(
        &page.input_atoms,
        &in_clips,
        &mut report,
        &mut hazards,
        fuel,
    )?;
    let _ = detect_occlusion_hazards(
        &page.input_atoms,
        &page.reference_atoms,
        &matched_ref_for_in,
        &matched_in_for_ref,
        &mut report,
        &mut hazards,
        fuel,
    )?;
    report.hazards = hazards.into_vec();
    Ok(report)
}

/// Construct a complete, validated RFC 6 [`PageDiffDocument`] from raw per-page atom streams.
pub fn build_page_diff_document(
    req: DiffBuildRequest,
    fuel: &mut Fuel,
) -> Result<PageDiffDocument> {
    if req.input.page_count == 0 {
        return Err(Error::InvalidNumber {
            path: "$.input.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if req.reference.page_count == 0 {
        return Err(Error::InvalidNumber {
            path: "$.reference.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if req.pages.is_empty() {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "pages must contain at least one page".to_string(),
        });
    }

    let max_pages = req.input.page_count.max(req.reference.page_count);
    let mut prev_page = 0u64;
    let mut page_numbers: BoundedVec<u64> = BoundedVec::new();
    page_numbers.try_reserve_exact(req.pages.len(), fuel)?;

    let mut built_pages: BoundedVec<PageDiff> = BoundedVec::new();
    built_pages.try_reserve_exact(req.pages.len(), fuel)?;

    let mut tot_in = 0u64;
    let mut tot_ref = 0u64;
    let mut tot_same = 0u64;
    let mut tot_moved = 0u64;
    let mut tot_in_only = 0u64;
    let mut tot_ref_only = 0u64;
    let mut global_max_shift = 0.0f64;

    let mut tot_exp_in = 0u64;
    let mut tot_res_in = 0u64;
    let mut tot_exp_ref = 0u64;
    let mut tot_res_ref = 0u64;
    let mut tot_data_explained = 0u64;
    let mut all_assigned_owners: BoundedVec<AssignedOwnerRef> = BoundedVec::new();

    for (p_idx, page_in) in req.pages.into_iter().enumerate() {
        let pp = format!("$.pages[{p_idx}]");
        if page_in.page == 0 || page_in.page <= prev_page {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.page"),
                detail: format!(
                    "page numbers must be strictly ascending, got {} after {prev_page}",
                    page_in.page
                ),
            });
        }
        if page_in.page > max_pages {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.page"),
                detail: format!(
                    "page {} exceeds max declared page_count {max_pages}",
                    page_in.page
                ),
            });
        }
        prev_page = page_in.page;
        page_numbers.push(page_in.page, fuel)?;

        let width = check_pos_finite(page_in.page_width_pt, &format!("{pp}.page_width_pt"))?;
        let height = check_pos_finite(page_in.page_height_pt, &format!("{pp}.page_height_pt"))?;

        if page_in.page > req.input.page_count && !page_in.input_atoms.is_empty() {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.input_atoms"),
                detail: format!(
                    "page {} exceeds input.page_count {} so input_atoms must be empty",
                    page_in.page, req.input.page_count
                ),
            });
        }
        if page_in.page > req.reference.page_count && !page_in.reference_atoms.is_empty() {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.reference_atoms"),
                detail: format!(
                    "page {} exceeds reference.page_count {} so reference_atoms must be empty",
                    page_in.page, req.reference.page_count
                ),
            });
        }

        let mut paths = ClipPaths::new();
        let in_clips = validate_and_resolve_clips(
            &page_in.input_atoms,
            &format!("{pp}.input_atoms"),
            &mut paths,
            fuel,
        )?;
        let ref_clips = validate_and_resolve_clips(
            &page_in.reference_atoms,
            &format!("{pp}.reference_atoms"),
            &mut paths,
            fuel,
        )?;

        let matched = match_atoms_internal(
            &MatchInput {
                input_atoms: &page_in.input_atoms,
                reference_atoms: &page_in.reference_atoms,
                in_clips: Some(&in_clips),
                ref_clips: Some(&ref_clips),
                tolerance_pt: req.tolerance_pt,
                rules: &req.rules,
                enforce_visibility: true,
            },
            fuel,
        )?;

        let exact_cover = match page_in.exact_cover {
            Some(cover) => cover,
            None => build_visual_only_cover(&page_in.input_atoms, &page_in.reference_atoms, fuel)?,
        };

        let cover_stats = validate_page_cover(
            &page_in.input_atoms,
            &page_in.reference_atoms,
            &exact_cover,
            &format!("{pp}.exact_cover"),
            fuel,
        )?;

        if let Some(raster) = &page_in.raster {
            raster.validate(&format!("{pp}.raster"))?;
        }

        tot_in = checked_add_u64(tot_in, matched.summary.input_atom_count)?;
        tot_ref = checked_add_u64(tot_ref, matched.summary.reference_atom_count)?;
        tot_same = checked_add_u64(tot_same, matched.summary.same_count)?;
        tot_moved = checked_add_u64(tot_moved, matched.summary.moved_count)?;
        tot_in_only = checked_add_u64(tot_in_only, matched.summary.input_only_count)?;
        tot_ref_only = checked_add_u64(tot_ref_only, matched.summary.reference_only_count)?;
        if matched.summary.max_shift_pt > global_max_shift {
            global_max_shift = matched.summary.max_shift_pt;
        }

        tot_exp_in = checked_add_u64(tot_exp_in, cover_stats.explained_input)?;
        tot_res_in = checked_add_u64(tot_res_in, cover_stats.residual_input)?;
        tot_exp_ref = checked_add_u64(tot_exp_ref, cover_stats.explained_reference)?;
        tot_res_ref = checked_add_u64(tot_res_ref, cover_stats.residual_reference)?;
        tot_data_explained = checked_add_u64(tot_data_explained, cover_stats.data_role_explained)?;
        for owner_ref in cover_stats.assigned_owners {
            all_assigned_owners.push(owner_ref, fuel)?;
        }

        built_pages.push(
            PageDiff {
                page: page_in.page,
                page_width_pt: width,
                page_height_pt: height,
                input_atoms: page_in.input_atoms,
                reference_atoms: page_in.reference_atoms,
                ledger: matched.ledger,
                exact_cover,
                summary: matched.summary,
                raster: page_in.raster,
            },
            fuel,
        )?;
    }

    if let Some(subset) = &req.page_subset {
        if subset.is_empty() {
            return Err(Error::SchemaViolation {
                path: "$.page_subset".to_string(),
                detail: "page_subset must be non-empty when present".to_string(),
            });
        }
        for (idx, &pno) in subset.iter().enumerate() {
            if pno == 0 || pno > max_pages {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: format!("page {pno} out of bounds 1..={max_pages}"),
                });
            }
            if idx > 0 && pno <= subset[idx - 1] {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: "page_subset must be strictly ascending".to_string(),
                });
            }
        }
        if page_numbers.as_ref() != subset.as_slice() {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "page_subset requires pages {subset:?}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    } else {
        let complete = page_numbers.len() as u64 == max_pages
            && page_numbers
                .iter()
                .enumerate()
                .all(|(i, &p)| p == i as u64 + 1);
        if !complete {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "whole-document comparison requires complete pages 1..={max_pages}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    }

    let pages = built_pages.into_vec();
    let raster_summary = rollup_page_rasters(&pages)?;

    let total_atoms = checked_add_u64(tot_in, tot_ref)?;
    let inventory_data_total = validate_owner_inventory(
        req.profile,
        total_atoms,
        &all_assigned_owners,
        req.owner_inventory.as_ref(),
        fuel,
    )?;

    let denom = tot_in.saturating_add(tot_ref);
    let matched_atom_share = if denom == 0 {
        0.0
    } else {
        (2.0 * tot_same as f64) / denom as f64
    };

    let redraw_metrics = RedrawMetrics {
        total_input_atoms: tot_in,
        total_reference_atoms: tot_ref,
        same_atoms: tot_same,
        moved_atoms: tot_moved,
        input_only_atoms: tot_in_only,
        reference_only_atoms: tot_ref_only,
        max_shift_pt: normalize_zero(global_max_shift),
        matched_atom_share,
        raster_summary,
    };

    let emit_data_roles = req.include_data_role_scores || req.profile == DiffProfile::FigureCover;
    let semantic_scores = compute_semantic_scores(
        SemanticTally {
            tot_in,
            tot_ref,
            tot_exp_in,
            tot_res_in,
            tot_exp_ref,
            tot_res_ref,
            tot_data_explained,
            inventory_data_total,
        },
        emit_data_roles,
    )?;

    Ok(PageDiffDocument {
        profile: req.profile,
        input: req.input,
        reference: req.reference,
        tolerance_pt: req.tolerance_pt,
        coord_origin: req.coord_origin,
        pages,
        page_subset: req.page_subset,
        owner_inventory: req.owner_inventory,
        redraw_metrics,
        semantic_scores,
    })
}

/// Aggregate per-page raster metrics enforcing RFC 6 uniformity rules (all pages or none,
/// identical DPI, uniform optional `max_delta_e00` and `plate_mismatches`).
pub fn rollup_page_rasters(pages: &[PageDiff]) -> Result<Option<PageRasterMetrics>> {
    let raster_count = pages.iter().filter(|p| p.raster.is_some()).count();
    if raster_count == 0 {
        return Ok(None);
    }
    if raster_count != pages.len() {
        return Err(Error::SemanticViolation {
            path: "$.pages".to_string(),
            detail:
                "partial per-page raster coverage is forbidden; include raster on every page or none"
                    .to_string(),
        });
    }

    let mut dpi: Option<u32> = None;
    let mut total_pixels = 0u64;
    let mut different_pixels = 0u64;
    let mut max_channel_delta = 0u8;
    let mut has_delta_e: Option<bool> = None;
    let mut max_delta_e00 = 0.0f64;
    let mut has_plates: Option<bool> = None;
    let mut plate_mismatches = 0u64;

    for (idx, page) in pages.iter().enumerate() {
        let Some(r) = page.raster else {
            continue;
        };
        r.validate(&format!("$.pages[{idx}].raster"))?;
        match dpi {
            None => dpi = Some(r.dpi),
            Some(first) if first != r.dpi => {
                return Err(Error::SemanticViolation {
                    path: "$.redraw_metrics.raster_summary.dpi".to_string(),
                    detail: format!(
                        "mixed per-page raster DPIs ({first} vs {}) are forbidden",
                        r.dpi
                    ),
                });
            }
            Some(_) => {}
        }
        total_pixels = checked_add_u64(total_pixels, r.total_pixels)?;
        different_pixels = checked_add_u64(different_pixels, r.different_pixels)?;
        if r.max_channel_delta > max_channel_delta {
            max_channel_delta = r.max_channel_delta;
        }

        let page_has_de = r.max_delta_e00.is_some();
        match has_delta_e {
            None => has_delta_e = Some(page_has_de),
            Some(prev) if prev != page_has_de => {
                return Err(Error::SemanticViolation {
                    path: "$.pages".to_string(),
                    detail: "max_delta_e00 must be uniformly present across all rasterized pages"
                        .to_string(),
                });
            }
            Some(_) => {}
        }
        if let Some(de) = r.max_delta_e00
            && de > max_delta_e00
        {
            max_delta_e00 = de;
        }

        let page_has_pm = r.plate_mismatches.is_some();
        match has_plates {
            None => has_plates = Some(page_has_pm),
            Some(prev) if prev != page_has_pm => {
                return Err(Error::SemanticViolation {
                    path: "$.pages".to_string(),
                    detail:
                        "plate_mismatches must be uniformly present across all rasterized pages"
                            .to_string(),
                });
            }
            Some(_) => {}
        }
        if let Some(pm) = r.plate_mismatches {
            plate_mismatches = checked_add_u64(plate_mismatches, pm)?;
        }
    }

    let summary = PageRasterMetrics {
        dpi: dpi.unwrap_or(300),
        total_pixels,
        different_pixels,
        max_channel_delta,
        max_delta_e00: if has_delta_e == Some(true) {
            Some(normalize_zero(max_delta_e00))
        } else {
            None
        },
        plate_mismatches: if has_plates == Some(true) {
            Some(plate_mismatches)
        } else {
            None
        },
    };
    summary.validate("$.redraw_metrics.raster_summary")?;
    Ok(Some(summary))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum PairClassification {
    Same { dx: f64, dy: f64, norm: f64 },
    Moved { dx: f64, dy: f64, norm: f64 },
}

fn classify_atom_pair_exact(
    in_atom: &PageAtom,
    ref_atom: &PageAtom,
    tolerance_pt: TolerancePt,
    tol_dec: &ExactDec,
    fuel: &mut Fuel,
) -> Result<Option<PairClassification>> {
    if !fast_discrete_and_range_prefilter(in_atom, ref_atom) {
        return Ok(None);
    }

    fuel.step(32)?;
    let in_dec = AtomExactDec::from_atom(in_atom);
    let ref_dec = AtomExactDec::from_atom(ref_atom);
    let outcome =
        match evaluate_pair_exact(in_atom, &in_dec, ref_atom, &ref_dec, tol_dec, "pair", fuel) {
            Ok(outcome) => outcome,
            Err(Error::SemanticViolation { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };

    let dx = normalize_zero(outcome.derived_dx.to_f64());
    let dy = normalize_zero(outcome.derived_dy.to_f64());
    if !dx.is_finite() || !dy.is_finite() {
        return Ok(None);
    }
    let mut norm = shift_norm(dx, dy);
    if !norm.is_finite() {
        return Ok(None);
    }

    let tol = tolerance_pt.value();
    if outcome.is_same {
        if tolerance_pt.is_zero() {
            norm = 0.0;
        } else if norm > tol {
            norm = tol;
        }
        Ok(Some(PairClassification::Same { dx, dy, norm }))
    } else {
        if norm <= tol {
            let bumped = if tol == 0.0 {
                f64::from_bits(1)
            } else {
                tol.next_up()
            };
            if bumped.is_finite() && (bumped - norm).abs() <= 1e-6 {
                norm = bumped;
            } else {
                return Ok(None);
            }
        }
        Ok(Some(PairClassification::Moved { dx, dy, norm }))
    }
}

fn fast_discrete_and_range_prefilter(in_atom: &PageAtom, ref_atom: &PageAtom) -> bool {
    if in_atom.kind() != ref_atom.kind() {
        return false;
    }
    let t_in = in_atom.linear_transform();
    let t_ref = ref_atom.linear_transform();
    for i in 0..4 {
        let mag = t_in[i].abs().max(t_ref[i].abs());
        if (t_in[i] - t_ref[i]).abs() > 1e-7 + 1e-12 * mag {
            return false;
        }
    }
    match (in_atom, ref_atom) {
        (
            PageAtom::GlyphRun {
                text: t1,
                glyph_count: gc1,
                font_id: f1,
                outline_digest_sha256: o1,
                font_size_pt: fs1,
                advance_pt: adv1,
                ..
            },
            PageAtom::GlyphRun {
                text: t2,
                glyph_count: gc2,
                font_id: f2,
                outline_digest_sha256: o2,
                font_size_pt: fs2,
                advance_pt: adv2,
                ..
            },
        ) => {
            if t1 != t2 || gc1 != gc2 || f1 != f2 || o1 != o2 {
                return false;
            }
            if (*fs1 - *fs2).abs() > 1e-4 + 1e-12 * fs1.abs().max(fs2.abs()) {
                return false;
            }
            if (*adv1 - *adv2).abs() > 1e-4 + 1e-12 * adv1.abs().max(adv2.abs()) {
                return false;
            }
        }
        (
            PageAtom::VectorPath {
                paint_op: p1,
                segment_count: s1,
                path_digest_sha256: d1,
                color_space: c1,
                ..
            },
            PageAtom::VectorPath {
                paint_op: p2,
                segment_count: s2,
                path_digest_sha256: d2,
                color_space: c2,
                ..
            },
        ) => {
            if p1.tag() != p2.tag() || s1 != s2 || d1 != d2 || c1 != c2 {
                return false;
            }
            match (p1.stroke_width_pt(), p2.stroke_width_pt()) {
                (None, None) => {}
                (Some(w1), Some(w2)) => {
                    if (w1 - w2).abs() > 1e-4 + 1e-12 * w1.abs().max(w2.abs()) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        (
            PageAtom::RasterImage {
                pixel_width: w1,
                pixel_height: h1,
                pixel_digest_sha256: d1,
                color_space: c1,
                effective_dpi: dpi1,
                ..
            },
            PageAtom::RasterImage {
                pixel_width: w2,
                pixel_height: h2,
                pixel_digest_sha256: d2,
                color_space: c2,
                effective_dpi: dpi2,
                ..
            },
        ) => {
            if w1 != w2 || h1 != h2 || d1 != d2 || c1 != c2 {
                return false;
            }
            if (*dpi1 - *dpi2).abs() > 1e-4 + 1e-12 * dpi1.abs().max(dpi2.abs()) {
                return false;
            }
        }
        (
            PageAtom::Clip {
                clip_rule: r1,
                path_digest_sha256: d1,
                ..
            },
            PageAtom::Clip {
                clip_rule: r2,
                path_digest_sha256: d2,
                ..
            },
        ) => {
            if r1 != r2 || d1 != d2 {
                return false;
            }
        }
        _ => return false,
    }
    true
}

pub(crate) fn match_atoms_without_visibility(
    input_atoms: &[PageAtom],
    reference_atoms: &[PageAtom],
    tolerance_pt: TolerancePt,
    rules: &MatcherRules,
    fuel: &mut Fuel,
) -> Result<PageMatchResult> {
    match_atoms_internal(
        &MatchInput {
            input_atoms,
            reference_atoms,
            in_clips: None,
            ref_clips: None,
            tolerance_pt,
            rules,
            enforce_visibility: false,
        },
        fuel,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ClipSig {
    depth: u32,
    hash: u64,
}

fn compute_clip_sigs(
    atoms: &[PageAtom],
    clip_parents: Option<&[Option<ClipLink>]>,
    fuel: &mut Fuel,
) -> Result<BoundedVec<ClipSig>> {
    let mut sigs: BoundedVec<ClipSig> = BoundedVec::new();
    sigs.try_reserve_exact(atoms.len(), fuel)?;
    let Some(parents) = clip_parents else {
        for _ in 0..atoms.len() {
            sigs.push(ClipSig { depth: 0, hash: 0 }, fuel)?;
        }
        return Ok(sigs);
    };
    for &parent in parents.iter().take(atoms.len()) {
        fuel.step(1)?;
        let Some(p) = parent else {
            sigs.push(ClipSig { depth: 0, hash: 0 }, fuel)?;
            continue;
        };
        let p = p.index;
        let parent_sig = sigs[p];
        let mut h = parent_sig.hash ^ 0x9e37_79b9_7f4a_7c15;
        if let PageAtom::Clip {
            clip_rule,
            path_digest_sha256,
            ..
        } = &atoms[p]
        {
            h = fnv_mix(h, &[*clip_rule as u8]);
            h = fnv_mix(h, path_digest_sha256.as_bytes());
        }
        sigs.push(
            ClipSig {
                depth: parent_sig.depth + 1,
                hash: h,
            },
            fuel,
        )?;
    }
    Ok(sigs)
}

struct ClipMatchPair<'a> {
    in_atoms: &'a [PageAtom],
    in_parents: &'a [Option<ClipLink>],
    in_idx: usize,
    ref_atoms: &'a [PageAtom],
    ref_parents: &'a [Option<ClipLink>],
    ref_idx: usize,
    exact_zero: bool,
}

fn clips_match_exact(pair: &ClipMatchPair<'_>, fuel: &mut Fuel) -> Result<bool> {
    let in_atoms = pair.in_atoms;
    let in_parents = pair.in_parents;
    let in_idx = pair.in_idx;
    let ref_atoms = pair.ref_atoms;
    let ref_parents = pair.ref_parents;
    let ref_idx = pair.ref_idx;
    let exact_zero = pair.exact_zero;
    let mut ci = in_parents[in_idx];
    let mut cr = ref_parents[ref_idx];
    if ci.is_none() && cr.is_none() {
        return Ok(true);
    }
    let inner = |atom: &PageAtom, [x0, y0, x1, y1]: [f64; 4]| {
        let b = atom.bbox_pt();
        b.x0() >= x0 && b.y0() >= y0 && b.x1() <= x1 && b.y1() <= y1
    };
    let ip = in_atoms[in_idx].canonical_point().as_array();
    let rp = ref_atoms[ref_idx].canonical_point().as_array();
    let ib = in_atoms[in_idx].bbox_pt().as_array();
    let rb = ref_atoms[ref_idx].bbox_pt().as_array();
    let corner_eps = if exact_zero {
        ExactDec::zero()
    } else {
        ExactDec::from_pow10(-6)
    };

    loop {
        match (ci, cr) {
            (None, None) => return Ok(true),
            (Some(a), Some(b)) => {
                fuel.step(1)?;
                if a.chain == b.chain
                    && ((ip == rp && ib == rb)
                        || (inner(&in_atoms[in_idx], a.bounds)
                            && inner(&ref_atoms[ref_idx], b.bounds)))
                {
                    return Ok(true);
                }
                let (i_c, r_c) = (a.index, b.index);
                let (
                    PageAtom::Clip {
                        clip_rule: r1,
                        path_digest_sha256: d1,
                        bbox_pt: b1,
                        ..
                    },
                    PageAtom::Clip {
                        clip_rule: r2,
                        path_digest_sha256: d2,
                        bbox_pt: b2,
                        ..
                    },
                ) = (&in_atoms[i_c], &ref_atoms[r_c])
                else {
                    return Ok(false);
                };
                if r1 != r2 || d1 != d2 {
                    return Ok(false);
                }
                let l1 = in_atoms[i_c].linear_transform();
                let l2 = ref_atoms[r_c].linear_transform();
                if l1 != l2 {
                    fuel.step(32)?;
                    for k in 0..4 {
                        let diff = ExactDec::from_wire_f64(l1[k])
                            .sub(&ExactDec::from_wire_f64(l2[k]))
                            .abs();
                        if exact_zero
                            || diff.cmp_exact(&ExactDec::from_pow10(-9)) == Ordering::Greater
                        {
                            return Ok(false);
                        }
                    }
                }
                let page_clip = b1 == b2
                    && ((ip == rp && ib == rb)
                        || (inner(&in_atoms[in_idx], b1.as_array())
                            && inner(&ref_atoms[ref_idx], b2.as_array())));
                if !page_clip {
                    fuel.step(64)?;
                    for (k, (a, b)) in b1.as_array().into_iter().zip(b2.as_array()).enumerate() {
                        let rel1 =
                            ExactDec::from_wire_f64(a).sub(&ExactDec::from_wire_f64(ip[k & 1]));
                        let rel2 =
                            ExactDec::from_wire_f64(b).sub(&ExactDec::from_wire_f64(rp[k & 1]));
                        let cuts = |edge: f64, atom: f64| {
                            if k < 2 { edge > atom } else { edge < atom }
                        };
                        if (cuts(a, ib[k]) || cuts(b, rb[k]))
                            && (cuts(a, ib[k]) != cuts(b, rb[k])
                                || rel1.cmp_exact(&rel2) != Ordering::Equal)
                        {
                            return Ok(false);
                        }
                        if rel1.sub(&rel2).abs().cmp_exact(&corner_eps) == Ordering::Greater {
                            return Ok(false);
                        }
                    }
                }
                ci = in_parents[i_c];
                cr = ref_parents[r_c];
            }
            _ => return Ok(false),
        }
    }
}

fn scan_clipped_out_atoms(
    atoms: &[PageAtom],
    clip_parents: &[Option<ClipLink>],
    report: &mut PageVisibilityReport,
    hazards: &mut BoundedVec<VisibilityHazard>,
    fuel: &mut Fuel,
) -> Result<()> {
    for (idx, atom) in atoms.iter().enumerate() {
        let Some(link) = clip_parents[idx] else {
            continue;
        };
        fuel.step(1)?;
        let ab = atom.bbox_pt();
        let [x0, y0, x1, y1] = link.bounds;
        if x1 <= x0 || y1 <= y0 || ab.x1() <= x0 || ab.x0() >= x1 || ab.y1() <= y0 || ab.y0() >= y1
        {
            report.clipped_out_atoms += 1;
            hazards.push(
                VisibilityHazard {
                    kind: VisibilityHazardKind::ClippedOut,
                    atom_id: atom.atom_id().clone(),
                    occluder_atom_id: Some(atoms[link.index].atom_id().clone()),
                },
                fuel,
            )?;
        }
    }
    Ok(())
}

fn is_occluding_atom(atom: &PageAtom) -> bool {
    match atom {
        PageAtom::VectorPath { paint_op, .. } => !matches!(paint_op, PathPaintOp::Stroke { .. }),
        PageAtom::RasterImage { .. } => true,
        PageAtom::GlyphRun { .. } | PageAtom::Clip { .. } => false,
    }
}

fn sweep_overlaps(
    atoms: &[PageAtom],
    class: impl Fn(usize) -> Option<usize>,
    cross_class: bool,
    fuel: &mut Fuel,
    mut visit: impl FnMut(usize, usize, &mut Fuel) -> Result<()>,
) -> Result<()> {
    let mut rows = BoundedVec::new();
    rows.try_reserve_exact(atoms.len(), fuel)?;
    for (i, atom) in atoms.iter().enumerate() {
        if let Some(group) = class(i) {
            let b = atom.bbox_pt();
            if b.x0() < b.x1() && b.y0() < b.y1() {
                rows.push((i, group), fuel)?;
            }
        }
    }
    if rows.len() < 2 {
        return Ok(());
    }
    charge_sort_steps(rows.len(), fuel)?;
    rows.sort_unstable_by(|&(a, _), &(b, _)| {
        atoms[a]
            .bbox_pt()
            .y0()
            .total_cmp(&atoms[b].bbox_pt().y0())
            .then(a.cmp(&b))
    });
    let base = rows.len().next_power_of_two();
    let mut maxima = BoundedVec::new();
    maxima.try_reserve_exact(2 * base, fuel)?;
    for _ in 0..2 * base {
        maxima.push([f64::NEG_INFINITY; 2], fuel)?;
    }
    let mut events = BoundedVec::new();
    events.try_reserve_exact(rows.len() * 2, fuel)?;
    for (row, &(i, _)) in rows.iter().enumerate() {
        let b = atoms[i].bbox_pt();
        events.push((b.x0(), true, row), fuel)?;
        events.push((b.x1(), false, row), fuel)?;
    }
    charge_sort_steps(events.len(), fuel)?;
    events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut stack = BoundedVec::new();
    stack.try_reserve_exact(base.ilog2() as usize + 1, fuel)?;
    for &(_, start, row) in events.iter() {
        let (i, group) = rows[row];
        let b = atoms[i].bbox_pt();
        if start {
            let target = group ^ usize::from(cross_class);
            stack.push((1usize, 0usize, base), fuel)?;
            while let Some((node, lo, hi)) = stack.pop() {
                fuel.step(1)?;
                if lo >= rows.len()
                    || maxima[node][target] <= b.y0()
                    || atoms[rows[lo].0].bbox_pt().y0() >= b.y1()
                {
                    continue;
                }
                if hi - lo == 1 {
                    let j = rows[lo].0;
                    visit(i.min(j), i.max(j), fuel)?;
                } else {
                    let mid = (lo + hi) / 2;
                    stack.push((2 * node + 1, mid, hi), fuel)?;
                    stack.push((2 * node, lo, mid), fuel)?;
                }
            }
        }
        let mut node = base + row;
        maxima[node][group] = if start { b.y1() } else { f64::NEG_INFINITY };
        while node > 1 {
            fuel.step(1)?;
            node /= 2;
            let high = maxima[2 * node][group].max(maxima[2 * node + 1][group]);
            if maxima[node][group] == high {
                break;
            }
            maxima[node][group] = high;
        }
    }
    Ok(())
}

fn detect_occlusion_hazards(
    input_atoms: &[PageAtom],
    reference_atoms: &[PageAtom],
    matched_ref_for_in: &[Option<usize>],
    matched_in_for_ref: &[Option<usize>],
    report: &mut PageVisibilityReport,
    hazards: &mut BoundedVec<VisibilityHazard>,
    fuel: &mut Fuel,
) -> Result<BoundedVec<bool>> {
    let n_in = input_atoms.len();
    let mut demote_in: BoundedVec<bool> = BoundedVec::new();
    demote_in.try_reserve_exact(n_in, fuel)?;
    for _ in 0..n_in {
        demote_in.push(false, fuel)?;
    }

    let mut monotonic = true;
    let mut last_ref: Option<usize> = None;
    let mut has_unmatched_in_occluder = false;
    let mut has_unmatched_in_text = false;
    let mut has_any_in_occluder = false;
    for i in 0..n_in {
        fuel.step(1)?;
        if input_atoms[i].kind() == AtomKind::Clip {
            continue;
        }
        if is_occluding_atom(&input_atoms[i]) {
            has_any_in_occluder = true;
        }
        match matched_ref_for_in[i] {
            Some(r) => {
                if let Some(prev) = last_ref
                    && r < prev
                {
                    monotonic = false;
                }
                last_ref = Some(r);
            }
            None => {
                if is_occluding_atom(&input_atoms[i]) {
                    has_unmatched_in_occluder = true;
                } else if input_atoms[i].kind() == AtomKind::GlyphRun {
                    has_unmatched_in_text = true;
                }
            }
        }
    }

    let mut has_unmatched_ref_occluder = false;
    for j in 0..reference_atoms.len() {
        fuel.step(1)?;
        if reference_atoms[j].kind() != AtomKind::Clip
            && matched_in_for_ref[j].is_none()
            && is_occluding_atom(&reference_atoms[j])
        {
            has_unmatched_ref_occluder = true;
            break;
        }
    }

    let obscured_text = has_unmatched_in_text && has_any_in_occluder;
    if monotonic && !has_unmatched_in_occluder && !has_unmatched_ref_occluder && !obscured_text {
        return Ok(demote_in);
    }

    if !monotonic {
        sweep_overlaps(
            input_atoms,
            |i| {
                (matched_ref_for_in[i].is_some() && input_atoms[i].kind() != AtomKind::Clip)
                    .then_some(0)
            },
            false,
            fuel,
            |lower, upper, fuel| {
                if matched_ref_for_in[lower] > matched_ref_for_in[upper] {
                    report.paint_order_inversions += 1;
                    hazards.push(
                        VisibilityHazard {
                            kind: VisibilityHazardKind::PaintOrderOcclusion,
                            atom_id: input_atoms[lower].atom_id().clone(),
                            occluder_atom_id: Some(input_atoms[upper].atom_id().clone()),
                        },
                        fuel,
                    )?;
                    for (text, cover) in [(lower, upper), (upper, lower)] {
                        if input_atoms[text].kind() == AtomKind::GlyphRun
                            && is_occluding_atom(&input_atoms[cover])
                        {
                            demote_in[text] = true;
                        }
                    }
                }
                Ok(())
            },
        )?;
    }

    for (atoms, partners, is_input) in [
        (input_atoms, matched_ref_for_in, true),
        (reference_atoms, matched_in_for_ref, false),
    ] {
        if (is_input
            && !(has_unmatched_in_occluder || (has_unmatched_in_text && has_any_in_occluder)))
            || (!is_input && !has_unmatched_ref_occluder)
        {
            continue;
        }
        sweep_overlaps(
            atoms,
            |i| {
                if atoms[i].kind() == AtomKind::GlyphRun && (is_input || partners[i].is_some()) {
                    Some(0)
                } else if is_occluding_atom(&atoms[i])
                    && (partners[i].is_none() || (is_input && has_unmatched_in_text))
                {
                    Some(1)
                } else {
                    None
                }
            },
            true,
            fuel,
            |text, cover, fuel| {
                if atoms[text].kind() != AtomKind::GlyphRun
                    || partners[text].is_some() == partners[cover].is_some()
                {
                    return Ok(());
                }
                let input_idx = if is_input {
                    text
                } else if let Some(i) = partners[text] {
                    i
                } else {
                    return Ok(());
                };
                if partners[text].is_some() {
                    demote_in[input_idx] = true;
                }
                hazards
                    .push(
                        VisibilityHazard {
                            kind: VisibilityHazardKind::AddedOccluder,
                            atom_id: input_atoms[input_idx].atom_id().clone(),
                            occluder_atom_id: Some(atoms[cover].atom_id().clone()),
                        },
                        fuel,
                    )
                    .map_err(Into::into)
            },
        )?;
    }

    for &d in demote_in.iter() {
        if d {
            report.occluded_text_atoms += 1;
        }
    }
    Ok(demote_in)
}

struct MatchInput<'a> {
    input_atoms: &'a [PageAtom],
    reference_atoms: &'a [PageAtom],
    in_clips: Option<&'a [Option<ClipLink>]>,
    ref_clips: Option<&'a [Option<ClipLink>]>,
    tolerance_pt: TolerancePt,
    rules: &'a MatcherRules,
    enforce_visibility: bool,
}

fn match_atoms_internal(inp: &MatchInput<'_>, fuel: &mut Fuel) -> Result<PageMatchResult> {
    let input_atoms = inp.input_atoms;
    let reference_atoms = inp.reference_atoms;
    let in_clips = inp.in_clips;
    let ref_clips = inp.ref_clips;
    let tolerance_pt = inp.tolerance_pt;
    let rules = inp.rules;
    let enforce_visibility = inp.enforce_visibility;
    let n_in = input_atoms.len();
    let n_ref = reference_atoms.len();
    let tol_dec = ExactDec::from_wire_f64(tolerance_pt.value());

    let in_clip_sigs = compute_clip_sigs(input_atoms, in_clips, fuel)?;
    let ref_clip_sigs = compute_clip_sigs(reference_atoms, ref_clips, fuel)?;

    let mut matched_ref_for_in: BoundedVec<Option<(usize, PairClassification)>> = BoundedVec::new();
    matched_ref_for_in.try_reserve_exact(n_in, fuel)?;
    for _ in 0..n_in {
        matched_ref_for_in.push(None, fuel)?;
    }

    let mut ref_used: BoundedVec<bool> = BoundedVec::new();
    ref_used.try_reserve_exact(n_ref, fuel)?;
    for _ in 0..n_ref {
        ref_used.push(false, fuel)?;
    }

    {
        let mut in_order: BoundedVec<(u64, usize)> = BoundedVec::new();
        in_order.try_reserve_exact(n_in, fuel)?;
        for (i, atom) in input_atoms.iter().enumerate() {
            in_order.push((hash_exact_full(atom, in_clip_sigs[i]), i), fuel)?;
        }
        let mut ref_order: BoundedVec<(u64, usize)> = BoundedVec::new();
        ref_order.try_reserve_exact(n_ref, fuel)?;
        for (j, atom) in reference_atoms.iter().enumerate() {
            ref_order.push((hash_exact_full(atom, ref_clip_sigs[j]), j), fuel)?;
        }

        charge_sort_steps(n_in, fuel)?;
        in_order.sort_unstable_by(|&(ha, a), &(hb, b)| {
            ha.cmp(&hb)
                .then_with(|| in_clip_sigs[a].cmp(&in_clip_sigs[b]))
                .then_with(|| cmp_exact_full(&input_atoms[a], &input_atoms[b]))
                .then_with(|| a.cmp(&b))
        });
        charge_sort_steps(n_ref, fuel)?;
        ref_order.sort_unstable_by(|&(ha, a), &(hb, b)| {
            ha.cmp(&hb)
                .then_with(|| ref_clip_sigs[a].cmp(&ref_clip_sigs[b]))
                .then_with(|| cmp_exact_full(&reference_atoms[a], &reference_atoms[b]))
                .then_with(|| a.cmp(&b))
        });

        let mut i_ptr = 0usize;
        let mut j_ptr = 0usize;
        while i_ptr < n_in && j_ptr < n_ref {
            fuel.step(1)?;
            let (ha, ii) = in_order[i_ptr];
            let (hb, jj) = ref_order[j_ptr];
            let ord = ha
                .cmp(&hb)
                .then_with(|| in_clip_sigs[ii].cmp(&ref_clip_sigs[jj]))
                .then_with(|| cmp_exact_full(&input_atoms[ii], &reference_atoms[jj]));
            match ord {
                Ordering::Less => i_ptr += 1,
                Ordering::Greater => j_ptr += 1,
                Ordering::Equal => {
                    let clip_ok = match (in_clips, ref_clips) {
                        (Some(ic), Some(rc)) => clips_match_exact(
                            &ClipMatchPair {
                                in_atoms: input_atoms,
                                in_parents: ic,
                                in_idx: ii,
                                ref_atoms: reference_atoms,
                                ref_parents: rc,
                                ref_idx: jj,
                                exact_zero: tolerance_pt.is_zero(),
                            },
                            fuel,
                        )?,
                        _ => true,
                    };
                    if clip_ok {
                        matched_ref_for_in[ii] = Some((
                            jj,
                            PairClassification::Same {
                                dx: 0.0,
                                dy: 0.0,
                                norm: 0.0,
                            },
                        ));
                        ref_used[jj] = true;
                        i_ptr += 1;
                        j_ptr += 1;
                    } else {
                        i_ptr += 1;
                    }
                }
            }
        }
    }

    let mut rem_in: BoundedVec<usize> = BoundedVec::new();
    for (idx, slot) in matched_ref_for_in.iter().enumerate() {
        if slot.is_none() {
            rem_in.push(idx, fuel)?;
        }
    }
    let mut rem_ref: BoundedVec<usize> = BoundedVec::new();
    for (idx, &used) in ref_used.iter().enumerate() {
        if !used {
            rem_ref.push(idx, fuel)?;
        }
    }

    let ctx = MatchContext {
        input_atoms,
        reference_atoms,
        in_clips,
        ref_clips,
        tolerance_pt,
        tol_dec: &tol_dec,
    };
    if !tolerance_pt.is_zero() && !rem_in.is_empty() && !rem_ref.is_empty() {
        maximize_same(
            &ctx,
            &rem_in,
            &rem_ref,
            &mut matched_ref_for_in,
            &mut ref_used,
            fuel,
        )?;
    }

    let mut rem_in = rem_in.into_vec();
    let mut rem_ref = rem_ref.into_vec();
    rem_in.retain(|&i| matched_ref_for_in[i].is_none());
    rem_ref.retain(|&j| !ref_used[j]);
    if !rem_in.is_empty() && !rem_ref.is_empty() {
        charge_sort_steps(rem_in.len(), fuel)?;
        rem_in.sort_unstable_by(|&a, &b| {
            cmp_discrete_key(&input_atoms[a], &input_atoms[b])
                .then_with(|| in_clip_sigs[a].cmp(&in_clip_sigs[b]))
                .then_with(|| cmp_point(&input_atoms[a], &input_atoms[b]))
                .then_with(|| a.cmp(&b))
        });
        charge_sort_steps(rem_ref.len(), fuel)?;
        rem_ref.sort_unstable_by(|&a, &b| {
            cmp_discrete_key(&reference_atoms[a], &reference_atoms[b])
                .then_with(|| ref_clip_sigs[a].cmp(&ref_clip_sigs[b]))
                .then_with(|| cmp_point(&reference_atoms[a], &reference_atoms[b]))
                .then_with(|| a.cmp(&b))
        });

        let mut ri = 0usize;
        let mut rj = 0usize;
        while ri < rem_in.len() && rj < rem_ref.len() {
            fuel.step(1)?;
            let ord = cmp_discrete_key(&input_atoms[rem_in[ri]], &reference_atoms[rem_ref[rj]])
                .then_with(|| in_clip_sigs[rem_in[ri]].cmp(&ref_clip_sigs[rem_ref[rj]]));
            match ord {
                Ordering::Less => ri += 1,
                Ordering::Greater => rj += 1,
                Ordering::Equal => {
                    let in_start = ri;
                    while ri < rem_in.len()
                        && cmp_discrete_key(
                            &input_atoms[rem_in[in_start]],
                            &input_atoms[rem_in[ri]],
                        ) == Ordering::Equal
                        && in_clip_sigs[rem_in[in_start]] == in_clip_sigs[rem_in[ri]]
                    {
                        ri += 1;
                    }
                    let ref_start = rj;
                    while rj < rem_ref.len()
                        && cmp_discrete_key(
                            &reference_atoms[rem_ref[ref_start]],
                            &reference_atoms[rem_ref[rj]],
                        ) == Ordering::Equal
                        && ref_clip_sigs[rem_ref[ref_start]] == ref_clip_sigs[rem_ref[rj]]
                    {
                        rj += 1;
                    }
                    match_bucket_attr_kdtree(
                        &rem_in[in_start..ri],
                        &rem_ref[ref_start..rj],
                        &ctx,
                        &mut matched_ref_for_in,
                        &mut ref_used,
                        fuel,
                    )?;
                }
            }
        }
    }

    let mut visibility = PageVisibilityReport::default();
    if enforce_visibility {
        let mut hazards: BoundedVec<VisibilityHazard> = BoundedVec::new();
        if let Some(ic) = in_clips {
            scan_clipped_out_atoms(input_atoms, ic, &mut visibility, &mut hazards, fuel)?;
        }

        let mut clip_mismatch_count = 0u64;
        if let (Some(ic), Some(rc)) = (in_clips, ref_clips) {
            let mut unmatched_in: BoundedVec<usize> = BoundedVec::new();
            let mut unmatched_ref: BoundedVec<usize> = BoundedVec::new();
            for (i, slot) in matched_ref_for_in.iter().enumerate() {
                if slot.is_none() {
                    unmatched_in.push(i, fuel)?;
                }
            }
            for (j, &used) in ref_used.iter().enumerate() {
                if !used {
                    unmatched_ref.push(j, fuel)?;
                }
            }
            if !unmatched_in.is_empty() && !unmatched_ref.is_empty() {
                charge_sort_steps(unmatched_in.len(), fuel)?;
                unmatched_in.sort_unstable_by(|&a, &b| {
                    cmp_discrete_key(&input_atoms[a], &input_atoms[b]).then_with(|| a.cmp(&b))
                });
                charge_sort_steps(unmatched_ref.len(), fuel)?;
                unmatched_ref.sort_unstable_by(|&a, &b| {
                    cmp_discrete_key(&reference_atoms[a], &reference_atoms[b])
                        .then_with(|| a.cmp(&b))
                });
                let mut ui = 0usize;
                let mut uj = 0usize;
                while ui < unmatched_in.len() && uj < unmatched_ref.len() {
                    fuel.step(1)?;
                    let ia = unmatched_in[ui];
                    let rb = unmatched_ref[uj];
                    match cmp_discrete_key(&input_atoms[ia], &reference_atoms[rb]) {
                        Ordering::Less => ui += 1,
                        Ordering::Greater => uj += 1,
                        Ordering::Equal => {
                            if classify_atom_pair_exact(
                                &input_atoms[ia],
                                &reference_atoms[rb],
                                tolerance_pt,
                                &tol_dec,
                                fuel,
                            )?
                            .is_some()
                                && !clips_match_exact(
                                    &ClipMatchPair {
                                        in_atoms: input_atoms,
                                        in_parents: ic,
                                        in_idx: ia,
                                        ref_atoms: reference_atoms,
                                        ref_parents: rc,
                                        ref_idx: rb,
                                        exact_zero: tolerance_pt.is_zero(),
                                    },
                                    fuel,
                                )?
                            {
                                clip_mismatch_count += 1;
                                hazards.push(
                                    VisibilityHazard {
                                        kind: VisibilityHazardKind::ClipMismatch,
                                        atom_id: input_atoms[ia].atom_id().clone(),
                                        occluder_atom_id: input_atoms[ia].clip_id().cloned(),
                                    },
                                    fuel,
                                )?;
                            }
                            ui += 1;
                            uj += 1;
                        }
                    }
                }
            }
        }
        visibility.clip_mismatches = clip_mismatch_count;

        let mut matched_ref_idx: BoundedVec<Option<usize>> = BoundedVec::new();
        matched_ref_idx.try_reserve_exact(n_in, fuel)?;
        let mut matched_in_idx: BoundedVec<Option<usize>> = BoundedVec::new();
        matched_in_idx.try_reserve_exact(n_ref, fuel)?;
        for _ in 0..n_ref {
            matched_in_idx.push(None, fuel)?;
        }
        for (i, slot) in matched_ref_for_in.iter().enumerate() {
            match slot {
                Some((j, _)) => {
                    matched_ref_idx.push(Some(*j), fuel)?;
                    matched_in_idx[*j] = Some(i);
                }
                None => matched_ref_idx.push(None, fuel)?,
            }
        }

        let demote_in = detect_occlusion_hazards(
            input_atoms,
            reference_atoms,
            &matched_ref_idx,
            &matched_in_idx,
            &mut visibility,
            &mut hazards,
            fuel,
        )?;
        for (i, &demote) in demote_in.iter().enumerate() {
            if demote && let Some((j, _)) = matched_ref_for_in[i] {
                matched_ref_for_in[i] = None;
                ref_used[j] = false;
            }
        }
        visibility.hazards = hazards.into_vec();
    }

    let unmatched_ref_count = ref_used.iter().filter(|&&u| !u).count();
    let mut ledger: BoundedVec<LedgerEntry> = BoundedVec::new();
    ledger.try_reserve_exact(n_in.saturating_add(unmatched_ref_count), fuel)?;
    let mut same_count = 0u64;
    let mut moved_count = 0u64;
    let mut input_only_count = 0u64;
    let mut reference_only_count = 0u64;
    let mut max_shift_pt = 0.0f64;

    for (i, atom) in input_atoms.iter().enumerate() {
        fuel.step(1)?;
        match matched_ref_for_in[i] {
            Some((j, PairClassification::Same { dx, dy, norm })) => {
                same_count += 1;
                if norm > max_shift_pt {
                    max_shift_pt = norm;
                }
                ledger.push(
                    LedgerEntry::Same {
                        atom_kind: atom.kind(),
                        input_atom_id: atom.atom_id().clone(),
                        reference_atom_id: reference_atoms[j].atom_id().clone(),
                        shift_pt: Point2D::new(dx, dy)?,
                        shift_norm_pt: norm,
                    },
                    fuel,
                )?;
            }
            Some((j, PairClassification::Moved { dx, dy, norm })) => {
                moved_count += 1;
                if norm > max_shift_pt {
                    max_shift_pt = norm;
                }
                ledger.push(
                    LedgerEntry::Moved {
                        atom_kind: atom.kind(),
                        input_atom_id: atom.atom_id().clone(),
                        reference_atom_id: reference_atoms[j].atom_id().clone(),
                        shift_pt: Point2D::new(dx, dy)?,
                        shift_norm_pt: norm,
                        rule: rules.moved_rule.clone(),
                    },
                    fuel,
                )?;
            }
            None => {
                input_only_count += 1;
                ledger.push(
                    LedgerEntry::InputOnly {
                        atom_kind: atom.kind(),
                        input_atom_id: atom.atom_id().clone(),
                        bbox_pt: atom.bbox_pt(),
                        rule: rules.input_only_rule.clone(),
                    },
                    fuel,
                )?;
            }
        }
    }

    for (j, atom) in reference_atoms.iter().enumerate() {
        if !ref_used[j] {
            fuel.step(1)?;
            reference_only_count += 1;
            ledger.push(
                LedgerEntry::ReferenceOnly {
                    atom_kind: atom.kind(),
                    reference_atom_id: atom.atom_id().clone(),
                    bbox_pt: atom.bbox_pt(),
                    rule: rules.reference_only_rule.clone(),
                },
                fuel,
            )?;
        }
    }

    let summary = PageSummary {
        input_atom_count: n_in as u64,
        reference_atom_count: n_ref as u64,
        same_count,
        moved_count,
        input_only_count,
        reference_only_count,
        max_shift_pt: normalize_zero(max_shift_pt),
    };

    Ok(PageMatchResult {
        ledger: ledger.into_vec(),
        summary,
        visibility,
    })
}

struct MatchContext<'a> {
    input_atoms: &'a [PageAtom],
    reference_atoms: &'a [PageAtom],
    in_clips: Option<&'a [Option<ClipLink>]>,
    ref_clips: Option<&'a [Option<ClipLink>]>,
    tolerance_pt: TolerancePt,
    tol_dec: &'a ExactDec,
}

impl MatchContext<'_> {
    fn classify_pair(
        &self,
        in_idx: usize,
        ref_idx: usize,
        fuel: &mut Fuel,
    ) -> Result<Option<PairClassification>> {
        let Some(cls) = classify_atom_pair_exact(
            &self.input_atoms[in_idx],
            &self.reference_atoms[ref_idx],
            self.tolerance_pt,
            self.tol_dec,
            fuel,
        )?
        else {
            return Ok(None);
        };
        if let (Some(ic), Some(rc)) = (self.in_clips, self.ref_clips) {
            let exact_zero =
                self.tolerance_pt.is_zero() && matches!(cls, PairClassification::Same { .. });
            if !clips_match_exact(
                &ClipMatchPair {
                    in_atoms: self.input_atoms,
                    in_parents: ic,
                    in_idx,
                    ref_atoms: self.reference_atoms,
                    ref_parents: rc,
                    ref_idx,
                    exact_zero,
                },
                fuel,
            )? {
                return Ok(None);
            }
        }
        Ok(Some(cls))
    }
}

const ATTR_DIMS: usize = 10;
const ATTR_EPS: [f64; ATTR_DIMS] = [1e-9, 1e-9, 1e-9, 1e-9, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6];
const DIRECT_SUBTRACTION_LIMIT: f64 = 1e6;

fn atom_attr_vec(atom: &PageAtom, fuel: &mut Fuel) -> Result<[f64; ATTR_DIMS]> {
    let l = atom.linear_transform();
    let p = atom.canonical_point();
    let b = atom.bbox_pt();
    let max_coord = p
        .x()
        .abs()
        .max(p.y().abs())
        .max(b.x0().abs())
        .max(b.y0().abs())
        .max(b.x1().abs())
        .max(b.y1().abs());
    let (rx0, ry0, rx1, ry1) = if max_coord < DIRECT_SUBTRACTION_LIMIT {
        (
            normalize_zero(b.x0() - p.x()),
            normalize_zero(b.y0() - p.y()),
            normalize_zero(b.x1() - p.x()),
            normalize_zero(b.y1() - p.y()),
        )
    } else {
        fuel.step(32)?;
        let px = ExactDec::from_wire_f64(p.x());
        let py = ExactDec::from_wire_f64(p.y());
        (
            normalize_zero(ExactDec::from_wire_f64(b.x0()).sub(&px).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.y0()).sub(&py).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.x1()).sub(&px).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.y1()).sub(&py).to_f64()),
        )
    };
    let (k0, k1) = match atom {
        PageAtom::GlyphRun {
            font_size_pt,
            advance_pt,
            ..
        } => (normalize_zero(*font_size_pt), normalize_zero(*advance_pt)),
        PageAtom::VectorPath { paint_op, .. } => (
            normalize_zero(paint_op.stroke_width_pt().unwrap_or(0.0)),
            0.0,
        ),
        PageAtom::RasterImage { effective_dpi, .. } => (normalize_zero(*effective_dpi), 0.0),
        PageAtom::Clip { .. } => (0.0, 0.0),
    };
    Ok([
        normalize_zero(l[0]),
        normalize_zero(l[1]),
        normalize_zero(l[2]),
        normalize_zero(l[3]),
        rx0,
        ry0,
        rx1,
        ry1,
        k0,
        k1,
    ])
}

fn maximize_same(
    ctx: &MatchContext<'_>,
    free_inputs: &[usize],
    free_refs: &[usize],
    pairs: &mut [Option<(usize, PairClassification)>],
    used: &mut [bool],
    fuel: &mut Fuel,
) -> Result<()> {
    let r = ctx.tolerance_pt.value().next_up();
    let strip = |x: f64| normalize_zero((x / r).floor());
    let point = |j: usize| ctx.reference_atoms[j].canonical_point();
    let mut remaining = free_refs.len();
    for (&i, &j) in free_inputs.iter().zip(free_refs) {
        let a = ctx.input_atoms[i].canonical_point();
        let b = point(j);
        if (a.x() - b.x()).abs() <= r
            && (a.y() - b.y()).abs() <= r
            && let Some(cls @ PairClassification::Same { .. }) = ctx.classify_pair(i, j, fuel)?
        {
            pairs[i] = Some((j, cls));
            used[j] = true;
            remaining -= 1;
        }
    }
    if remaining == 0 || free_inputs.iter().all(|&i| pairs[i].is_some()) {
        return Ok(());
    }
    let mut index = BoundedVec::new();
    let mut owner = BoundedVec::new();
    let mut parent = BoundedVec::new();
    index.try_reserve_exact(used.len(), fuel)?;
    owner.try_reserve_exact(used.len(), fuel)?;
    parent.try_reserve_exact(used.len(), fuel)?;
    for j in 0..used.len() {
        index.push(j, fuel)?;
        owner.push(usize::MAX, fuel)?;
        parent.push(None, fuel)?;
    }
    for (i, pair) in pairs.iter().enumerate() {
        if let Some((j, _)) = pair {
            owner[*j] = i;
        }
    }
    charge_sort_steps(index.len(), fuel)?;
    index.sort_unstable_by(|&a, &b| {
        strip(point(a).x())
            .total_cmp(&strip(point(b).x()))
            .then_with(|| point(a).y().total_cmp(&point(b).y()))
            .then(a.cmp(&b))
    });
    let levels = index.len().ilog2() as usize + 1;
    let mut queue = BoundedVec::new();
    let mut visited = BoundedVec::new();
    for &start in free_inputs {
        if remaining == 0 {
            break;
        }
        if pairs[start].is_some() {
            continue;
        }
        queue.push(start, fuel)?;
        let mut head = 0;
        'search: while head < queue.len() {
            let i = queue[head];
            head += 1;
            let p = ctx.input_atoms[i].canonical_point();
            let x0 = strip((p.x() - r).next_down());
            let x1 = strip((p.x() + r).next_up());
            let y0 = (p.y() - r).next_down();
            let y1 = (p.y() + r).next_up();
            fuel.step(levels)?;
            let mut pos = index.partition_point(|&j| strip(point(j).x()) < x0);
            while pos < index.len() {
                let col = strip(point(index[pos]).x());
                if col > x1 {
                    break;
                }
                fuel.step(2 * levels)?;
                let end = pos + index[pos..].partition_point(|&j| strip(point(j).x()) <= col);
                let lo = pos + index[pos..end].partition_point(|&j| point(j).y() < y0);
                for &j in &index[lo..end] {
                    fuel.step(1)?;
                    if point(j).y() > y1 {
                        break;
                    }
                    if parent[j].is_some() || owner[j] == i {
                        continue;
                    }
                    let Some(cls @ PairClassification::Same { .. }) =
                        ctx.classify_pair(i, j, fuel)?
                    else {
                        continue;
                    };
                    parent[j] = Some((i, cls));
                    visited.push(j, fuel)?;
                    if owner[j] != usize::MAX {
                        queue.push(owner[j], fuel)?;
                        continue;
                    }
                    used[j] = true;
                    remaining -= 1;
                    let mut v = j;
                    while let Some((u, cls)) = parent[v] {
                        owner[v] = u;
                        let Some((previous, _)) = pairs[u].replace((v, cls)) else {
                            break;
                        };
                        v = previous;
                    }
                    break 'search;
                }
                pos = end;
            }
        }
        while queue.pop().is_some() {}
        while let Some(j) = visited.pop() {
            parent[j] = None;
        }
    }
    Ok(())
}

fn match_bucket_attr_kdtree(
    in_indices: &[usize],
    ref_indices: &[usize],
    ctx: &MatchContext<'_>,
    matched_ref_for_in: &mut [Option<(usize, PairClassification)>],
    ref_used: &mut [bool],
    fuel: &mut Fuel,
) -> Result<()> {
    if in_indices.len() == 1 && ref_indices.len() == 1 {
        let ii = in_indices[0];
        let jj = ref_indices[0];
        if let Some(cls) = ctx.classify_pair(ii, jj, fuel)? {
            matched_ref_for_in[ii] = Some((jj, cls));
            ref_used[jj] = true;
        }
        return Ok(());
    }

    let mut ref_attrs: BoundedVec<[f64; ATTR_DIMS]> = BoundedVec::new();
    ref_attrs.try_reserve_exact(ref_indices.len(), fuel)?;
    for &jj in ref_indices {
        fuel.step(1)?;
        ref_attrs.push(atom_attr_vec(&ctx.reference_atoms[jj], fuel)?, fuel)?;
    }

    let mut tree = AttrKdTree::build(ref_indices, &ref_attrs, ctx.reference_atoms, fuel)?;

    for &ii in in_indices {
        if tree.alive_count() == 0 {
            break;
        }
        let p = ctx.input_atoms[ii].canonical_point();
        let query = KdQuery {
            qx: p.x(),
            qy: p.y(),
            q_attrs: atom_attr_vec(&ctx.input_atoms[ii], fuel)?,
            in_idx: ii,
        };
        if let Some((nid, cls)) = tree.nearest_within(&query, ctx, fuel)? {
            let jj = tree.ref_index(nid);
            tree.mark_dead(nid);
            matched_ref_for_in[ii] = Some((jj, cls));
            ref_used[jj] = true;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct AttrKdNode {
    ref_idx: usize,
    x: f64,
    y: f64,
    order: u64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    min_a: [f64; ATTR_DIMS],
    max_a: [f64; ATTR_DIMS],
    alive: bool,
    alive_count: u32,
    min_alive_order: u64,
    left: u32,
    right: u32,
    parent: u32,
}

const NO_NODE: u32 = u32::MAX;

struct KdQuery {
    qx: f64,
    qy: f64,
    q_attrs: [f64; ATTR_DIMS],
    in_idx: usize,
}

struct AttrKdTree {
    nodes: BoundedVec<AttrKdNode>,
    root: u32,
}

impl AttrKdTree {
    fn build(
        ref_indices: &[usize],
        ref_attrs: &[[f64; ATTR_DIMS]],
        reference_atoms: &[PageAtom],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        let n = ref_indices.len();
        let mut work: BoundedVec<usize> = BoundedVec::new();
        work.try_reserve_exact(n, fuel)?;
        for local_idx in 0..n {
            work.push(local_idx, fuel)?;
        }

        let mut nodes: BoundedVec<AttrKdNode> = BoundedVec::new();
        nodes.try_reserve_exact(n, fuel)?;
        let mut stack: BoundedVec<(usize, usize, u8, u32, bool)> = BoundedVec::new();
        let max_stack = (n.max(1).ilog2() as usize + 6) * 2;
        stack.try_reserve_exact(max_stack, fuel)?;
        stack.push((0, n, 0, NO_NODE, false), fuel)?;

        let mut root = NO_NODE;
        let mut build_order: BoundedVec<u32> = BoundedVec::new();
        build_order.try_reserve_exact(n, fuel)?;

        while let Some((lo, hi, depth_mod, parent, is_right)) = stack.pop() {
            if lo >= hi {
                continue;
            }
            fuel.step((hi - lo).max(1))?;

            let mut min_a = ref_attrs[work[lo]];
            let mut max_a = min_a;
            for &loc in &work[lo + 1..hi] {
                let a = ref_attrs[loc];
                for m in 0..ATTR_DIMS {
                    if a[m] < min_a[m] {
                        min_a[m] = a[m];
                    }
                    if a[m] > max_a[m] {
                        max_a[m] = a[m];
                    }
                }
            }

            let mut split_attr: Option<usize> = None;
            let mut best_norm_spread = 0.0f64;
            for m in 0..ATTR_DIMS {
                let spread = max_a[m] - min_a[m];
                if spread > ATTR_EPS[m] {
                    let norm_spread = spread / ATTR_EPS[m];
                    if norm_spread > best_norm_spread {
                        best_norm_spread = norm_spread;
                        split_attr = Some(m);
                    }
                }
            }
            if split_attr.is_none() && depth_mod == 2 {
                for m in 0..ATTR_DIMS {
                    let spread = max_a[m] - min_a[m];
                    if spread > 0.0 {
                        let norm_spread = spread / ATTR_EPS[m];
                        if norm_spread > best_norm_spread {
                            best_norm_spread = norm_spread;
                            split_attr = Some(m);
                        }
                    }
                }
            }

            let mid = lo + (hi - lo) / 2;
            let slice = &mut work[lo..hi];
            let local_mid = mid - lo;
            if let Some(attr_dim) = split_attr {
                slice.select_nth_unstable_by(local_mid, |&la, &lb| {
                    ref_attrs[la][attr_dim]
                        .total_cmp(&ref_attrs[lb][attr_dim])
                        .then_with(|| ref_indices[la].cmp(&ref_indices[lb]))
                });
            } else {
                let axis = depth_mod & 1;
                slice.select_nth_unstable_by(local_mid, |&la, &lb| {
                    let pa = reference_atoms[ref_indices[la]].canonical_point();
                    let pb = reference_atoms[ref_indices[lb]].canonical_point();
                    let primary = if axis == 0 {
                        pa.x()
                            .total_cmp(&pb.x())
                            .then_with(|| pa.y().total_cmp(&pb.y()))
                    } else {
                        pa.y()
                            .total_cmp(&pb.y())
                            .then_with(|| pa.x().total_cmp(&pb.x()))
                    };
                    primary.then_with(|| ref_indices[la].cmp(&ref_indices[lb]))
                });
            }

            let loc = work[mid];
            let r_idx = ref_indices[loc];
            let p = reference_atoms[r_idx].canonical_point();
            let order = reference_atoms[r_idx].paint_order();
            let a = ref_attrs[loc];
            let node_id = nodes.len() as u32;
            nodes.push(
                AttrKdNode {
                    ref_idx: r_idx,
                    x: p.x(),
                    y: p.y(),
                    order,
                    min_x: p.x(),
                    max_x: p.x(),
                    min_y: p.y(),
                    max_y: p.y(),
                    min_a: a,
                    max_a: a,
                    alive: true,
                    alive_count: 1,
                    min_alive_order: order,
                    left: NO_NODE,
                    right: NO_NODE,
                    parent,
                },
                fuel,
            )?;
            build_order.push(node_id, fuel)?;
            if parent == NO_NODE {
                root = node_id;
            } else if is_right {
                nodes[parent as usize].right = node_id;
            } else {
                nodes[parent as usize].left = node_id;
            }
            let next_depth = (depth_mod + 1) % 3;
            if mid + 1 < hi {
                stack.push((mid + 1, hi, next_depth, node_id, true), fuel)?;
            }
            if lo < mid {
                stack.push((lo, mid, next_depth, node_id, false), fuel)?;
            }
        }

        for &nid in build_order.iter().rev() {
            let n_idx = nid as usize;
            let left = nodes[n_idx].left;
            let right = nodes[n_idx].right;
            let mut min_x = nodes[n_idx].x;
            let mut max_x = nodes[n_idx].x;
            let mut min_y = nodes[n_idx].y;
            let mut max_y = nodes[n_idx].y;
            let mut min_a = nodes[n_idx].min_a;
            let mut max_a = nodes[n_idx].max_a;
            let mut alive_count = 1u32;
            let mut min_alive_order = nodes[n_idx].order;
            for child in [left, right] {
                if child != NO_NODE {
                    let c = nodes[child as usize];
                    if c.min_x < min_x {
                        min_x = c.min_x;
                    }
                    if c.max_x > max_x {
                        max_x = c.max_x;
                    }
                    if c.min_y < min_y {
                        min_y = c.min_y;
                    }
                    if c.max_y > max_y {
                        max_y = c.max_y;
                    }
                    for m in 0..ATTR_DIMS {
                        if c.min_a[m] < min_a[m] {
                            min_a[m] = c.min_a[m];
                        }
                        if c.max_a[m] > max_a[m] {
                            max_a[m] = c.max_a[m];
                        }
                    }
                    alive_count += c.alive_count;
                    if c.min_alive_order < min_alive_order {
                        min_alive_order = c.min_alive_order;
                    }
                }
            }
            nodes[n_idx].min_x = min_x;
            nodes[n_idx].max_x = max_x;
            nodes[n_idx].min_y = min_y;
            nodes[n_idx].max_y = max_y;
            nodes[n_idx].min_a = min_a;
            nodes[n_idx].max_a = max_a;
            nodes[n_idx].alive_count = alive_count;
            nodes[n_idx].min_alive_order = min_alive_order;
        }

        Ok(Self { nodes, root })
    }

    fn alive_count(&self) -> u32 {
        if self.root == NO_NODE {
            0
        } else {
            self.nodes[self.root as usize].alive_count
        }
    }

    fn ref_index(&self, node_id: u32) -> usize {
        self.nodes[node_id as usize].ref_idx
    }

    fn mark_dead(&mut self, node_id: u32) {
        self.nodes[node_id as usize].alive = false;
        let mut cur = node_id;
        while cur != NO_NODE {
            let idx = cur as usize;
            let mut count = u32::from(self.nodes[idx].alive);
            let mut min_ord = if self.nodes[idx].alive {
                self.nodes[idx].order
            } else {
                u64::MAX
            };
            let left = self.nodes[idx].left;
            if left != NO_NODE {
                let c = self.nodes[left as usize];
                count += c.alive_count;
                if c.alive_count > 0 && c.min_alive_order < min_ord {
                    min_ord = c.min_alive_order;
                }
            }
            let right = self.nodes[idx].right;
            if right != NO_NODE {
                let c = self.nodes[right as usize];
                count += c.alive_count;
                if c.alive_count > 0 && c.min_alive_order < min_ord {
                    min_ord = c.min_alive_order;
                }
            }
            self.nodes[idx].alive_count = count;
            self.nodes[idx].min_alive_order = min_ord;
            cur = self.nodes[idx].parent;
        }
    }

    fn attr_box_compatible(q_attrs: &[f64; ATTR_DIMS], node: &AttrKdNode) -> bool {
        for m in 0..ATTR_DIMS {
            let scale = if (4..8).contains(&m) {
                q_attrs[m].abs().max(DIRECT_SUBTRACTION_LIMIT)
            } else {
                q_attrs[m].abs()
            };
            let eps = ATTR_EPS[m] + 4.0 * f64::EPSILON * scale;
            if q_attrs[m] + eps < node.min_a[m] || q_attrs[m] - eps > node.max_a[m] {
                return false;
            }
        }
        true
    }

    fn nearest_within(
        &self,
        query: &KdQuery,
        ctx: &MatchContext<'_>,
        fuel: &mut Fuel,
    ) -> Result<Option<(u32, PairClassification)>> {
        if self.root == NO_NODE || self.alive_count() == 0 {
            return Ok(None);
        }
        let mut best: Option<(u32, f64, f64, f64, u64, PairClassification)> = None;
        let mut best_d2 = f64::INFINITY;

        let mut stack: BoundedVec<u32> = BoundedVec::new();
        stack.push(self.root, fuel)?;

        while let Some(nid) = stack.pop() {
            fuel.step(1)?;
            let node = self.nodes[nid as usize];
            if node.alive_count == 0 || !Self::attr_box_compatible(&query.q_attrs, &node) {
                continue;
            }
            let bd2 = box_dist2(
                query.qx, query.qy, node.min_x, node.max_x, node.min_y, node.max_y,
            );
            if bd2 > best_d2 {
                continue;
            }
            if let Some((_, _, bx, by, border, _)) = best
                && bd2 == best_d2
                && (node.min_x, node.min_y, node.min_alive_order) >= (bx, by, border)
            {
                continue;
            }

            if node.alive {
                let dx = query.qx - node.x;
                let dy = query.qy - node.y;
                let d2 = dx * dx + dy * dy;
                let better = match best {
                    None => d2 <= best_d2,
                    Some((_, bd, bx, by, border, _)) => {
                        d2 < bd
                            || (d2 == bd
                                && (node
                                    .x
                                    .total_cmp(&bx)
                                    .then_with(|| node.y.total_cmp(&by))
                                    .then_with(|| node.order.cmp(&border))
                                    == Ordering::Less))
                    }
                };
                if better && let Some(cls) = ctx.classify_pair(query.in_idx, node.ref_idx, fuel)? {
                    best = Some((nid, d2, node.x, node.y, node.order, cls));
                    best_d2 = d2;
                }
            }

            let left = node.left;
            let right = node.right;
            match (left != NO_NODE, right != NO_NODE) {
                (true, true) => {
                    let ln = self.nodes[left as usize];
                    let rn = self.nodes[right as usize];
                    let ld = if ln.alive_count > 0 {
                        box_dist2(query.qx, query.qy, ln.min_x, ln.max_x, ln.min_y, ln.max_y)
                    } else {
                        f64::INFINITY
                    };
                    let rd = if rn.alive_count > 0 {
                        box_dist2(query.qx, query.qy, rn.min_x, rn.max_x, rn.min_y, rn.max_y)
                    } else {
                        f64::INFINITY
                    };
                    let left_first =
                        ld < rd || (ld == rd && ln.min_alive_order <= rn.min_alive_order);
                    if left_first {
                        if rn.alive_count > 0 && rd <= best_d2 {
                            stack.push(right, fuel)?;
                        }
                        if ln.alive_count > 0 && ld <= best_d2 {
                            stack.push(left, fuel)?;
                        }
                    } else {
                        if ln.alive_count > 0 && ld <= best_d2 {
                            stack.push(left, fuel)?;
                        }
                        if rn.alive_count > 0 && rd <= best_d2 {
                            stack.push(right, fuel)?;
                        }
                    }
                }
                (true, false) => {
                    if self.nodes[left as usize].alive_count > 0 {
                        stack.push(left, fuel)?;
                    }
                }
                (false, true) => {
                    if self.nodes[right as usize].alive_count > 0 {
                        stack.push(right, fuel)?;
                    }
                }
                (false, false) => {}
            }
        }
        Ok(best.map(|(nid, _, _, _, _, cls)| (nid, cls)))
    }
}

#[inline]
fn box_dist2(qx: f64, qy: f64, min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> f64 {
    let dx = if qx < min_x {
        min_x - qx
    } else if qx > max_x {
        qx - max_x
    } else {
        0.0
    };
    let dy = if qy < min_y {
        min_y - qy
    } else if qy > max_y {
        qy - max_y
    } else {
        0.0
    };
    dx * dx + dy * dy
}

fn cmp_discrete_key(a: &PageAtom, b: &PageAtom) -> Ordering {
    a.kind().cmp(&b.kind()).then_with(|| match (a, b) {
        (
            PageAtom::GlyphRun {
                text: t1,
                glyph_count: gc1,
                font_id: f1,
                outline_digest_sha256: o1,
                ..
            },
            PageAtom::GlyphRun {
                text: t2,
                glyph_count: gc2,
                font_id: f2,
                outline_digest_sha256: o2,
                ..
            },
        ) => t1
            .cmp(t2)
            .then_with(|| gc1.cmp(gc2))
            .then_with(|| f1.cmp(f2))
            .then_with(|| o1.cmp(o2)),
        (
            PageAtom::VectorPath {
                paint_op: p1,
                segment_count: s1,
                path_digest_sha256: d1,
                color_space: c1,
                ..
            },
            PageAtom::VectorPath {
                paint_op: p2,
                segment_count: s2,
                path_digest_sha256: d2,
                color_space: c2,
                ..
            },
        ) => p1
            .tag()
            .cmp(&p2.tag())
            .then_with(|| s1.cmp(s2))
            .then_with(|| d1.cmp(d2))
            .then_with(|| c1.cmp(c2)),
        (
            PageAtom::RasterImage {
                pixel_width: w1,
                pixel_height: h1,
                pixel_digest_sha256: d1,
                color_space: c1,
                ..
            },
            PageAtom::RasterImage {
                pixel_width: w2,
                pixel_height: h2,
                pixel_digest_sha256: d2,
                color_space: c2,
                ..
            },
        ) => w1
            .cmp(w2)
            .then_with(|| h1.cmp(h2))
            .then_with(|| d1.cmp(d2))
            .then_with(|| c1.cmp(c2)),
        (
            PageAtom::Clip {
                clip_rule: r1,
                path_digest_sha256: d1,
                ..
            },
            PageAtom::Clip {
                clip_rule: r2,
                path_digest_sha256: d2,
                ..
            },
        ) => r1.cmp(r2).then_with(|| d1.cmp(d2)),
        _ => Ordering::Equal,
    })
}

fn cmp_f64_array<const N: usize>(a: [f64; N], b: [f64; N]) -> Ordering {
    for i in 0..N {
        match normalize_zero(a[i]).total_cmp(&normalize_zero(b[i])) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    Ordering::Equal
}

fn cmp_kind_floats(a: &PageAtom, b: &PageAtom) -> Ordering {
    match (a, b) {
        (
            PageAtom::GlyphRun {
                font_size_pt: fs1,
                advance_pt: adv1,
                ..
            },
            PageAtom::GlyphRun {
                font_size_pt: fs2,
                advance_pt: adv2,
                ..
            },
        ) => cmp_f64_array([*fs1, *adv1], [*fs2, *adv2]),
        (PageAtom::VectorPath { paint_op: p1, .. }, PageAtom::VectorPath { paint_op: p2, .. }) => {
            match (p1.stroke_width_pt(), p2.stroke_width_pt()) {
                (None, None) => Ordering::Equal,
                (Some(w1), Some(w2)) => normalize_zero(w1).total_cmp(&normalize_zero(w2)),
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
            }
        }
        (
            PageAtom::RasterImage {
                effective_dpi: d1, ..
            },
            PageAtom::RasterImage {
                effective_dpi: d2, ..
            },
        ) => normalize_zero(*d1).total_cmp(&normalize_zero(*d2)),
        _ => Ordering::Equal,
    }
}

#[inline]
fn fnv_mix(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[inline]
fn fnv_f64(h: u64, v: f64) -> u64 {
    fnv_mix(h, &normalize_zero(v).to_le_bytes())
}

fn hash_exact_full(atom: &PageAtom, clip_sig: ClipSig) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv_mix(h, &[atom.kind() as u8]);
    h = fnv_mix(h, &clip_sig.depth.to_le_bytes());
    h = fnv_mix(h, &clip_sig.hash.to_le_bytes());
    match atom {
        PageAtom::GlyphRun {
            text,
            glyph_count,
            font_id,
            outline_digest_sha256,
            font_size_pt,
            advance_pt,
            ..
        } => {
            h = fnv_mix(h, text.as_bytes());
            h = fnv_mix(h, &glyph_count.to_le_bytes());
            h = fnv_mix(h, font_id.as_str().as_bytes());
            h = fnv_mix(h, outline_digest_sha256.as_bytes());
            h = fnv_f64(h, *font_size_pt);
            h = fnv_f64(h, *advance_pt);
        }
        PageAtom::VectorPath {
            paint_op,
            segment_count,
            path_digest_sha256,
            color_space,
            ..
        } => {
            h = fnv_mix(h, &[paint_op.tag(), *color_space as u8]);
            h = fnv_mix(h, &segment_count.to_le_bytes());
            h = fnv_mix(h, path_digest_sha256.as_bytes());
            if let Some(w) = paint_op.stroke_width_pt() {
                h = fnv_f64(h, w);
            }
        }
        PageAtom::RasterImage {
            pixel_width,
            pixel_height,
            pixel_digest_sha256,
            color_space,
            effective_dpi,
            ..
        } => {
            h = fnv_mix(h, &[*color_space as u8]);
            h = fnv_mix(h, &pixel_width.to_le_bytes());
            h = fnv_mix(h, &pixel_height.to_le_bytes());
            h = fnv_mix(h, pixel_digest_sha256.as_bytes());
            h = fnv_f64(h, *effective_dpi);
        }
        PageAtom::Clip {
            clip_rule,
            path_digest_sha256,
            ..
        } => {
            h = fnv_mix(h, &[*clip_rule as u8]);
            h = fnv_mix(h, path_digest_sha256.as_bytes());
        }
    }
    for v in atom.linear_transform() {
        h = fnv_f64(h, v);
    }
    for v in atom.canonical_point().as_array() {
        h = fnv_f64(h, v);
    }
    for v in atom.bbox_pt().as_array() {
        h = fnv_f64(h, v);
    }
    h
}

fn cmp_exact_full(a: &PageAtom, b: &PageAtom) -> Ordering {
    cmp_discrete_key(a, b)
        .then_with(|| cmp_f64_array(a.linear_transform(), b.linear_transform()))
        .then_with(|| cmp_kind_floats(a, b))
        .then_with(|| {
            cmp_f64_array(
                a.canonical_point().as_array(),
                b.canonical_point().as_array(),
            )
        })
        .then_with(|| cmp_f64_array(a.bbox_pt().as_array(), b.bbox_pt().as_array()))
}

fn cmp_point(a: &PageAtom, b: &PageAtom) -> Ordering {
    let pa = a.canonical_point();
    let pb = b.canonical_point();
    pa.x()
        .total_cmp(&pb.x())
        .then_with(|| pa.y().total_cmp(&pb.y()))
}

pub(crate) fn charge_sort_steps(len: usize, fuel: &mut Fuel) -> Result<()> {
    if len < 2 {
        return Ok(());
    }
    let rounds = len.ilog2() as usize + 1;
    let steps = len
        .checked_mul(rounds)
        .ok_or(Error::Budget(weavon_base::BudgetError::Overflow))?;
    fuel.step(steps)?;
    Ok(())
}

pub(crate) fn checked_add_u64(a: u64, b: u64) -> Result<u64> {
    a.checked_add(b)
        .ok_or(Error::Budget(weavon_base::BudgetError::Overflow))
}
