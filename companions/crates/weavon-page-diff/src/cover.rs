use weavon_base::{BoundedVec, Fuel};

use crate::diff::{
    MatcherRules, charge_sort_steps, checked_add_u64, match_atoms_without_visibility,
    rollup_page_rasters, validate_atom_stream,
};
use crate::error::{Error, Result};
use crate::exact_dec::{AtomExactDec, ExactDec, PairedAtomCheck, verify_paired_atom_exact};
use crate::ids::{OwnerId, RecoveryTolerancePt, Sha256Hex, SingleLineIdentifier, TolerancePt};
use crate::model::{
    AtomCoverAssignment, DataRoleCounts, DiffProfile, ExactCoverPartition, LedgerEntry,
    OwnerInventory, PageAtom, PageDiffDocument, ResidualReason, SemanticRole, SemanticScores,
    check_pos_finite,
};

#[derive(Debug, Clone)]
pub(crate) struct AssignedOwnerRef {
    pub path: String,
    pub owner_id: OwnerId,
    pub role: SemanticRole,
}

#[derive(Debug, Clone)]
pub(crate) struct PageCoverStats {
    pub explained_input: u64,
    pub residual_input: u64,
    pub explained_reference: u64,
    pub residual_reference: u64,
    pub data_role_explained: u64,
    pub assigned_owners: Vec<AssignedOwnerRef>,
}

/// Which page side an independently re-rendered owner atom group applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProvenanceSide {
    Input,
    Reference,
    Shared,
}

/// Independently re-rendered atoms produced by one semantic owner on one page.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerRenderedAtoms {
    pub owner_id: OwnerId,
    pub role: SemanticRole,
    pub page: u64,
    pub side: ProvenanceSide,
    pub atoms: Vec<PageAtom>,
}

/// Independent semantic recovery provenance carrying the raw inventory bytes hashed against
/// `owner_inventory.inventory_digest_sha256` and the independently re-rendered owner marks.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerRenderProvenance {
    pub inventory_bytes: Vec<u8>,
    pub inventory_source: SingleLineIdentifier,
    pub rendered_owners: Vec<OwnerRenderedAtoms>,
}

/// Request passed to the renderer callback in [`verify_owner_recovery_from_inventory`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerRenderRequest<'a> {
    pub owner_id: &'a OwnerId,
    pub role: SemanticRole,
    pub page: u64,
    pub side: ProvenanceSide,
    pub claimed_atom_count: usize,
}

/// Summary returned by [`verify_owner_recovery`] and [`verify_owner_recovery_from_inventory`]
/// once every `Explained` atom matches an independently re-rendered atom produced by its claimed
/// `(owner_id, role)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerRecoveryReport {
    pub verified_explained_input: u64,
    pub verified_explained_reference: u64,
    pub verified_data_role_atoms: u64,
    pub residual_input: u64,
    pub residual_reference: u64,
}

/// Build an exact-cover partition marking every atom on both sides as `Residual(UnassignedVisualOnly)`.
pub fn build_visual_only_cover(
    input_atoms: &[PageAtom],
    reference_atoms: &[PageAtom],
    fuel: &mut Fuel,
) -> Result<ExactCoverPartition> {
    let mut input_assignments: BoundedVec<AtomCoverAssignment> = BoundedVec::new();
    input_assignments.try_reserve_exact(input_atoms.len(), fuel)?;
    for atom in input_atoms {
        fuel.step(1)?;
        input_assignments.push(
            AtomCoverAssignment::Residual {
                atom_id: atom.atom_id().clone(),
                residual_reason: ResidualReason::UnassignedVisualOnly,
            },
            fuel,
        )?;
    }

    let mut reference_assignments: BoundedVec<AtomCoverAssignment> = BoundedVec::new();
    reference_assignments.try_reserve_exact(reference_atoms.len(), fuel)?;
    for atom in reference_atoms {
        fuel.step(1)?;
        reference_assignments.push(
            AtomCoverAssignment::Residual {
                atom_id: atom.atom_id().clone(),
                residual_reason: ResidualReason::UnassignedVisualOnly,
            },
            fuel,
        )?;
    }

    Ok(ExactCoverPartition {
        input_assignments: input_assignments.into_vec(),
        reference_assignments: reference_assignments.into_vec(),
    })
}

pub(crate) fn validate_page_cover(
    input_atoms: &[PageAtom],
    reference_atoms: &[PageAtom],
    cover: &ExactCoverPartition,
    path: &str,
    fuel: &mut Fuel,
) -> Result<PageCoverStats> {
    let mut owners: BoundedVec<AssignedOwnerRef> = BoundedVec::new();
    let (exp_in, res_in, data_in) = validate_cover_side(
        &cover.input_assignments,
        input_atoms,
        &format!("{path}.input_assignments"),
        &mut owners,
        fuel,
    )?;
    let (exp_ref, res_ref, data_ref) = validate_cover_side(
        &cover.reference_assignments,
        reference_atoms,
        &format!("{path}.reference_assignments"),
        &mut owners,
        fuel,
    )?;
    Ok(PageCoverStats {
        explained_input: exp_in,
        residual_input: res_in,
        explained_reference: exp_ref,
        residual_reference: res_ref,
        data_role_explained: checked_add_u64(data_in, data_ref)?,
        assigned_owners: owners.into_vec(),
    })
}

fn validate_cover_side(
    assignments: &[AtomCoverAssignment],
    atoms: &[PageAtom],
    path: &str,
    out_owners: &mut BoundedVec<AssignedOwnerRef>,
    fuel: &mut Fuel,
) -> Result<(u64, u64, u64)> {
    let mut atom_ids: BoundedVec<&str> = BoundedVec::new();
    atom_ids.try_reserve_exact(atoms.len(), fuel)?;
    for atom in atoms {
        atom_ids.push(atom.atom_id().as_str(), fuel)?;
    }
    charge_sort_steps(atom_ids.len(), fuel)?;
    atom_ids.sort_unstable();

    let mut seen: BoundedVec<bool> = BoundedVec::new();
    seen.try_reserve_exact(atoms.len(), fuel)?;
    for _ in 0..atoms.len() {
        seen.push(false, fuel)?;
    }

    let mut explained = 0u64;
    let mut residual = 0u64;
    let mut data_explained = 0u64;

    for (idx, item) in assignments.iter().enumerate() {
        fuel.step(1)?;
        let aid = item.atom_id().as_str();
        let Ok(pos) = atom_ids.binary_search(&aid) else {
            return Err(Error::SemanticViolation {
                path: format!("{path}[{idx}].atom_id"),
                detail: format!("unknown atom_id '{aid}'"),
            });
        };
        if seen[pos] {
            return Err(Error::SemanticViolation {
                path: format!("{path}[{idx}].atom_id"),
                detail: format!("duplicate cover assignment for '{aid}'"),
            });
        }
        seen[pos] = true;

        match item {
            AtomCoverAssignment::Explained { role, owner_id, .. } => {
                explained += 1;
                if role.is_data_role() {
                    data_explained += 1;
                }
                out_owners.push(
                    AssignedOwnerRef {
                        path: format!("{path}[{idx}]"),
                        owner_id: owner_id.clone(),
                        role: *role,
                    },
                    fuel,
                )?;
            }
            AtomCoverAssignment::Residual { .. } => {
                residual += 1;
            }
        }
    }

    for (pos, &was_seen) in seen.iter().enumerate() {
        if !was_seen {
            return Err(Error::SemanticViolation {
                path: path.to_string(),
                detail: format!("exact_cover missing atom_id '{}'", atom_ids[pos]),
            });
        }
    }
    Ok((explained, residual, data_explained))
}

