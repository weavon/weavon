use super::*;
pub(super) struct DocRedrawTally {
    pub(super) tot_in: u64,
    pub(super) tot_ref: u64,
    pub(super) tot_same: u64,
    pub(super) tot_moved: u64,
    pub(super) tot_in_only: u64,
    pub(super) tot_ref_only: u64,
    pub(super) global_max_shift: f64,
    pub(super) total_pages: usize,
}

pub(super) fn parse_and_verify_redraw_metrics(
    node: JsonRef<'_>,
    tally: &DocRedrawTally,
    page_rasters: &[PageRasterMetrics],
    fuel: &mut Fuel,
) -> Result<RedrawMetrics> {
    let tot_in = tally.tot_in;
    let tot_ref = tally.tot_ref;
    let tot_same = tally.tot_same;
    let tot_moved = tally.tot_moved;
    let tot_in_only = tally.tot_in_only;
    let tot_ref_only = tally.tot_ref_only;
    let global_max_shift = tally.global_max_shift;
    let total_pages = tally.total_pages;
    let path = "$.redraw_metrics";
    check_object_keys(
        node,
        path,
        &[
            "total_input_atoms",
            "total_reference_atoms",
            "same_atoms",
            "moved_atoms",
            "input_only_atoms",
            "reference_only_atoms",
            "max_shift_pt",
            "matched_atom_share",
            "raster_summary",
        ],
        fuel,
    )?;

    let total_input_atoms = parse_u64(
        require_field(
            node,
            "total_input_atoms",
            &format!("{path}.total_input_atoms"),
        )?,
        &format!("{path}.total_input_atoms"),
    )?;
    let total_reference_atoms = parse_u64(
        require_field(
            node,
            "total_reference_atoms",
            &format!("{path}.total_reference_atoms"),
        )?,
        &format!("{path}.total_reference_atoms"),
    )?;
    let same_atoms = parse_u64(
        require_field(node, "same_atoms", &format!("{path}.same_atoms"))?,
        &format!("{path}.same_atoms"),
    )?;
    let moved_atoms = parse_u64(
        require_field(node, "moved_atoms", &format!("{path}.moved_atoms"))?,
        &format!("{path}.moved_atoms"),
    )?;
    let input_only_atoms = parse_u64(
        require_field(
            node,
            "input_only_atoms",
            &format!("{path}.input_only_atoms"),
        )?,
        &format!("{path}.input_only_atoms"),
    )?;
    let reference_only_atoms = parse_u64(
        require_field(
            node,
            "reference_only_atoms",
            &format!("{path}.reference_only_atoms"),
        )?,
        &format!("{path}.reference_only_atoms"),
    )?;
    let (max_shift_pt, _) = parse_nonnegative(
        require_field(node, "max_shift_pt", &format!("{path}.max_shift_pt"))?,
        &format!("{path}.max_shift_pt"),
    )?;
    let (matched_atom_share, matched_atom_share_dec) = parse_nonnegative(
        require_field(
            node,
            "matched_atom_share",
            &format!("{path}.matched_atom_share"),
        )?,
        &format!("{path}.matched_atom_share"),
    )?;
    if matched_atom_share_dec.cmp_exact(&ExactDec::from_u64(1)) == Ordering::Greater {
        return Err(Error::InvalidNumber {
            path: format!("{path}.matched_atom_share"),
            detail: format!("must be in [0.0, 1.0], got {matched_atom_share}"),
        });
    }

    check_count(
        total_input_atoms,
        tot_in,
        &format!("{path}.total_input_atoms"),
    )?;
    check_count(
        total_reference_atoms,
        tot_ref,
        &format!("{path}.total_reference_atoms"),
    )?;
    check_count(same_atoms, tot_same, &format!("{path}.same_atoms"))?;
    check_count(moved_atoms, tot_moved, &format!("{path}.moved_atoms"))?;
    check_count(
        input_only_atoms,
        tot_in_only,
        &format!("{path}.input_only_atoms"),
    )?;
    check_count(
        reference_only_atoms,
        tot_ref_only,
        &format!("{path}.reference_only_atoms"),
    )?;

    if (max_shift_pt - global_max_shift).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.max_shift_pt"),
            detail: format!("expected {global_max_shift}, got {max_shift_pt}"),
        });
    }
    let denom = tot_in.saturating_add(tot_ref);
    let exp_share = if denom == 0 {
        0.0
    } else {
        (2.0 * tot_same as f64) / denom as f64
    };
    if (matched_atom_share - exp_share).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.matched_atom_share"),
            detail: format!("expected {exp_share:.6}, got {matched_atom_share}"),
        });
    }

    let raster_summary = parse_raster_summary(node, total_pages, page_rasters, fuel)?;

    Ok(RedrawMetrics {
        total_input_atoms,
        total_reference_atoms,
        same_atoms,
        moved_atoms,
        input_only_atoms,
        reference_only_atoms,
        max_shift_pt,
        matched_atom_share,
        raster_summary,
    })
}
pub(super) fn parse_raster_summary(
    node: JsonRef<'_>,
    total_pages: usize,
    page_rasters: &[PageRasterMetrics],
    fuel: &mut Fuel,
) -> Result<Option<PageRasterMetrics>> {
    if !page_rasters.is_empty() && page_rasters.len() != total_pages {
        return Err(Error::SemanticViolation {
            path: "$.pages".to_string(),
            detail:
                "partial per-page raster coverage is forbidden; include raster on every page or none"
                    .to_string(),
        });
    }

    let raster_summary = match node.get("raster_summary") {
        None => {
            if !page_rasters.is_empty() {
                return Err(Error::SemanticViolation {
                    path: "$.redraw_metrics.raster_summary".to_string(),
                    detail: "required when pages include raster metrics".to_string(),
                });
            }
            None
        }
        Some(rs_node) => {
            let rs = parse_raster_metrics(rs_node, "$.redraw_metrics.raster_summary", fuel)?;
            if page_rasters.len() != total_pages {
                return Err(Error::SemanticViolation {
                    path: "$.redraw_metrics.raster_summary".to_string(),
                    detail: "requires raster metrics on every page".to_string(),
                });
            }
            let first_dpi = page_rasters[0].dpi;
            let mut sum_total_px = 0u64;
            let mut sum_diff_px = 0u64;
            let mut max_ch_delta = 0u8;
            let first_has_de = page_rasters[0].max_delta_e00.is_some();
            let mut max_de = 0.0f64;
            let first_has_pm = page_rasters[0].plate_mismatches.is_some();
            let mut sum_pm = 0u64;

            for pr in page_rasters {
                if pr.dpi != first_dpi {
                    return Err(Error::SemanticViolation {
                        path: "$.redraw_metrics.raster_summary.dpi".to_string(),
                        detail: format!(
                            "mixed per-page raster DPIs ({first_dpi} vs {}) are forbidden",
                            pr.dpi
                        ),
                    });
                }
                sum_total_px = checked_add_u64(sum_total_px, pr.total_pixels)?;
                sum_diff_px = checked_add_u64(sum_diff_px, pr.different_pixels)?;
                if pr.max_channel_delta > max_ch_delta {
                    max_ch_delta = pr.max_channel_delta;
                }
                if pr.max_delta_e00.is_some() != first_has_de {
                    return Err(Error::SemanticViolation {
                        path: "$.pages".to_string(),
                        detail:
                            "max_delta_e00 must be uniformly present across all rasterized pages"
                                .to_string(),
                    });
                }
                if let Some(de) = pr.max_delta_e00
                    && de > max_de
                {
                    max_de = de;
                }
                if pr.plate_mismatches.is_some() != first_has_pm {
                    return Err(Error::SemanticViolation {
                        path: "$.pages".to_string(),
                        detail:
                            "plate_mismatches must be uniformly present across all rasterized pages"
                                .to_string(),
                    });
                }
                if let Some(pm) = pr.plate_mismatches {
                    sum_pm = checked_add_u64(sum_pm, pm)?;
                }
            }

            if rs.dpi != first_dpi {
                return Err(Error::SemanticViolation {
                    path: "$.redraw_metrics.raster_summary.dpi".to_string(),
                    detail: "disagrees with page raster dpi".to_string(),
                });
            }
            check_count(
                rs.total_pixels,
                sum_total_px,
                "$.redraw_metrics.raster_summary.total_pixels",
            )?;
            check_count(
                rs.different_pixels,
                sum_diff_px,
                "$.redraw_metrics.raster_summary.different_pixels",
            )?;
            check_count(
                u64::from(rs.max_channel_delta),
                u64::from(max_ch_delta),
                "$.redraw_metrics.raster_summary.max_channel_delta",
            )?;

            match (first_has_de, rs.max_delta_e00) {
                (true, Some(val)) => {
                    if (val - max_de).abs() > 1e-9 {
                        return Err(Error::SemanticViolation {
                            path: "$.redraw_metrics.raster_summary.max_delta_e00".to_string(),
                            detail: format!("expected {max_de}, got {val}"),
                        });
                    }
                }
                (true, None) => {
                    return Err(Error::SemanticViolation {
                        path: "$.redraw_metrics.raster_summary.max_delta_e00".to_string(),
                        detail: "required when pages report max_delta_e00".to_string(),
                    });
                }
                (false, Some(_)) => {
                    return Err(Error::SemanticViolation {
                        path: "$.redraw_metrics.raster_summary.max_delta_e00".to_string(),
                        detail: "forbidden when no page reports max_delta_e00".to_string(),
                    });
                }
                (false, None) => {}
            }

            match (first_has_pm, rs.plate_mismatches) {
                (true, Some(val)) => {
                    check_count(
                        val,
                        sum_pm,
                        "$.redraw_metrics.raster_summary.plate_mismatches",
                    )?;
                }
                (true, None) => {
                    return Err(Error::SemanticViolation {
                        path: "$.redraw_metrics.raster_summary.plate_mismatches".to_string(),
                        detail: "required when pages report plate_mismatches".to_string(),
                    });
                }
                (false, Some(_)) => {
                    return Err(Error::SemanticViolation {
                        path: "$.redraw_metrics.raster_summary.plate_mismatches".to_string(),
                        detail: "forbidden when no page reports plate_mismatches".to_string(),
                    });
                }
                (false, None) => {}
            }
            Some(rs)
        }
    };
    Ok(raster_summary)
}

