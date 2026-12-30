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

type ClipPaths = Vec<(ClipKey, usize)>;

#[inline(never)]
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
    weavon_base::sort::sort_unstable_by(&mut id_index, |a, b| {
        a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1))
    });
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
            let chain = match paths.binary_search_by(|(existing, _)| existing.cmp(&key)) {
                Ok(pos) => paths[pos].1,
                Err(pos) => {
                    fuel.reserve(3 * core::mem::size_of::<ClipKey>())?;
                    paths.insert(pos, (key, next));
                    next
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
    weavon_base::sort::sort_unstable_by(&mut in_id_index, |a, b| a.0.cmp(b.0));

    let mut ref_id_index: BoundedVec<(&str, usize)> = BoundedVec::new();
    ref_id_index.try_reserve_exact(page.reference_atoms.len(), fuel)?;
    for (j, a) in page.reference_atoms.iter().enumerate() {
        ref_id_index.push((a.atom_id().as_str(), j), fuel)?;
    }
    charge_sort_steps(ref_id_index.len(), fuel)?;
    weavon_base::sort::sort_unstable_by(&mut ref_id_index, |a, b| a.0.cmp(b.0));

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
    crate::cover::check_counts(
        req.input.page_count,
        req.reference.page_count,
        req.pages.is_empty(),
    )?;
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
        check_page_order(&page_in, prev_page, max_pages, &pp)?;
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

    check_subset(&req.page_subset, &page_numbers, max_pages)?;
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

#[inline(never)]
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

struct MatchInput<'a> {
    input_atoms: &'a [PageAtom],
    reference_atoms: &'a [PageAtom],
    in_clips: Option<&'a [Option<ClipLink>]>,
    ref_clips: Option<&'a [Option<ClipLink>]>,
    tolerance_pt: TolerancePt,
    rules: &'a MatcherRules,
    enforce_visibility: bool,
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

mod pages;
use pages::check_page_order;
pub(crate) use pages::check_subset;
mod visibility;
use visibility::*;
mod matching;
use matching::*;
mod spatial;
use spatial::*;
mod keys;
use keys::*;