pub(crate) fn validate_owner_inventory(
    profile: DiffProfile,
    total_atoms: u64,
    assigned_owners: &[AssignedOwnerRef],
    inventory: Option<&OwnerInventory>,
    fuel: &mut Fuel,
) -> Result<u64> {
    let Some(inv) = inventory else {
        if !assigned_owners.is_empty() || profile == DiffProfile::FigureCover {
            return Err(Error::SemanticViolation {
                path: "$.owner_inventory".to_string(),
                detail:
                    "owner_inventory is required when explained atoms exist or profile is 'figure_cover'"
                        .to_string(),
            });
        }
        return Ok(0);
    };

    let mut sorted_owners: BoundedVec<(&str, SemanticRole, u64, usize)> = BoundedVec::new();
    sorted_owners.try_reserve_exact(inv.owners.len(), fuel)?;
    let mut total_expected = 0u64;
    let mut data_total = 0u64;

    for (idx, entry) in inv.owners.iter().enumerate() {
        fuel.step(1)?;
        if entry.expected_atoms == 0 {
            return Err(Error::InvalidNumber {
                path: format!("$.owner_inventory.owners[{idx}].expected_atoms"),
                detail: "expected_atoms must be >= 1".to_string(),
            });
        }
        total_expected = checked_add_u64(total_expected, entry.expected_atoms)?;
        if entry.role.is_data_role() {
            data_total = checked_add_u64(data_total, entry.expected_atoms)?;
        }
        sorted_owners.push(
            (
                entry.owner_id.as_str(),
                entry.role,
                entry.expected_atoms,
                idx,
            ),
            fuel,
        )?;
    }

    charge_sort_steps(sorted_owners.len(), fuel)?;
    sorted_owners.sort_unstable_by(|a, b| a.0.cmp(b.0).then_with(|| a.3.cmp(&b.3)));
    for pair in sorted_owners.windows(2) {
        if pair[0].0 == pair[1].0 {
            return Err(Error::SemanticViolation {
                path: format!("$.owner_inventory.owners[{}].owner_id", pair[1].3),
                detail: format!("duplicate owner_id '{}'", pair[1].0),
            });
        }
    }

    if total_expected > total_atoms {
        return Err(Error::SemanticViolation {
            path: "$.owner_inventory.owners".to_string(),
            detail: format!(
                "sum of expected_atoms ({total_expected}) exceeds total page atoms ({total_atoms})"
            ),
        });
    }

    let mut counts: BoundedVec<u64> = BoundedVec::new();
    counts.try_reserve_exact(sorted_owners.len(), fuel)?;
    for _ in 0..sorted_owners.len() {
        counts.push(0, fuel)?;
    }

    let mut all_artifact = true;
    for assigned in assigned_owners {
        fuel.step(1)?;
        if assigned.role != SemanticRole::Artifact {
            all_artifact = false;
        }
        let Ok(pos) =
            sorted_owners.binary_search_by(|entry| entry.0.cmp(assigned.owner_id.as_str()))
        else {
            return Err(Error::SemanticViolation {
                path: format!("{}.owner_id", assigned.path),
                detail: format!(
                    "owner '{}' is not declared in owner_inventory",
                    assigned.owner_id.as_str()
                ),
            });
        };
        let declared_role = sorted_owners[pos].1;
        if declared_role != assigned.role {
            return Err(Error::SemanticViolation {
                path: format!("{}.role", assigned.path),
                detail: format!(
                    "role '{}' disagrees with owner_inventory role '{}' for '{}'",
                    assigned.role.as_str(),
                    declared_role.as_str(),
                    assigned.owner_id.as_str()
                ),
            });
        }
        counts[pos] = checked_add_u64(counts[pos], 1)?;
        let cap = sorted_owners[pos].2;
        if counts[pos] > cap {
            return Err(Error::SemanticViolation {
                path: "$.owner_inventory".to_string(),
                detail: format!(
                    "owner '{}' assigned {} atoms exceeding expected_atoms {}",
                    assigned.owner_id.as_str(),
                    counts[pos],
                    cap
                ),
            });
        }
    }

    if profile == DiffProfile::FigureCover && !assigned_owners.is_empty() && all_artifact {
        return Err(Error::SemanticViolation {
            path: "$.exact_cover".to_string(),
            detail: "figure_cover cannot grant semantic credit using only 'artifact' assignments"
                .to_string(),
        });
    }

    Ok(data_total)
}

