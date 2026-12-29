use super::*;
pub(crate) struct PairedAtomCheck<'a> {
    pub(crate) in_atom: &'a PageAtom,
    pub(crate) in_dec: &'a AtomExactDec,
    pub(crate) ref_atom: &'a PageAtom,
    pub(crate) ref_dec: &'a AtomExactDec,
    pub(crate) is_same: bool,
    pub(crate) tolerance_pt: TolerancePt,
    pub(crate) tol_dec: &'a ExactDec,
    pub(crate) shift_pt: Point2D,
    pub(crate) norm: f64,
    pub(crate) norm_dec: &'a ExactDec,
    pub(crate) rep_shift: &'a [ExactDec; 2],
    pub(crate) lp: &'a str,
}

pub(crate) fn verify_paired_atom_exact(chk: &PairedAtomCheck<'_>, fuel: &mut Fuel) -> Result<()> {
    let PairedAtomCheck {
        shift_pt,
        norm,
        norm_dec,
        lp,
        tol_dec,
        tolerance_pt,
        is_same,
        ..
    } = *chk;
    if !norm.is_finite() || norm < 0.0 {
        return Err(Error::InvalidNumber {
            path: format!("{lp}.shift_norm_pt"),
            detail: "expected a non-negative finite shift".into(),
        });
    }
    let computed_norm = shift_norm(shift_pt.x(), shift_pt.y());
    if (norm - computed_norm).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{lp}.shift_norm_pt"),
            detail: format!(
                "{norm} disagrees with hypot({}, {}) = {computed_norm}",
                shift_pt.x(),
                shift_pt.y()
            ),
        });
    }

    if is_same {
        if tolerance_pt.is_zero() {
            if shift_pt.x() != 0.0 || shift_pt.y() != 0.0 || norm != 0.0 {
                return Err(Error::SemanticViolation {
                    path: lp.to_string(),
                    detail: "'same' requires exact zero shift when tolerance_pt == 0.0".to_string(),
                });
            }
        } else if norm_dec.cmp_exact(tol_dec) == Ordering::Greater {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.shift_norm_pt"),
                detail: format!(
                    "'same' shift {norm} exceeds tolerance_pt {}",
                    tolerance_pt.value()
                ),
            });
        }
    } else if norm_dec.cmp_exact(tol_dec) != Ordering::Greater {
        return Err(Error::SemanticViolation {
            path: format!("{lp}.shift_norm_pt"),
            detail: format!(
                "'moved' shift {norm} must exceed tolerance_pt {}",
                tolerance_pt.value()
            ),
        });
    }

    let zero = ExactDec::zero();
    let outcome = evaluate_pair_exact(
        chk.in_atom,
        chk.in_dec,
        chk.ref_atom,
        chk.ref_dec,
        if is_same && tolerance_pt.is_zero() {
            &zero
        } else {
            tol_dec
        },
        chk.lp,
        fuel,
    )?;

    if chk.is_same && !outcome.is_same {
        return Err(Error::SemanticViolation {
            path: chk.lp.to_string(),
            detail: format!(
                "derived displacement exceeds tolerance_pt {}",
                chk.tolerance_pt.value()
            ),
        });
    }
    if !chk.is_same && outcome.is_same {
        return Err(Error::SemanticViolation {
            path: chk.lp.to_string(),
            detail: format!(
                "derived displacement must exceed tolerance_pt {}",
                chk.tolerance_pt.value()
            ),
        });
    }

    let eps_1e9 = ExactDec::from_pow10(-9);
    if chk.rep_shift[0]
        .sub(&outcome.derived_dx)
        .abs()
        .cmp_exact(&eps_1e9)
        == Ordering::Greater
        || chk.rep_shift[1]
            .sub(&outcome.derived_dy)
            .abs()
            .cmp_exact(&eps_1e9)
            == Ordering::Greater
    {
        return Err(Error::SemanticViolation {
            path: format!("{}.shift_pt", chk.lp),
            detail: "reported shift_pt disagrees with derived displacement".to_string(),
        });
    }
    Ok(())
}
