use super::*;
pub(super) fn match_atoms_internal(
    inp: &MatchInput<'_>,
    fuel: &mut Fuel,
) -> Result<PageMatchResult> {
    let input_atoms = inp.input_atoms;
    let reference_atoms = inp.reference_atoms;
    let in_clips = inp.in_clips;
    let ref_clips = inp.ref_clips;
    let tolerance_pt = inp.tolerance_pt;
    let tol_dec = ExactDec::from_wire_f64(tolerance_pt.value());

    let in_clip_sigs = compute_clip_sigs(input_atoms, in_clips, fuel)?;
    let ref_clip_sigs = compute_clip_sigs(reference_atoms, ref_clips, fuel)?;

    let Matches {
        mut matched_ref_for_in,
        mut ref_used,
    } = match_exact(inp, &in_clip_sigs, &ref_clip_sigs, fuel)?;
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
        weavon_base::sort::sort_usize_by(&mut rem_in, &|a, b| {
            cmp_discrete_key(&input_atoms[a], &input_atoms[b])
                .then_with(|| in_clip_sigs[a].cmp(&in_clip_sigs[b]))
                .then_with(|| cmp_point(&input_atoms[a], &input_atoms[b]))
                .then_with(|| a.cmp(&b))
        });
        charge_sort_steps(rem_ref.len(), fuel)?;
        weavon_base::sort::sort_usize_by(&mut rem_ref, &|a, b| {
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

    let mut pairs = Matches {
        matched_ref_for_in,
        ref_used,
    };
    let visibility = visibility(inp, &mut pairs, fuel)?;
    ledger(inp, pairs, visibility, fuel)
}
pub(super) struct Matches {
    matched_ref_for_in: BoundedVec<Option<(usize, PairClassification)>>,
    ref_used: BoundedVec<bool>,
}
#[inline(never)]
pub(super) fn match_exact(
    inp: &MatchInput<'_>,
    in_clip_sigs: &[ClipSig],
    ref_clip_sigs: &[ClipSig],
    fuel: &mut Fuel,
) -> Result<Matches> {
    let input_atoms = inp.input_atoms;
    let reference_atoms = inp.reference_atoms;
    let in_clips = inp.in_clips;
    let ref_clips = inp.ref_clips;
    let tolerance_pt = inp.tolerance_pt;
    let n_in = input_atoms.len();
    let n_ref = reference_atoms.len();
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
        weavon_base::sort::sort_u64_usize_by(&mut in_order, &|(ha, a), (hb, b)| {
            ha.cmp(&hb)
                .then_with(|| in_clip_sigs[a].cmp(&in_clip_sigs[b]))
                .then_with(|| cmp_exact_full(&input_atoms[a], &input_atoms[b]))
                .then_with(|| a.cmp(&b))
        });
        charge_sort_steps(n_ref, fuel)?;
        weavon_base::sort::sort_u64_usize_by(&mut ref_order, &|(ha, a), (hb, b)| {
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

    Ok(Matches {
        matched_ref_for_in,
        ref_used,
    })
}
#[inline(never)]
pub(super) fn visibility(
    inp: &MatchInput<'_>,
    pairs: &mut Matches,
    fuel: &mut Fuel,
) -> Result<PageVisibilityReport> {
    let Matches {
        matched_ref_for_in,
        ref_used,
    } = pairs;
    let input_atoms = inp.input_atoms;
    let reference_atoms = inp.reference_atoms;
    let in_clips = inp.in_clips;
    let ref_clips = inp.ref_clips;
    let tolerance_pt = inp.tolerance_pt;
    let enforce_visibility = inp.enforce_visibility;
    let n_in = input_atoms.len();
    let n_ref = reference_atoms.len();
    let tol_dec = ExactDec::from_wire_f64(tolerance_pt.value());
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
                weavon_base::sort::sort_usize_by(&mut unmatched_in, &|a, b| {
                    cmp_discrete_key(&input_atoms[a], &input_atoms[b]).then_with(|| a.cmp(&b))
                });
                charge_sort_steps(unmatched_ref.len(), fuel)?;
                weavon_base::sort::sort_usize_by(&mut unmatched_ref, &|a, b| {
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

    Ok(visibility)
}
#[inline(never)]
pub(super) fn ledger(
    inp: &MatchInput<'_>,
    pairs: Matches,
    visibility: PageVisibilityReport,
    fuel: &mut Fuel,
) -> Result<PageMatchResult> {
    let Matches {
        matched_ref_for_in,
        ref_used,
    } = pairs;
    let input_atoms = inp.input_atoms;
    let reference_atoms = inp.reference_atoms;

    let rules = inp.rules;
    let n_in = input_atoms.len();
    let n_ref = reference_atoms.len();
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