pub(crate) fn validate_document_invariants(doc: &PageDiffDocument, fuel: &mut Fuel) -> Result<()> {
    if doc.input.page_count == 0 {
        return Err(Error::InvalidNumber {
            path: "$.input.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if doc.reference.page_count == 0 {
        return Err(Error::InvalidNumber {
            path: "$.reference.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if doc.pages.is_empty() {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "pages must contain at least one page".to_string(),
        });
    }

    let max_pages = doc.input.page_count.max(doc.reference.page_count);
    let mut prev_page = 0u64;
    let mut page_numbers: BoundedVec<u64> = BoundedVec::new();
    page_numbers.try_reserve_exact(doc.pages.len(), fuel)?;

    let mut tot_in = 0u64;
    let mut tot_ref = 0u64;
    let mut max_shift = 0.0_f64;
    let mut tot_same = 0u64;
    let mut tot_moved = 0u64;
    let mut tot_in_only = 0u64;
    let mut tot_ref_only = 0u64;
    let mut tot_exp_in = 0u64;
    let mut tot_res_in = 0u64;
    let mut tot_exp_ref = 0u64;
    let mut tot_res_ref = 0u64;
    let mut tot_data_explained = 0u64;
    let mut all_assigned_owners: BoundedVec<AssignedOwnerRef> = BoundedVec::new();

    for (p_idx, page) in doc.pages.iter().enumerate() {
        let pp = format!("$.pages[{p_idx}]");
        if page.page == 0 || page.page <= prev_page {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.page"),
                detail: format!(
                    "page numbers must be strictly ascending, got {} after {prev_page}",
                    page.page
                ),
            });
        }
        if page.page > max_pages {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.page"),
                detail: format!(
                    "page {} exceeds max declared page_count {max_pages}",
                    page.page
                ),
            });
        }
        prev_page = page.page;
        page_numbers.push(page.page, fuel)?;

        let _ = check_pos_finite(page.page_width_pt, &format!("{pp}.page_width_pt"))?;
        let _ = check_pos_finite(page.page_height_pt, &format!("{pp}.page_height_pt"))?;
        if page.page > doc.input.page_count && !page.input_atoms.is_empty() {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.input_atoms"),
                detail: "non-empty input_atoms on absent input page".to_string(),
            });
        }
        if page.page > doc.reference.page_count && !page.reference_atoms.is_empty() {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.reference_atoms"),
                detail: "non-empty reference_atoms on absent reference page".to_string(),
            });
        }

        validate_atom_stream(&page.input_atoms, &format!("{pp}.input_atoms"), fuel)?;
        validate_atom_stream(
            &page.reference_atoms,
            &format!("{pp}.reference_atoms"),
            fuel,
        )?;
        max_shift = max_shift.max(validate_page_ledger_conservation(
            page,
            doc.tolerance_pt,
            &pp,
            fuel,
        )?);

        let cover_stats = validate_page_cover(
            &page.input_atoms,
            &page.reference_atoms,
            &page.exact_cover,
            &format!("{pp}.exact_cover"),
            fuel,
        )?;
        if let Some(r) = &page.raster {
            r.validate(&format!("{pp}.raster"))?;
        }

        tot_in = checked_add_u64(tot_in, page.input_atoms.len() as u64)?;
        tot_ref = checked_add_u64(tot_ref, page.reference_atoms.len() as u64)?;
        tot_same = checked_add_u64(tot_same, page.summary.same_count)?;
        tot_moved = checked_add_u64(tot_moved, page.summary.moved_count)?;
        tot_in_only = checked_add_u64(tot_in_only, page.summary.input_only_count)?;
        tot_ref_only = checked_add_u64(tot_ref_only, page.summary.reference_only_count)?;
        tot_exp_in = checked_add_u64(tot_exp_in, cover_stats.explained_input)?;
        tot_res_in = checked_add_u64(tot_res_in, cover_stats.residual_input)?;
        tot_exp_ref = checked_add_u64(tot_exp_ref, cover_stats.explained_reference)?;
        tot_res_ref = checked_add_u64(tot_res_ref, cover_stats.residual_reference)?;
        tot_data_explained = checked_add_u64(tot_data_explained, cover_stats.data_role_explained)?;
        for owner_ref in cover_stats.assigned_owners {
            all_assigned_owners.push(owner_ref, fuel)?;
        }
    }

    if let Some(subset) = &doc.page_subset {
        if subset.is_empty() {
            return Err(Error::SchemaViolation {
                path: "$.page_subset".to_string(),
                detail: "page_subset must be non-empty when present".to_string(),
            });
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
                    "whole-document comparison requires complete pages 1..={max_pages}"
                ),
            });
        }
    }

    let total_atoms = checked_add_u64(tot_in, tot_ref)?;
    let inventory_data_total = validate_owner_inventory(
        doc.profile,
        total_atoms,
        &all_assigned_owners,
        doc.owner_inventory.as_ref(),
        fuel,
    )?;

    let share = |n: u64, total: u64| {
        if total == 0 {
            0.0
        } else {
            n as f64 / total as f64
        }
    };
    for (field, actual, expected) in [
        (
            "redraw_metrics.matched_atom_share",
            doc.redraw_metrics.matched_atom_share,
            share(2 * tot_same, total_atoms),
        ),
        (
            "semantic_scores.explained_share_input",
            doc.semantic_scores.explained_share_input,
            share(tot_exp_in, tot_in),
        ),
        (
            "semantic_scores.explained_share_reference",
            doc.semantic_scores.explained_share_reference,
            share(tot_exp_ref, tot_ref),
        ),
    ] {
        if !(0.0..=1.0).contains(&actual) || (actual - expected).abs() > 1e-6 {
            return Err(Error::SemanticViolation {
                path: format!("$.{field}"),
                detail: format!("expected {expected}, got {actual}"),
            });
        }
    }
    check_max_shift(
        doc.redraw_metrics.max_shift_pt,
        max_shift,
        "$.redraw_metrics",
    )?;
    let mut expected_raster = rollup_page_rasters(&doc.pages)?;
    if let (Some(expected), Some(actual)) =
        (&mut expected_raster, doc.redraw_metrics.raster_summary)
    {
        actual.validate("$.redraw_metrics.raster_summary")?;
        if let (Some(a), Some(b)) = (expected.max_delta_e00, actual.max_delta_e00)
            && (a - b).abs() <= 1e-9
        {
            expected.max_delta_e00 = Some(b);
        }
    }
    if expected_raster != doc.redraw_metrics.raster_summary {
        return Err(Error::SemanticViolation {
            path: "$.redraw_metrics.raster_summary".to_string(),
            detail: "raster_summary disagrees with per-page raster roll-up".to_string(),
        });
    }

    if doc.redraw_metrics.total_input_atoms != tot_in
        || doc.redraw_metrics.total_reference_atoms != tot_ref
        || doc.redraw_metrics.same_atoms != tot_same
        || doc.redraw_metrics.moved_atoms != tot_moved
        || doc.redraw_metrics.input_only_atoms != tot_in_only
        || doc.redraw_metrics.reference_only_atoms != tot_ref_only
    {
        return Err(Error::SemanticViolation {
            path: "$.redraw_metrics".to_string(),
            detail: "redraw_metrics counts disagree with page summaries".to_string(),
        });
    }

    if doc.semantic_scores.explained_input_atoms != tot_exp_in
        || doc.semantic_scores.residual_input_atoms != tot_res_in
        || doc.semantic_scores.explained_reference_atoms != tot_exp_ref
        || doc.semantic_scores.residual_reference_atoms != tot_res_ref
    {
        return Err(Error::SemanticViolation {
            path: "$.semantic_scores".to_string(),
            detail: "semantic_scores counts disagree with page exact_cover".to_string(),
        });
    }

    match doc.semantic_scores.data_role {
        Some(dr) => {
            if dr.explained_atoms != tot_data_explained || dr.total_atoms != inventory_data_total {
                return Err(Error::SemanticViolation {
                    path: "$.semantic_scores".to_string(),
                    detail: "data_role counts disagree with exact_cover and owner_inventory"
                        .to_string(),
                });
            }
        }
        None => {
            if doc.profile == DiffProfile::FigureCover {
                return Err(Error::SchemaViolation {
                    path: "$.semantic_scores".to_string(),
                    detail:
                        "figure_cover requires data_role_explained_atoms and data_role_total_atoms"
                            .to_string(),
                });
            }
        }
    }

    Ok(())
}

fn check_max_shift(actual: f64, expected: f64, path: &str) -> Result<()> {
    if !actual.is_finite() || actual < 0.0 || (actual - expected).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.max_shift_pt"),
            detail: format!("expected {expected}, got {actual}"),
        });
    }
    Ok(())
}

