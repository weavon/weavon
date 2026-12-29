use super::*;
pub(crate) fn validate_document_invariants(doc: &PageDiffDocument, fuel: &mut Fuel) -> Result<()> {
    check_counts(
        doc.input.page_count,
        doc.reference.page_count,
        doc.pages.is_empty(),
    )?;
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

    crate::diff::check_subset(&doc.page_subset, &page_numbers, max_pages)?;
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
    check_raster(doc)?;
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

pub(super) fn check_max_shift(actual: f64, expected: f64, path: &str) -> Result<()> {
    if !actual.is_finite() || actual < 0.0 || (actual - expected).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.max_shift_pt"),
            detail: format!("expected {expected}, got {actual}"),
        });
    }
    Ok(())
}

pub(super) fn validate_page_ledger_conservation(
    page: &crate::model::PageDiff,
    tolerance_pt: TolerancePt,
    pp: &str,
    fuel: &mut Fuel,
) -> Result<f64> {
    let mut max_shift = 0.0_f64;
    let tol_dec = ExactDec::from_wire_f64(tolerance_pt.value());
    let in_ids = atom_index(&page.input_atoms, fuel)?;
    let ref_ids = atom_index(&page.reference_atoms, fuel)?;
    let mut seen_in = unseen(page.input_atoms.len(), fuel)?;
    let mut seen_ref = unseen(page.reference_atoms.len(), fuel)?;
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
    check_counts_against_ledger(
        page,
        pp,
        [same_n, moved_n, in_only_n, ref_only_n],
        max_shift,
    )?;
    Ok(max_shift)
}
