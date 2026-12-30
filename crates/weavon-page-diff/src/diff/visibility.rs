use super::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ClipSig {
    pub(super) depth: u32,
    pub(super) hash: u64,
}

pub(super) fn compute_clip_sigs(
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

pub(super) struct ClipMatchPair<'a> {
    pub(super) in_atoms: &'a [PageAtom],
    pub(super) in_parents: &'a [Option<ClipLink>],
    pub(super) in_idx: usize,
    pub(super) ref_atoms: &'a [PageAtom],
    pub(super) ref_parents: &'a [Option<ClipLink>],
    pub(super) ref_idx: usize,
    pub(super) exact_zero: bool,
}

#[inline(never)]
pub(super) fn clips_match_exact(pair: &ClipMatchPair<'_>, fuel: &mut Fuel) -> Result<bool> {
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

#[inline(never)]
pub(super) fn scan_clipped_out_atoms(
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

pub(super) fn is_occluding_atom(atom: &PageAtom) -> bool {
    match atom {
        PageAtom::VectorPath { paint_op, .. } => !matches!(paint_op, PathPaintOp::Stroke { .. }),
        PageAtom::RasterImage { .. } => true,
        PageAtom::GlyphRun { .. } | PageAtom::Clip { .. } => false,
    }
}

#[inline(never)]
pub(super) fn sweep_overlaps(
    atoms: &[PageAtom],
    class: &dyn Fn(usize) -> Option<usize>,
    cross_class: bool,
    fuel: &mut Fuel,
    visit: &mut dyn FnMut(usize, usize, &mut Fuel) -> Result<()>,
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
    weavon_base::sort::sort_unstable_by(&mut rows, |&(a, _), &(b, _)| {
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
    weavon_base::sort::sort_unstable_by(&mut events, |a, b| {
        a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2))
    });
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

#[inline(never)]
pub(super) fn detect_occlusion_hazards(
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

    let has_occluder_hazard = has_unmatched_in_occluder
        || has_unmatched_ref_occluder
        || (has_unmatched_in_text && has_any_in_occluder);
    if monotonic && !has_occluder_hazard {
        return Ok(demote_in);
    }

    if !monotonic {
        sweep_overlaps(
            input_atoms,
            &|i| {
                (matched_ref_for_in[i].is_some() && input_atoms[i].kind() != AtomKind::Clip)
                    .then_some(0)
            },
            false,
            fuel,
            &mut |lower, upper, fuel| {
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
            &|i| {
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
            &mut |text, cover, fuel| {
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