fn validate_page_ledger_conservation(
    page: &crate::model::PageDiff,
    tolerance_pt: TolerancePt,
    pp: &str,
    fuel: &mut Fuel,
) -> Result<f64> {
    let mut max_shift = 0.0_f64;
    let tol_dec = ExactDec::from_wire_f64(tolerance_pt.value());
    let mut in_ids: BoundedVec<(&str, usize)> = BoundedVec::new();
    in_ids.try_reserve_exact(page.input_atoms.len(), fuel)?;
    for (i, a) in page.input_atoms.iter().enumerate() {
        in_ids.push((a.atom_id().as_str(), i), fuel)?;
    }
    charge_sort_steps(in_ids.len(), fuel)?;
    in_ids.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut ref_ids: BoundedVec<(&str, usize)> = BoundedVec::new();
    ref_ids.try_reserve_exact(page.reference_atoms.len(), fuel)?;
    for (j, a) in page.reference_atoms.iter().enumerate() {
        ref_ids.push((a.atom_id().as_str(), j), fuel)?;
    }
    charge_sort_steps(ref_ids.len(), fuel)?;
    ref_ids.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut seen_in: BoundedVec<bool> = BoundedVec::new();
    seen_in.try_reserve_exact(page.input_atoms.len(), fuel)?;
    for _ in 0..page.input_atoms.len() {
        seen_in.push(false, fuel)?;
    }
    let mut seen_ref: BoundedVec<bool> = BoundedVec::new();
    seen_ref.try_reserve_exact(page.reference_atoms.len(), fuel)?;
    for _ in 0..page.reference_atoms.len() {
        seen_ref.push(false, fuel)?;
    }

    let mut same_n = 0u64;
    let mut moved_n = 0u64;
    let mut in_only_n = 0u64;
    let mut ref_only_n = 0u64;

    for (idx, entry) in page.ledger.iter().enumerate() {
        fuel.step(1)?;
        let lp = format!("{pp}.ledger[{idx}]");
        match entry {
            LedgerEntry::Same {
                atom_kind,
                input_atom_id,
                reference_atom_id,
                shift_pt,
                shift_norm_pt,
            }
            | LedgerEntry::Moved {
                atom_kind,
                input_atom_id,
                reference_atom_id,
                shift_pt,
                shift_norm_pt,
                ..
            } => {
                if matches!(entry, LedgerEntry::Same { .. }) {
                    same_n += 1;
                } else {
                    moved_n += 1;
                }
                let Ok(ip) = in_ids.binary_search_by(|e| e.0.cmp(input_atom_id.as_str())) else {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("unknown input atom '{}'", input_atom_id.as_str()),
                    });
                };
                let i = in_ids[ip].1;
                if seen_in[i] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!(
                            "duplicate ledger assignment for '{}'",
                            input_atom_id.as_str()
                        ),
                    });
                }
                seen_in[i] = true;
                if page.input_atoms[i].kind() != *atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: "atom_kind disagrees with input atom".to_string(),
                    });
                }

                let Ok(rp) = ref_ids.binary_search_by(|e| e.0.cmp(reference_atom_id.as_str()))
                else {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("unknown reference atom '{}'", reference_atom_id.as_str()),
                    });
                };
                let j = ref_ids[rp].1;
                if seen_ref[j] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!(
                            "duplicate ledger assignment for '{}'",
                            reference_atom_id.as_str()
                        ),
                    });
                }
                seen_ref[j] = true;
                if page.reference_atoms[j].kind() != *atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: "atom_kind disagrees with reference atom".to_string(),
                    });
                }
                let in_atom = &page.input_atoms[i];
                let ref_atom = &page.reference_atoms[j];
                fuel.step(32)?;
                verify_paired_atom_exact(
                    &PairedAtomCheck {
                        in_atom,
                        ref_atom,
                        in_dec: &AtomExactDec::from_atom(in_atom),
                        ref_dec: &AtomExactDec::from_atom(ref_atom),
                        is_same: matches!(entry, LedgerEntry::Same { .. }),
                        tolerance_pt,
                        tol_dec: &tol_dec,
                        shift_pt: *shift_pt,
                        norm: *shift_norm_pt,
                        norm_dec: &ExactDec::from_wire_f64(*shift_norm_pt),
                        rep_shift: &shift_pt.as_array().map(ExactDec::from_wire_f64),
                        lp: &lp,
                    },
                    fuel,
                )?;
                max_shift = max_shift.max(*shift_norm_pt);
            }
            LedgerEntry::InputOnly {
                atom_kind,
                input_atom_id,
                ..
            } => {
                in_only_n += 1;
                let Ok(ip) = in_ids.binary_search_by(|e| e.0.cmp(input_atom_id.as_str())) else {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("unknown input atom '{}'", input_atom_id.as_str()),
                    });
                };
                let i = in_ids[ip].1;
                if seen_in[i] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!(
                            "duplicate ledger assignment for '{}'",
                            input_atom_id.as_str()
                        ),
                    });
                }
                seen_in[i] = true;
                if page.input_atoms[i].kind() != *atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: "atom_kind disagrees with input atom".to_string(),
                    });
                }
            }
            LedgerEntry::ReferenceOnly {
                atom_kind,
                reference_atom_id,
                ..
            } => {
                ref_only_n += 1;
                let Ok(rp) = ref_ids.binary_search_by(|e| e.0.cmp(reference_atom_id.as_str()))
                else {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("unknown reference atom '{}'", reference_atom_id.as_str()),
                    });
                };
                let j = ref_ids[rp].1;
                if seen_ref[j] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!(
                            "duplicate ledger assignment for '{}'",
                            reference_atom_id.as_str()
                        ),
                    });
                }
                seen_ref[j] = true;
                if page.reference_atoms[j].kind() != *atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: "atom_kind disagrees with reference atom".to_string(),
                    });
                }
            }
        }
    }

    if seen_in.iter().any(|&s| !s) || seen_ref.iter().any(|&s| !s) {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.ledger"),
            detail: "ledger does not cover every page atom".to_string(),
        });
    }
    if page.summary.input_atom_count != page.input_atoms.len() as u64
        || page.summary.reference_atom_count != page.reference_atoms.len() as u64
        || page.summary.same_count != same_n
        || page.summary.moved_count != moved_n
        || page.summary.input_only_count != in_only_n
        || page.summary.reference_only_count != ref_only_n
    {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.summary"),
            detail: "page summary counts disagree with ledger".to_string(),
        });
    }
    check_max_shift(
        page.summary.max_shift_pt,
        max_shift,
        &format!("{pp}.summary"),
    )?;
    Ok(max_shift)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SemanticTally {
    pub tot_in: u64,
    pub tot_ref: u64,
    pub tot_exp_in: u64,
    pub tot_res_in: u64,
    pub tot_exp_ref: u64,
    pub tot_res_ref: u64,
    pub tot_data_explained: u64,
    pub inventory_data_total: u64,
}

