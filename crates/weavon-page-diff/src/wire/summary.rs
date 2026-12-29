use super::*;
pub(super) fn parse_optional_rule(entry_node: JsonRef<'_>, lp: &str) -> Result<Option<RuleId>> {
    match entry_node.get("rule") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{lp}.rule"),
                    detail: "expected string".to_string(),
                });
            };
            Ok(Some(RuleId::parse(s)?))
        }
        None => Ok(None),
    }
}

pub(super) fn parse_exact_cover(
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<ExactCoverPartition> {
    check_object_keys(
        node,
        path,
        &["input_assignments", "reference_assignments"],
        fuel,
    )?;
    let input_assignments = parse_cover_list(
        require_field(
            node,
            "input_assignments",
            &format!("{path}.input_assignments"),
        )?,
        &format!("{path}.input_assignments"),
        fuel,
    )?;
    let reference_assignments = parse_cover_list(
        require_field(
            node,
            "reference_assignments",
            &format!("{path}.reference_assignments"),
        )?,
        &format!("{path}.reference_assignments"),
        fuel,
    )?;
    Ok(ExactCoverPartition {
        input_assignments,
        reference_assignments,
    })
}

pub(super) fn parse_cover_list(
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<Vec<AtomCoverAssignment>> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected array".to_string(),
        });
    };
    let mut out: BoundedVec<AtomCoverAssignment> = BoundedVec::new();
    out.try_reserve_exact(len, fuel)?;
    for i in 0..len {
        fuel.step(1)?;
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: format!("{path}[{i}]"),
            detail: "missing assignment".to_string(),
        })?;
        let ap = format!("{path}[{i}]");
        let ck = require_str(el, "cover_kind", &format!("{ap}.cover_kind"))?;
        match ck {
            "explained" => {
                check_object_keys(
                    el,
                    &ap,
                    &["cover_kind", "atom_id", "role", "owner_id"],
                    fuel,
                )?;
                let atom_id = AtomId::parse(require_str(el, "atom_id", &format!("{ap}.atom_id"))?)?;
                let role_str = require_str(el, "role", &format!("{ap}.role"))?;
                let role =
                    SemanticRole::from_wire(role_str).ok_or_else(|| Error::SchemaViolation {
                        path: format!("{ap}.role"),
                        detail: format!(
                            "unknown semantic role '{}'",
                            escape_control_chars(role_str)
                        ),
                    })?;
                let owner_id =
                    OwnerId::parse(require_str(el, "owner_id", &format!("{ap}.owner_id"))?)?;
                out.push(
                    AtomCoverAssignment::Explained {
                        atom_id,
                        role,
                        owner_id,
                    },
                    fuel,
                )?;
            }
            "residual" => {
                check_object_keys(el, &ap, &["cover_kind", "atom_id", "residual_reason"], fuel)?;
                let atom_id = AtomId::parse(require_str(el, "atom_id", &format!("{ap}.atom_id"))?)?;
                let reason_str =
                    require_str(el, "residual_reason", &format!("{ap}.residual_reason"))?;
                let residual_reason = ResidualReason::from_wire(reason_str).ok_or_else(|| {
                    Error::SchemaViolation {
                        path: format!("{ap}.residual_reason"),
                        detail: format!(
                            "unknown residual_reason '{}'",
                            escape_control_chars(reason_str)
                        ),
                    }
                })?;
                out.push(
                    AtomCoverAssignment::Residual {
                        atom_id,
                        residual_reason,
                    },
                    fuel,
                )?;
            }
            other => {
                return Err(Error::SchemaViolation {
                    path: format!("{ap}.cover_kind"),
                    detail: format!("unknown cover_kind '{}'", escape_control_chars(other)),
                });
            }
        }
    }
    Ok(out.into_vec())
}

pub(super) struct ExpectedPageSummary {
    pub(super) in_count: u64,
    pub(super) ref_count: u64,
    pub(super) same_n: u64,
    pub(super) moved_n: u64,
    pub(super) in_only_n: u64,
    pub(super) ref_only_n: u64,
    pub(super) max_shift: f64,
}

