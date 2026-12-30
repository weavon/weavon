use super::*;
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
    weavon_base::sort::sort_usize_by(&mut rendered_order, &|a, b| {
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

pub(super) fn verify_inventory_bytes_and_source(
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

pub(super) fn build_sorted_inventory_index<'a>(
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
    weavon_base::sort::sort_unstable_by(&mut inv_index, |a, b| a.0.cmp(b.0));
    Ok(inv_index)
}

pub(super) struct IndexedSideContext<'a> {
    pub(super) page: &'a crate::model::PageDiff,
    pub(super) side: ProvenanceSide,
    pub(super) rendered_owners: &'a [OwnerRenderedAtoms],
    pub(super) rendered_order: &'a [usize],
    pub(super) used_side: &'a mut [bool],
    pub(super) inv_index: &'a [(&'a str, SemanticRole, u64)],
    pub(super) owner_verified_counts: &'a mut [u64],
    pub(super) tolerance_pt: crate::ids::TolerancePt,
}

pub(super) fn verify_page_side_with_index(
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

pub(super) struct CallbackSideContext<'a> {
    pub(super) page: &'a crate::model::PageDiff,
    pub(super) side: ProvenanceSide,
    pub(super) inv_index: &'a [(&'a str, SemanticRole, u64)],
    pub(super) owner_verified_counts: &'a mut [u64],
    pub(super) tolerance_pt: crate::ids::TolerancePt,
}

pub(super) fn verify_page_side_with_callback<F>(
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

pub(super) struct SideClaims<'a> {
    pub(super) side_label: &'static str,
    pub(super) atoms: &'a [PageAtom],
    pub(super) explained_claims: BoundedVec<(&'a str, SemanticRole, usize)>,
    pub(super) data_count: u64,
    pub(super) residual: u64,
}

pub(super) fn collect_side_claims<'a>(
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
    weavon_base::sort::sort_unstable_by(&mut atom_by_id, |a, b| a.0.cmp(b.0));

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
    weavon_base::sort::sort_unstable_by(&mut explained_claims, |a, b| {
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

pub(super) struct OwnerGroupVerify<'a> {
    pub(super) page_no: u64,
    pub(super) side_label: &'static str,
    pub(super) owner_id: &'a str,
    pub(super) claimed_atoms: &'a [PageAtom],
    pub(super) rendered_pool: &'a [PageAtom],
    pub(super) inv_index: &'a [(&'a str, SemanticRole, u64)],
    pub(super) owner_verified_counts: &'a mut [u64],
    pub(super) tolerance_pt: crate::ids::TolerancePt,
    pub(super) rules: &'a MatcherRules,
}

pub(super) fn verify_owner_group_exact(
    ctx: &mut OwnerGroupVerify<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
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