pub(crate) fn compute_semantic_scores(
    tally: SemanticTally,
    emit_data_roles: bool,
) -> Result<SemanticScores> {
    let SemanticTally {
        tot_in,
        tot_ref,
        tot_exp_in,
        tot_res_in,
        tot_exp_ref,
        tot_res_ref,
        tot_data_explained,
        inventory_data_total,
    } = tally;
    let data_role = if emit_data_roles {
        let total_atoms = checked_add_u64(tot_in, tot_ref)?;
        let total_exp = checked_add_u64(tot_exp_in, tot_exp_ref)?;
        let max_possible_data = checked_add_u64(
            tot_data_explained,
            checked_add_u64(tot_res_in, tot_res_ref)?,
        )?;
        if tot_data_explained > inventory_data_total {
            return Err(Error::SemanticViolation {
                path: "$.semantic_scores.data_role_explained_atoms".to_string(),
                detail: format!(
                    "{tot_data_explained} exceeds data_role_total_atoms {inventory_data_total}"
                ),
            });
        }
        if tot_data_explained > total_exp {
            return Err(Error::SemanticViolation {
                path: "$.semantic_scores.data_role_explained_atoms".to_string(),
                detail: format!("{tot_data_explained} exceeds total explained atoms {total_exp}"),
            });
        }
        if inventory_data_total > total_atoms {
            return Err(Error::SemanticViolation {
                path: "$.semantic_scores.data_role_total_atoms".to_string(),
                detail: format!("{inventory_data_total} exceeds total page atoms {total_atoms}"),
            });
        }
        if inventory_data_total > max_possible_data {
            return Err(Error::SemanticViolation {
                path: "$.semantic_scores.data_role_total_atoms".to_string(),
                detail: format!(
                    "{inventory_data_total} exceeds data_role_explained_atoms + residual atoms ({max_possible_data})"
                ),
            });
        }
        Some(DataRoleCounts {
            explained_atoms: tot_data_explained,
            total_atoms: inventory_data_total,
        })
    } else {
        None
    };

    Ok(SemanticScores {
        explained_input_atoms: tot_exp_in,
        residual_input_atoms: tot_res_in,
        explained_reference_atoms: tot_exp_ref,
        residual_reference_atoms: tot_res_ref,
        explained_share_input: if tot_in == 0 {
            0.0
        } else {
            tot_exp_in as f64 / tot_in as f64
        },
        explained_share_reference: if tot_ref == 0 {
            0.0
        } else {
            tot_exp_ref as f64 / tot_ref as f64
        },
        data_role,
    })
}

/// Verify that `doc` satisfies all in-memory exact-cover invariants, hash
/// `provenance.inventory_bytes` directly against `owner_inventory.inventory_digest_sha256`,
/// and prove exact 1-to-1 recovery of every `Explained` atom against `provenance.rendered_owners`
/// within the caller-supplied [`RecoveryTolerancePt`] (`<= 1.0 pt`).
///
/// Rejects missing or extra rendered marks, unclaimed rendered owner groups, counts exceeding
/// `expected_atoms`, and inventory byte mismatches. For end-to-end GC08 checks where this crate
/// drives the independent renderer directly, prefer [`verify_owner_recovery_from_inventory`].
pub fn verify_owner_recovery(
    doc: &PageDiffDocument,
    provenance: &OwnerRenderProvenance,
    recovery_tolerance: RecoveryTolerancePt,
    fuel: &mut Fuel,
) -> Result<OwnerRecoveryReport> {
    validate_document_invariants(doc, fuel)?;

    let Some(inv) = doc.owner_inventory.as_ref() else {
        if doc.semantic_scores.explained_input_atoms > 0
            || doc.semantic_scores.explained_reference_atoms > 0
            || doc.profile == DiffProfile::FigureCover
        {
            return Err(Error::SemanticViolation {
                path: "$.owner_inventory".to_string(),
                detail: "owner_inventory is required to verify semantic owner recovery".to_string(),
            });
        }
        if !provenance.rendered_owners.is_empty() {
            return Err(Error::SemanticViolation {
                path: "provenance.rendered_owners".to_string(),
                detail: "rendered owners provided for a document without owner_inventory"
                    .to_string(),
            });
        }
        return Ok(OwnerRecoveryReport {
            verified_explained_input: 0,
            verified_explained_reference: 0,
            verified_data_role_atoms: 0,
            residual_input: doc.semantic_scores.residual_input_atoms,
            residual_reference: doc.semantic_scores.residual_reference_atoms,
        });
    };

    verify_inventory_bytes_and_source(
        inv,
        &provenance.inventory_bytes,
        &provenance.inventory_source,
        fuel,
    )?;

    let inv_index = build_sorted_inventory_index(inv, fuel)?;
    let mut page_nums: BoundedVec<u64> = BoundedVec::new();
    page_nums.try_reserve_exact(doc.pages.len(), fuel)?;
    for page in &doc.pages {
        page_nums.push(page.page, fuel)?;
    }

    let m = provenance.rendered_owners.len();
    let mut rendered_order: BoundedVec<usize> = BoundedVec::new();
    rendered_order.try_reserve_exact(m, fuel)?;
    let mut used_in: BoundedVec<bool> = BoundedVec::new();
    used_in.try_reserve_exact(m, fuel)?;
    let mut used_ref: BoundedVec<bool> = BoundedVec::new();
    used_ref.try_reserve_exact(m, fuel)?;

    for (g_idx, group) in provenance.rendered_owners.iter().enumerate() {
        fuel.step(1)?;
        let Ok(pos) = inv_index.binary_search_by(|e| e.0.cmp(group.owner_id.as_str())) else {
            return Err(Error::SemanticViolation {
                path: "provenance.rendered_owners".to_string(),
                detail: format!(
                    "rendered owner '{}' is not declared in owner_inventory",
                    group.owner_id.as_str()
                ),
            });
        };
        if inv_index[pos].1 != group.role {
            return Err(Error::SemanticViolation {
                path: "provenance.rendered_owners".to_string(),
                detail: format!(
                    "rendered owner '{}' role '{}' disagrees with inventory role '{}'",
                    group.owner_id.as_str(),
                    group.role.as_str(),
                    inv_index[pos].1.as_str()
                ),
            });
        }
        if page_nums.binary_search(&group.page).is_err() {
            return Err(Error::SemanticViolation {
                path: "provenance.rendered_owners".to_string(),
                detail: format!(
                    "rendered owner '{}' references page {} absent from document",
                    group.owner_id.as_str(),
                    group.page
                ),
            });
        }
        for (a_idx, atom) in group.atoms.iter().enumerate() {
            fuel.step(1)?;
            atom.validate_fields_at("provenance.rendered_owners", Some(a_idx))?;
        }
        rendered_order.push(g_idx, fuel)?;
        used_in.push(false, fuel)?;
        used_ref.push(false, fuel)?;
    }

    charge_sort_steps(rendered_order.len(), fuel)?;
    rendered_order.sort_unstable_by(|&a, &b| {
        let ga = &provenance.rendered_owners[a];
        let gb = &provenance.rendered_owners[b];
        ga.page
            .cmp(&gb.page)
            .then_with(|| ga.owner_id.as_str().cmp(gb.owner_id.as_str()))
            .then_with(|| ga.role.cmp(&gb.role))
            .then_with(|| ga.side.cmp(&gb.side))
            .then_with(|| a.cmp(&b))
    });

    let mut owner_verified_counts: BoundedVec<u64> = BoundedVec::new();
    owner_verified_counts.try_reserve_exact(inv_index.len(), fuel)?;
    for _ in 0..inv_index.len() {
        owner_verified_counts.push(0, fuel)?;
    }

    let mut verified_in = 0u64;
    let mut verified_ref = 0u64;
    let mut verified_data = 0u64;
    let mut residual_in = 0u64;
    let mut residual_ref = 0u64;
    let tol = recovery_tolerance.as_tolerance_pt();

    for page in &doc.pages {
        let mut in_ctx = IndexedSideContext {
            page,
            side: ProvenanceSide::Input,
            rendered_owners: &provenance.rendered_owners,
            rendered_order: &rendered_order,
            used_side: &mut used_in,
            inv_index: &inv_index,
            owner_verified_counts: &mut owner_verified_counts,
            tolerance_pt: tol,
        };
        let (vi, vd_in, ri) = verify_page_side_with_index(&mut in_ctx, fuel)?;
        let mut ref_ctx = IndexedSideContext {
            page,
            side: ProvenanceSide::Reference,
            rendered_owners: &provenance.rendered_owners,
            rendered_order: &rendered_order,
            used_side: &mut used_ref,
            inv_index: &inv_index,
            owner_verified_counts: &mut owner_verified_counts,
            tolerance_pt: tol,
        };
        let (vr, vd_ref, rr) = verify_page_side_with_index(&mut ref_ctx, fuel)?;
        verified_in = checked_add_u64(verified_in, vi)?;
        verified_ref = checked_add_u64(verified_ref, vr)?;
        verified_data = checked_add_u64(verified_data, checked_add_u64(vd_in, vd_ref)?)?;
        residual_in = checked_add_u64(residual_in, ri)?;
        residual_ref = checked_add_u64(residual_ref, rr)?;
    }

    for (g_idx, group) in provenance.rendered_owners.iter().enumerate() {
        fuel.step(1)?;
        if group.atoms.is_empty() {
            continue;
        }
        let consumed = match group.side {
            ProvenanceSide::Input => used_in[g_idx],
            ProvenanceSide::Reference => used_ref[g_idx],
            ProvenanceSide::Shared => used_in[g_idx] && used_ref[g_idx],
        };
        if !consumed {
            let side_label = match group.side {
                ProvenanceSide::Input => "input",
                ProvenanceSide::Reference => "reference",
                ProvenanceSide::Shared => "shared",
            };
            return Err(Error::RecoveryMismatch {
                page: group.page,
                side: side_label,
                atom_id: group.atoms[0].atom_id().to_string(),
                owner_id: group.owner_id.to_string(),
                detail: format!(
                    "owner rendered {} unclaimed extra atoms on page {} ({side_label})",
                    group.atoms.len(),
                    group.page
                ),
            });
        }
    }

    Ok(OwnerRecoveryReport {
        verified_explained_input: verified_in,
        verified_explained_reference: verified_ref,
        verified_data_role_atoms: verified_data,
        residual_input: residual_in,
        residual_reference: residual_ref,
    })
}

