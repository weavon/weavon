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
    weavon_base::sort::sort_unstable(&mut atom_ids);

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
    weavon_base::sort::sort_unstable_by(&mut sorted_owners, |a, b| {
        a.0.cmp(b.0).then_with(|| a.3.cmp(&b.3))
    });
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

pub(crate) fn check_counts(input: u64, reference: u64, empty: bool) -> Result<()> {
    if input == 0 {
        return Err(Error::InvalidNumber {
            path: "$.input.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if reference == 0 {
        return Err(Error::InvalidNumber {
            path: "$.reference.page_count".to_string(),
            detail: "page_count must be >= 1".to_string(),
        });
    }
    if empty {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "pages must contain at least one page".to_string(),
        });
    }

    Ok(())
}
fn check_raster(doc: &PageDiffDocument) -> Result<()> {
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

    Ok(())
}

fn atom_index<'a>(atoms: &'a [PageAtom], fuel: &mut Fuel) -> Result<BoundedVec<(&'a str, usize)>> {
    let mut ids = BoundedVec::new();
    ids.try_reserve_exact(atoms.len(), fuel)?;
    for (i, a) in atoms.iter().enumerate() {
        ids.push((a.atom_id().as_str(), i), fuel)?;
    }
    charge_sort_steps(ids.len(), fuel)?;
    weavon_base::sort::sort_unstable_by_key(&mut ids, |entry| entry.0);
    Ok(ids)
}
fn unseen(count: usize, fuel: &mut Fuel) -> Result<BoundedVec<bool>> {
    let mut seen = BoundedVec::new();
    seen.try_reserve_exact(count, fuel)?;
    for _ in 0..count {
        seen.push(false, fuel)?;
    }
    Ok(seen)
}

fn check_counts_against_ledger(
    page: &crate::model::PageDiff,
    pp: &str,
    counts: [u64; 4],
    max_shift: f64,
) -> Result<()> {
    let [same_n, moved_n, in_only_n, ref_only_n] = counts;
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
    Ok(())
}

mod recovery;
pub use recovery::{verify_owner_recovery, verify_owner_recovery_from_inventory};

mod validation;
pub(crate) use validation::validate_document_invariants;
use validation::*;