pub(super) fn parse_and_verify_page_summary(
    node: JsonRef<'_>,
    path: &str,
    exp: &ExpectedPageSummary,
    fuel: &mut Fuel,
) -> Result<PageSummary> {
    let exp_in = exp.in_count;
    let exp_ref = exp.ref_count;
    let exp_same = exp.same_n;
    let exp_moved = exp.moved_n;
    let exp_in_only = exp.in_only_n;
    let exp_ref_only = exp.ref_only_n;
    let exp_max_shift = exp.max_shift;
    check_object_keys(
        node,
        path,
        &[
            "input_atom_count",
            "reference_atom_count",
            "same_count",
            "moved_count",
            "input_only_count",
            "reference_only_count",
            "max_shift_pt",
        ],
        fuel,
    )?;
    let input_atom_count = parse_u64(
        require_field(
            node,
            "input_atom_count",
            &format!("{path}.input_atom_count"),
        )?,
        &format!("{path}.input_atom_count"),
    )?;
    let reference_atom_count = parse_u64(
        require_field(
            node,
            "reference_atom_count",
            &format!("{path}.reference_atom_count"),
        )?,
        &format!("{path}.reference_atom_count"),
    )?;
    let same_count = parse_u64(
        require_field(node, "same_count", &format!("{path}.same_count"))?,
        &format!("{path}.same_count"),
    )?;
    let moved_count = parse_u64(
        require_field(node, "moved_count", &format!("{path}.moved_count"))?,
        &format!("{path}.moved_count"),
    )?;
    let input_only_count = parse_u64(
        require_field(
            node,
            "input_only_count",
            &format!("{path}.input_only_count"),
        )?,
        &format!("{path}.input_only_count"),
    )?;
    let reference_only_count = parse_u64(
        require_field(
            node,
            "reference_only_count",
            &format!("{path}.reference_only_count"),
        )?,
        &format!("{path}.reference_only_count"),
    )?;
    let (max_shift_pt, _) = parse_nonnegative(
        require_field(node, "max_shift_pt", &format!("{path}.max_shift_pt"))?,
        &format!("{path}.max_shift_pt"),
    )?;

    check_count(
        input_atom_count,
        exp_in,
        &format!("{path}.input_atom_count"),
    )?;
    check_count(
        reference_atom_count,
        exp_ref,
        &format!("{path}.reference_atom_count"),
    )?;
    check_count(same_count, exp_same, &format!("{path}.same_count"))?;
    check_count(moved_count, exp_moved, &format!("{path}.moved_count"))?;
    check_count(
        input_only_count,
        exp_in_only,
        &format!("{path}.input_only_count"),
    )?;
    check_count(
        reference_only_count,
        exp_ref_only,
        &format!("{path}.reference_only_count"),
    )?;
    if (max_shift_pt - exp_max_shift).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.max_shift_pt"),
            detail: format!("expected {exp_max_shift}, got {max_shift_pt}"),
        });
    }

    Ok(PageSummary {
        input_atom_count,
        reference_atom_count,
        same_count,
        moved_count,
        input_only_count,
        reference_only_count,
        max_shift_pt,
    })
}

pub(super) fn parse_raster_metrics(
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<PageRasterMetrics> {
    check_object_keys(
        node,
        path,
        &[
            "dpi",
            "total_pixels",
            "different_pixels",
            "max_channel_delta",
            "max_delta_e00",
            "plate_mismatches",
        ],
        fuel,
    )?;
    let dpi_u64 = parse_u64(
        require_field(node, "dpi", &format!("{path}.dpi"))?,
        &format!("{path}.dpi"),
    )?;
    let dpi = u32::try_from(dpi_u64).map_err(|_| Error::InvalidNumber {
        path: format!("{path}.dpi"),
        detail: format!("dpi out of range: {dpi_u64}"),
    })?;
    let total_pixels = parse_u64(
        require_field(node, "total_pixels", &format!("{path}.total_pixels"))?,
        &format!("{path}.total_pixels"),
    )?;
    let different_pixels = parse_u64(
        require_field(
            node,
            "different_pixels",
            &format!("{path}.different_pixels"),
        )?,
        &format!("{path}.different_pixels"),
    )?;
    let max_delta_u64 = parse_u64(
        require_field(
            node,
            "max_channel_delta",
            &format!("{path}.max_channel_delta"),
        )?,
        &format!("{path}.max_channel_delta"),
    )?;
    let max_channel_delta = u8::try_from(max_delta_u64).map_err(|_| Error::InvalidNumber {
        path: format!("{path}.max_channel_delta"),
        detail: format!("max_channel_delta must be in 0..=255, got {max_delta_u64}"),
    })?;
    let max_delta_e00 = match node.get("max_delta_e00") {
        Some(n) => {
            let (v, _) = parse_nonnegative(n, &format!("{path}.max_delta_e00"))?;
            Some(v)
        }
        None => None,
    };
    let plate_mismatches = match node.get("plate_mismatches") {
        Some(n) => Some(parse_u64(n, &format!("{path}.plate_mismatches"))?),
        None => None,
    };
    let metrics = PageRasterMetrics {
        dpi,
        total_pixels,
        different_pixels,
        max_channel_delta,
        max_delta_e00,
        plate_mismatches,
    };
    metrics.validate(path)?;
    Ok(metrics)
}