/// Independently verify semantic owner recovery by hashing `inventory_bytes` against
/// `doc.owner_inventory.inventory_digest_sha256` and invoking `render_owner` for every claimed
/// `(page, side, owner_id, role)` group.
///
/// Enforces complete in-memory cover invariants, bounded [`RecoveryTolerancePt`] (`<= 1.0 pt`),
/// exact rendered-versus-claimed atom counts, and `owner_inventory` `expected_atoms` caps.
pub fn verify_owner_recovery_from_inventory<F>(
    doc: &PageDiffDocument,
    inventory_bytes: &[u8],
    inventory_source: &SingleLineIdentifier,
    recovery_tolerance: RecoveryTolerancePt,
    mut render_owner: F,
    fuel: &mut Fuel,
) -> Result<OwnerRecoveryReport>
where
    F: FnMut(&OwnerRenderRequest<'_>, &mut Fuel) -> Result<Vec<PageAtom>>,
{
    validate_document_invariants(doc, fuel)?;

    let Some(inv) = doc.owner_inventory.as_ref() else {
        if doc.semantic_scores.explained_input_atoms > 0
            || doc.semantic_scores.explained_reference_atoms > 0
            || doc.profile == DiffProfile::FigureCover
        {
            return Err(Error::SemanticViolation {
                path: "$.owner_inventory".to_string(),
                detail: "owner_inventory is required to verify semantic owner recovery".to_string(),
            });
        }
        return Ok(OwnerRecoveryReport {
            verified_explained_input: 0,
            verified_explained_reference: 0,
            verified_data_role_atoms: 0,
            residual_input: doc.semantic_scores.residual_input_atoms,
            residual_reference: doc.semantic_scores.residual_reference_atoms,
        });
    };

    verify_inventory_bytes_and_source(inv, inventory_bytes, inventory_source, fuel)?;
    let inv_index = build_sorted_inventory_index(inv, fuel)?;
    let mut owner_verified_counts: BoundedVec<u64> = BoundedVec::new();
    owner_verified_counts.try_reserve_exact(inv_index.len(), fuel)?;
    for _ in 0..inv_index.len() {
        owner_verified_counts.push(0, fuel)?;
    }

    let mut verified_in = 0u64;
    let mut verified_ref = 0u64;
    let mut verified_data = 0u64;
    let mut residual_in = 0u64;
    let mut residual_ref = 0u64;
    let tol = recovery_tolerance.as_tolerance_pt();

    for page in &doc.pages {
        for side in [ProvenanceSide::Input, ProvenanceSide::Reference] {
            let mut cb_ctx = CallbackSideContext {
                page,
                side,
                inv_index: &inv_index,
                owner_verified_counts: &mut owner_verified_counts,
                tolerance_pt: tol,
            };
            let (v_cnt, d_cnt, r_cnt) =
                verify_page_side_with_callback(&mut cb_ctx, &mut render_owner, fuel)?;
            match side {
                ProvenanceSide::Input => {
                    verified_in = checked_add_u64(verified_in, v_cnt)?;
                    residual_in = checked_add_u64(residual_in, r_cnt)?;
                }
                ProvenanceSide::Reference | ProvenanceSide::Shared => {
                    verified_ref = checked_add_u64(verified_ref, v_cnt)?;
                    residual_ref = checked_add_u64(residual_ref, r_cnt)?;
                }
            }
            verified_data = checked_add_u64(verified_data, d_cnt)?;
        }
    }

    Ok(OwnerRecoveryReport {
        verified_explained_input: verified_in,
        verified_explained_reference: verified_ref,
        verified_data_role_atoms: verified_data,
        residual_input: residual_in,
        residual_reference: residual_ref,
    })
}

fn verify_inventory_bytes_and_source(
    inv: &OwnerInventory,
    inventory_bytes: &[u8],
    inventory_source: &SingleLineIdentifier,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(inventory_bytes.len().max(1))?;
    if inventory_bytes.is_empty() {
        return Err(Error::SemanticViolation {
            path: "$.owner_inventory.inventory_digest_sha256".to_string(),
            detail: "inventory_bytes must be non-empty".to_string(),
        });
    }
    let computed = Sha256Hex::of_bytes(inventory_bytes);
    if computed != inv.inventory_digest_sha256 {
        return Err(Error::SemanticViolation {
            path: "$.owner_inventory.inventory_digest_sha256".to_string(),
            detail: format!(
                "SHA-256 of inventory_bytes ({computed}) does not match owner_inventory digest ({})",
                inv.inventory_digest_sha256
            ),
        });
    }
    if inventory_source != &inv.inventory_source {
        return Err(Error::SemanticViolation {
            path: "$.owner_inventory.inventory_source".to_string(),
            detail: "provenance source does not match document owner_inventory source".to_string(),
        });
    }
    Ok(())
}

fn build_sorted_inventory_index<'a>(
    inv: &'a OwnerInventory,
    fuel: &mut Fuel,
) -> Result<BoundedVec<(&'a str, SemanticRole, u64)>> {
    let mut inv_index: BoundedVec<(&str, SemanticRole, u64)> = BoundedVec::new();
    inv_index.try_reserve_exact(inv.owners.len(), fuel)?;
    for entry in &inv.owners {
        inv_index.push(
            (entry.owner_id.as_str(), entry.role, entry.expected_atoms),
            fuel,
        )?;
    }
    charge_sort_steps(inv_index.len(), fuel)?;
    inv_index.sort_unstable_by(|a, b| a.0.cmp(b.0));
    Ok(inv_index)
}