pub(super) struct DocSemanticTally {
    pub(super) profile: DiffProfile,
    pub(super) tot_in: u64,
    pub(super) tot_ref: u64,
    pub(super) tot_exp_in: u64,
    pub(super) tot_res_in: u64,
    pub(super) tot_exp_ref: u64,
    pub(super) tot_res_ref: u64,
    pub(super) actual_data_explained: u64,
    pub(super) inventory_data_total: u64,
}

pub(super) fn parse_and_verify_semantic_scores(
    node: JsonRef<'_>,
    tally: &DocSemanticTally,
    fuel: &mut Fuel,
) -> Result<SemanticScores> {
    let tot_in = tally.tot_in;
    let tot_ref = tally.tot_ref;
    let tot_exp_in = tally.tot_exp_in;
    let tot_res_in = tally.tot_res_in;
    let tot_exp_ref = tally.tot_exp_ref;
    let tot_res_ref = tally.tot_res_ref;

    let path = "$.semantic_scores";
    check_object_keys(
        node,
        path,
        &[
            "explained_input_atoms",
            "residual_input_atoms",
            "explained_reference_atoms",
            "residual_reference_atoms",
            "explained_share_input",
            "explained_share_reference",
            "data_role_explained_atoms",
            "data_role_total_atoms",
        ],
        fuel,
    )?;

    let explained_input_atoms = parse_u64(
        require_field(
            node,
            "explained_input_atoms",
            &format!("{path}.explained_input_atoms"),
        )?,
        &format!("{path}.explained_input_atoms"),
    )?;
    let residual_input_atoms = parse_u64(
        require_field(
            node,
            "residual_input_atoms",
            &format!("{path}.residual_input_atoms"),
        )?,
        &format!("{path}.residual_input_atoms"),
    )?;
    let explained_reference_atoms = parse_u64(
        require_field(
            node,
            "explained_reference_atoms",
            &format!("{path}.explained_reference_atoms"),
        )?,
        &format!("{path}.explained_reference_atoms"),
    )?;
    let residual_reference_atoms = parse_u64(
        require_field(
            node,
            "residual_reference_atoms",
            &format!("{path}.residual_reference_atoms"),
        )?,
        &format!("{path}.residual_reference_atoms"),
    )?;
    let (explained_share_input, explained_share_input_dec) = parse_nonnegative(
        require_field(
            node,
            "explained_share_input",
            &format!("{path}.explained_share_input"),
        )?,
        &format!("{path}.explained_share_input"),
    )?;
    let (explained_share_reference, explained_share_reference_dec) = parse_nonnegative(
        require_field(
            node,
            "explained_share_reference",
            &format!("{path}.explained_share_reference"),
        )?,
        &format!("{path}.explained_share_reference"),
    )?;
    if explained_share_input_dec.cmp_exact(&ExactDec::from_u64(1)) == Ordering::Greater {
        return Err(Error::InvalidNumber {
            path: format!("{path}.explained_share_input"),
            detail: format!("must be in [0.0, 1.0], got {explained_share_input}"),
        });
    }
    if explained_share_reference_dec.cmp_exact(&ExactDec::from_u64(1)) == Ordering::Greater {
        return Err(Error::InvalidNumber {
            path: format!("{path}.explained_share_reference"),
            detail: format!("must be in [0.0, 1.0], got {explained_share_reference}"),
        });
    }

    check_count(
        explained_input_atoms,
        tot_exp_in,
        &format!("{path}.explained_input_atoms"),
    )?;
    check_count(
        residual_input_atoms,
        tot_res_in,
        &format!("{path}.residual_input_atoms"),
    )?;
    check_count(
        explained_reference_atoms,
        tot_exp_ref,
        &format!("{path}.explained_reference_atoms"),
    )?;
    check_count(
        residual_reference_atoms,
        tot_res_ref,
        &format!("{path}.residual_reference_atoms"),
    )?;

    let exp_in_share = if tot_in == 0 {
        0.0
    } else {
        tot_exp_in as f64 / tot_in as f64
    };
    let exp_ref_share = if tot_ref == 0 {
        0.0
    } else {
        tot_exp_ref as f64 / tot_ref as f64
    };
    if (explained_share_input - exp_in_share).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.explained_share_input"),
            detail: format!("expected {exp_in_share:.6}, got {explained_share_input}"),
        });
    }
    if (explained_share_reference - exp_ref_share).abs() > 1e-6 {
        return Err(Error::SemanticViolation {
            path: format!("{path}.explained_share_reference"),
            detail: format!("expected {exp_ref_share:.6}, got {explained_share_reference}"),
        });
    }

    let data_role = parse_data_role(node, tally, path)?;

    Ok(SemanticScores {
        explained_input_atoms,
        residual_input_atoms,
        explained_reference_atoms,
        residual_reference_atoms,
        explained_share_input,
        explained_share_reference,
        data_role,
    })
}
pub(super) fn parse_data_role(
    node: JsonRef<'_>,
    tally: &DocSemanticTally,
    path: &str,
) -> Result<Option<DataRoleCounts>> {
    let profile = tally.profile;
    let tot_in = tally.tot_in;
    let tot_ref = tally.tot_ref;
    let tot_exp_in = tally.tot_exp_in;
    let tot_res_in = tally.tot_res_in;
    let tot_exp_ref = tally.tot_exp_ref;
    let tot_res_ref = tally.tot_res_ref;
    let actual_data_explained = tally.actual_data_explained;
    let inventory_data_total = tally.inventory_data_total;
    let d_exp_node = node.get("data_role_explained_atoms");
    let d_tot_node = node.get("data_role_total_atoms");
    let data_role = match (d_exp_node, d_tot_node) {
        (Some(en), Some(tn)) => {
            let d_exp = parse_u64(en, &format!("{path}.data_role_explained_atoms"))?;
            let d_tot = parse_u64(tn, &format!("{path}.data_role_total_atoms"))?;
            let total_atoms = checked_add_u64(tot_in, tot_ref)?;
            let total_exp = checked_add_u64(tot_exp_in, tot_exp_ref)?;
            let max_possible = checked_add_u64(
                actual_data_explained,
                checked_add_u64(tot_res_in, tot_res_ref)?,
            )?;
            if d_exp > d_tot {
                return Err(Error::SemanticViolation {
                    path: format!("{path}.data_role_explained_atoms"),
                    detail: format!("{d_exp} exceeds data_role_total_atoms {d_tot}"),
                });
            }
            if d_exp > total_exp {
                return Err(Error::SemanticViolation {
                    path: format!("{path}.data_role_explained_atoms"),
                    detail: format!("{d_exp} exceeds total explained atoms {total_exp}"),
                });
            }
            if d_tot > total_atoms {
                return Err(Error::SemanticViolation {
                    path: format!("{path}.data_role_total_atoms"),
                    detail: format!("{d_tot} exceeds total page atoms {total_atoms}"),
                });
            }
            check_count(
                d_exp,
                actual_data_explained,
                &format!("{path}.data_role_explained_atoms"),
            )?;
            check_count(
                d_tot,
                inventory_data_total,
                &format!("{path}.data_role_total_atoms"),
            )?;
            if d_tot > max_possible {
                return Err(Error::SemanticViolation {
                    path: format!("{path}.data_role_total_atoms"),
                    detail: format!(
                        "{d_tot} exceeds data_role_explained_atoms + residual atoms ({max_possible})"
                    ),
                });
            }
            Some(DataRoleCounts {
                explained_atoms: d_exp,
                total_atoms: d_tot,
            })
        }
        (None, None) => {
            if profile == DiffProfile::FigureCover {
                return Err(Error::SchemaViolation {
                    path: path.to_string(),
                    detail:
                        "figure_cover requires data_role_explained_atoms and data_role_total_atoms"
                            .to_string(),
                });
            }
            None
        }
        (Some(_), None) => {
            return Err(Error::SchemaViolation {
                path: format!("{path}.data_role_total_atoms"),
                detail: "dependent property 'data_role_total_atoms' required".to_string(),
            });
        }
        (None, Some(_)) => {
            return Err(Error::SchemaViolation {
                path: format!("{path}.data_role_explained_atoms"),
                detail: "dependent property 'data_role_explained_atoms' required".to_string(),
            });
        }
    };
    Ok(data_role)
}