struct IndexedSideContext<'a> {
    page: &'a crate::model::PageDiff,
    side: ProvenanceSide,
    rendered_owners: &'a [OwnerRenderedAtoms],
    rendered_order: &'a [usize],
    used_side: &'a mut [bool],
    inv_index: &'a [(&'a str, SemanticRole, u64)],
    owner_verified_counts: &'a mut [u64],
    tolerance_pt: crate::ids::TolerancePt,
}

fn verify_page_side_with_index(
    ctx: &mut IndexedSideContext<'_>,
    fuel: &mut Fuel,
) -> Result<(u64, u64, u64)> {
    let claims = collect_side_claims(ctx.page, ctx.side, fuel)?;
    let rules = MatcherRules::default();
    let page_no = ctx.page.page;

    let mut i = 0usize;
    while i < claims.explained_claims.len() {
        let owner_id = claims.explained_claims[i].0;
        let role = claims.explained_claims[i].1;
        let start = i;
        while i < claims.explained_claims.len()
            && claims.explained_claims[i].0 == owner_id
            && claims.explained_claims[i].1 == role
        {
            i += 1;
        }

        let mut claimed_atoms: BoundedVec<PageAtom> = BoundedVec::new();
        claimed_atoms.try_reserve_exact(i - start, fuel)?;
        for &(_, _, atom_idx) in &claims.explained_claims[start..i] {
            claimed_atoms.push(claims.atoms[atom_idx].clone(), fuel)?;
        }

        let lo = ctx.rendered_order.partition_point(|&g_idx| {
            let g = &ctx.rendered_owners[g_idx];
            (g.page, g.owner_id.as_str(), g.role) < (page_no, owner_id, role)
        });
        let mut rendered_pool: BoundedVec<PageAtom> = BoundedVec::new();
        let mut cur = lo;
        while cur < ctx.rendered_order.len() {
            fuel.step(1)?;
            let g_idx = ctx.rendered_order[cur];
            let group = &ctx.rendered_owners[g_idx];
            if group.page != page_no || group.owner_id.as_str() != owner_id || group.role != role {
                break;
            }
            if group.side == ctx.side || group.side == ProvenanceSide::Shared {
                ctx.used_side[g_idx] = true;
                for atom in &group.atoms {
                    rendered_pool.push(atom.clone(), fuel)?;
                }
            }
            cur += 1;
        }

        let mut group_ctx = OwnerGroupVerify {
            page_no,
            side_label: claims.side_label,
            owner_id,
            claimed_atoms: &claimed_atoms,
            rendered_pool: &rendered_pool,
            inv_index: ctx.inv_index,
            owner_verified_counts: ctx.owner_verified_counts,
            tolerance_pt: ctx.tolerance_pt,
            rules: &rules,
        };
        verify_owner_group_exact(&mut group_ctx, fuel)?;
    }

    Ok((
        claims.explained_claims.len() as u64,
        claims.data_count,
        claims.residual,
    ))
}

struct CallbackSideContext<'a> {
    page: &'a crate::model::PageDiff,
    side: ProvenanceSide,
    inv_index: &'a [(&'a str, SemanticRole, u64)],
    owner_verified_counts: &'a mut [u64],
    tolerance_pt: crate::ids::TolerancePt,
}

fn verify_page_side_with_callback<F>(
    ctx: &mut CallbackSideContext<'_>,
    render_owner: &mut F,
    fuel: &mut Fuel,
) -> Result<(u64, u64, u64)>
where
    F: FnMut(&OwnerRenderRequest<'_>, &mut Fuel) -> Result<Vec<PageAtom>>,
{
    let claims = collect_side_claims(ctx.page, ctx.side, fuel)?;
    let rules = MatcherRules::default();
    let page_no = ctx.page.page;

    let mut i = 0usize;
    while i < claims.explained_claims.len() {
        let owner_id_str = claims.explained_claims[i].0;
        let role = claims.explained_claims[i].1;
        let start = i;
        while i < claims.explained_claims.len()
            && claims.explained_claims[i].0 == owner_id_str
            && claims.explained_claims[i].1 == role
        {
            i += 1;
        }

        let mut claimed_atoms: BoundedVec<PageAtom> = BoundedVec::new();
        claimed_atoms.try_reserve_exact(i - start, fuel)?;
        for &(_, _, atom_idx) in &claims.explained_claims[start..i] {
            claimed_atoms.push(claims.atoms[atom_idx].clone(), fuel)?;
        }

        let owner_id = OwnerId::parse(owner_id_str)?;
        let req = OwnerRenderRequest {
            owner_id: &owner_id,
            role,
            page: page_no,
            side: ctx.side,
            claimed_atom_count: claimed_atoms.len(),
        };
        let rendered = render_owner(&req, fuel)?;
        for (a_idx, atom) in rendered.iter().enumerate() {
            fuel.step(1)?;
            atom.validate_fields_at("rendered_owner_atoms", Some(a_idx))?;
        }

        let mut group_ctx = OwnerGroupVerify {
            page_no,
            side_label: claims.side_label,
            owner_id: owner_id_str,
            claimed_atoms: &claimed_atoms,
            rendered_pool: &rendered,
            inv_index: ctx.inv_index,
            owner_verified_counts: ctx.owner_verified_counts,
            tolerance_pt: ctx.tolerance_pt,
            rules: &rules,
        };
        verify_owner_group_exact(&mut group_ctx, fuel)?;
    }

    Ok((
        claims.explained_claims.len() as u64,
        claims.data_count,
        claims.residual,
    ))
}

struct SideClaims<'a> {
    side_label: &'static str,
    atoms: &'a [PageAtom],
    explained_claims: BoundedVec<(&'a str, SemanticRole, usize)>,
    data_count: u64,
    residual: u64,
}

fn collect_side_claims<'a>(
    page: &'a crate::model::PageDiff,
    side: ProvenanceSide,
    fuel: &mut Fuel,
) -> Result<SideClaims<'a>> {
    let page_no = page.page;
    let (side_label, atoms, assignments) = match side {
        ProvenanceSide::Input => (
            "input",
            page.input_atoms.as_slice(),
            page.exact_cover.input_assignments.as_slice(),
        ),
        ProvenanceSide::Reference | ProvenanceSide::Shared => (
            "reference",
            page.reference_atoms.as_slice(),
            page.exact_cover.reference_assignments.as_slice(),
        ),
    };
    let mut atom_by_id: BoundedVec<(&str, usize)> = BoundedVec::new();
    atom_by_id.try_reserve_exact(atoms.len(), fuel)?;
    for (idx, atom) in atoms.iter().enumerate() {
        atom_by_id.push((atom.atom_id().as_str(), idx), fuel)?;
    }
    charge_sort_steps(atom_by_id.len(), fuel)?;
    atom_by_id.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut explained_claims: BoundedVec<(&str, SemanticRole, usize)> = BoundedVec::new();
    let mut residual = 0u64;
    let mut data_count = 0u64;

    for assign in assignments {
        fuel.step(1)?;
        match assign {
            AtomCoverAssignment::Explained {
                atom_id,
                role,
                owner_id,
            } => {
                let Ok(pos) = atom_by_id.binary_search_by(|e| e.0.cmp(atom_id.as_str())) else {
                    return Err(Error::RecoveryMismatch {
                        page: page_no,
                        side: side_label,
                        atom_id: atom_id.to_string(),
                        owner_id: owner_id.to_string(),
                        detail: "explained assignment references missing atom".to_string(),
                    });
                };
                if role.is_data_role() {
                    data_count += 1;
                }
                explained_claims.push((owner_id.as_str(), *role, atom_by_id[pos].1), fuel)?;
            }
            AtomCoverAssignment::Residual { .. } => {
                residual += 1;
            }
        }
    }

    charge_sort_steps(explained_claims.len(), fuel)?;
    explained_claims.sort_unstable_by(|a, b| {
        a.0.cmp(b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    Ok(SideClaims {
        side_label,
        atoms,
        explained_claims,
        data_count,
        residual,
    })
}

struct OwnerGroupVerify<'a> {
    page_no: u64,
    side_label: &'static str,
    owner_id: &'a str,
    claimed_atoms: &'a [PageAtom],
    rendered_pool: &'a [PageAtom],
    inv_index: &'a [(&'a str, SemanticRole, u64)],
    owner_verified_counts: &'a mut [u64],
    tolerance_pt: crate::ids::TolerancePt,
    rules: &'a MatcherRules,
}

fn verify_owner_group_exact(ctx: &mut OwnerGroupVerify<'_>, fuel: &mut Fuel) -> Result<()> {
    let page_no = ctx.page_no;
    let side_label = ctx.side_label;
    let owner_id = ctx.owner_id;
    let claimed_atoms = ctx.claimed_atoms;
    let rendered_pool = ctx.rendered_pool;
    let inv_index = ctx.inv_index;
    let tolerance_pt = ctx.tolerance_pt;
    let rules = ctx.rules;

    if rendered_pool.len() != claimed_atoms.len() {
        let first_id = claimed_atoms[0].atom_id().to_string();
        return Err(Error::RecoveryMismatch {
            page: page_no,
            side: side_label,
            atom_id: first_id,
            owner_id: owner_id.to_string(),
            detail: format!(
                "owner rendered {} atoms but {} atoms were claimed",
                rendered_pool.len(),
                claimed_atoms.len()
            ),
        });
    }

    if let Ok(inv_pos) = inv_index.binary_search_by(|e| e.0.cmp(owner_id)) {
        let next = checked_add_u64(
            ctx.owner_verified_counts[inv_pos],
            rendered_pool.len() as u64,
        )?;
        let cap = inv_index[inv_pos].2;
        if next > cap {
            return Err(Error::RecoveryMismatch {
                page: page_no,
                side: side_label,
                atom_id: claimed_atoms[0].atom_id().to_string(),
                owner_id: owner_id.to_string(),
                detail: format!(
                    "owner rendered {next} atoms across document exceeding expected_atoms {cap}"
                ),
            });
        }
        ctx.owner_verified_counts[inv_pos] = next;
    }

    let matched =
        match_atoms_without_visibility(claimed_atoms, rendered_pool, tolerance_pt, rules, fuel)?;

    for entry in &matched.ledger {
        match entry {
            LedgerEntry::Same { .. } => {}
            LedgerEntry::Moved {
                input_atom_id,
                shift_norm_pt,
                ..
            } => {
                return Err(Error::RecoveryMismatch {
                    page: page_no,
                    side: side_label,
                    atom_id: input_atom_id.to_string(),
                    owner_id: owner_id.to_string(),
                    detail: format!(
                        "re-rendered owner atom shifted by {shift_norm_pt:.6} pt exceeding recovery tolerance {}",
                        tolerance_pt.value()
                    ),
                });
            }
            LedgerEntry::InputOnly { input_atom_id, .. } => {
                return Err(Error::RecoveryMismatch {
                    page: page_no,
                    side: side_label,
                    atom_id: input_atom_id.to_string(),
                    owner_id: owner_id.to_string(),
                    detail: "no matching re-rendered atom produced by claimed semantic owner"
                        .to_string(),
                });
            }
            LedgerEntry::ReferenceOnly {
                reference_atom_id, ..
            } => {
                return Err(Error::RecoveryMismatch {
                    page: page_no,
                    side: side_label,
                    atom_id: reference_atom_id.to_string(),
                    owner_id: owner_id.to_string(),
                    detail: "owner rendered extra unmatched atom".to_string(),
                });
            }
        }
    }
    Ok(())
}
