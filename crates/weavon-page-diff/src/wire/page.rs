use super::*;
pub(super) struct PageParseContext<'a> {
    pub(super) ordinals: &'a Ordinals,
    pub(super) input_pin: &'a DocumentPin,
    pub(super) reference_pin: &'a DocumentPin,
    pub(super) max_pages: u64,
    pub(super) prev_page: u64,
    pub(super) tolerance_pt: TolerancePt,
    pub(super) tol_dec: &'a ExactDec,
}

pub(super) struct ParsedPageBundle {
    pub(super) page: PageDiff,
    pub(super) page_max_shift: f64,
    pub(super) exp_in: u64,
    pub(super) res_in: u64,
    pub(super) exp_ref: u64,
    pub(super) res_ref: u64,
    pub(super) data_explained: u64,
    pub(super) assigned_owners: Vec<AssignedOwnerRef>,
}

pub(super) fn parse_and_verify_page(
    page_node: JsonRef<'_>,
    pp: &str,
    ctx: &PageParseContext<'_>,
    fuel: &mut Fuel,
) -> Result<ParsedPageBundle> {
    let input_pin = ctx.input_pin;
    let reference_pin = ctx.reference_pin;
    let (page_no, page_width_pt, page_height_pt) = dimensions(page_node, pp, ctx, fuel)?;
    let (input_atoms, in_decs) = parse_atom_list(
        ctx.ordinals,
        require_field(page_node, "input_atoms", &format!("{pp}.input_atoms"))?,
        &format!("{pp}.input_atoms"),
        fuel,
    )?;
    let (reference_atoms, ref_decs) = parse_atom_list(
        ctx.ordinals,
        require_field(
            page_node,
            "reference_atoms",
            &format!("{pp}.reference_atoms"),
        )?,
        &format!("{pp}.reference_atoms"),
        fuel,
    )?;

    if page_no > input_pin.page_count && !input_atoms.is_empty() {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.input_atoms"),
            detail: format!(
                "page {page_no} exceeds input.page_count {} so input_atoms must be empty",
                input_pin.page_count
            ),
        });
    }
    if page_no > reference_pin.page_count && !reference_atoms.is_empty() {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.reference_atoms"),
            detail: format!(
                "page {page_no} exceeds reference.page_count {} so reference_atoms must be empty",
                reference_pin.page_count
            ),
        });
    }

    validate_atom_stream(&input_atoms, &format!("{pp}.input_atoms"), fuel)?;
    validate_atom_stream(&reference_atoms, &format!("{pp}.reference_atoms"), fuel)?;

    let ledger_node = require_field(page_node, "ledger", &format!("{pp}.ledger"))?;
    let JsonKind::Array(ledger_len) = ledger_node.kind() else {
        return Err(Error::SchemaViolation {
            path: format!("{pp}.ledger"),
            detail: "expected array".to_string(),
        });
    };

    let mut scan = LedgerScan {
        input: Side::new(&input_atoms, &in_decs, fuel)?,
        reference: Side::new(&reference_atoms, &ref_decs, fuel)?,
        ledger: BoundedVec::new(),
        same_n: 0,
        moved_n: 0,
        in_only_n: 0,
        ref_only_n: 0,
        page_max_shift: 0.0,
    };
    scan.ledger.try_reserve_exact(ledger_len, fuel)?;
    for l_idx in 0..ledger_len {
        fuel.step(1)?;
        let entry_node = ledger_node
            .element(l_idx)
            .ok_or_else(|| Error::SchemaViolation {
                path: format!("{pp}.ledger[{l_idx}]"),
                detail: "missing ledger entry".to_string(),
            })?;
        let lp = format!("{pp}.ledger[{l_idx}]");
        let kind_str = require_str(entry_node, "kind", &format!("{lp}.kind"))?;
        let ak_str = require_str(entry_node, "atom_kind", &format!("{lp}.atom_kind"))?;
        let atom_kind = AtomKind::from_wire(ak_str).ok_or_else(|| Error::SchemaViolation {
            path: format!("{lp}.atom_kind"),
            detail: format!("unknown atom_kind '{}'", escape_control_chars(ak_str)),
        })?;

        match kind_str {
            "same" | "moved" => {
                scan.pair(entry_node, atom_kind, &lp, kind_str == "same", ctx, fuel)?
            }
            "input_only" => scan.input_only(entry_node, atom_kind, &lp, fuel)?,
            "reference_only" => scan.reference_only(entry_node, atom_kind, &lp, fuel)?,
            other => {
                return Err(Error::SchemaViolation {
                    path: format!("{lp}.kind"),
                    detail: format!(
                        "unknown ledger entry kind '{}'",
                        escape_control_chars(other)
                    ),
                });
            }
        }
    }
    let LedgerScan {
        input: Side { seen: seen_in, .. },
        reference: Side { seen: seen_ref, .. },
        ledger,
        same_n,
        moved_n,
        in_only_n,
        ref_only_n,
        page_max_shift,
    } = scan;
    for (idx, &seen) in seen_in.iter().enumerate() {
        if !seen {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.ledger"),
                detail: format!(
                    "missing input atom '{}'",
                    input_atoms[idx].atom_id().as_str()
                ),
            });
        }
    }
    for (idx, &seen) in seen_ref.iter().enumerate() {
        if !seen {
            return Err(Error::SemanticViolation {
                path: format!("{pp}.ledger"),
                detail: format!(
                    "missing reference atom '{}'",
                    reference_atoms[idx].atom_id().as_str()
                ),
            });
        }
    }

    let exact_cover = parse_exact_cover(
        require_field(page_node, "exact_cover", &format!("{pp}.exact_cover"))?,
        &format!("{pp}.exact_cover"),
        fuel,
    )?;
    let cover_stats = validate_page_cover(
        &input_atoms,
        &reference_atoms,
        &exact_cover,
        &format!("{pp}.exact_cover"),
        fuel,
    )?;

    let expected_summary = ExpectedPageSummary {
        in_count: input_atoms.len() as u64,
        ref_count: reference_atoms.len() as u64,
        same_n,
        moved_n,
        in_only_n,
        ref_only_n,
        max_shift: page_max_shift,
    };
    let summary = parse_and_verify_page_summary(
        require_field(page_node, "summary", &format!("{pp}.summary"))?,
        &format!("{pp}.summary"),
        &expected_summary,
        fuel,
    )?;

    let raster = match page_node.get("raster") {
        Some(r_node) => Some(parse_raster_metrics(r_node, &format!("{pp}.raster"), fuel)?),
        None => None,
    };

    Ok(ParsedPageBundle {
        page: PageDiff {
            page: page_no,
            page_width_pt,
            page_height_pt,
            input_atoms,
            reference_atoms,
            ledger: ledger.into_vec(),
            exact_cover,
            summary,
            raster,
        },
        page_max_shift,
        exp_in: cover_stats.explained_input,
        res_in: cover_stats.residual_input,
        exp_ref: cover_stats.explained_reference,
        res_ref: cover_stats.residual_reference,
        data_explained: cover_stats.data_role_explained,
        assigned_owners: cover_stats.assigned_owners,
    })
}

pub(super) struct Side<'a> {
    atoms: &'a [PageAtom],
    decs: &'a [AtomExactDec],
    index: BoundedVec<(&'a str, usize)>,
    seen: BoundedVec<bool>,
}
impl<'a> Side<'a> {
    pub(super) fn new(
        atoms: &'a [PageAtom],
        decs: &'a [AtomExactDec],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        let index = build_atom_index(atoms, fuel)?;
        let mut seen = BoundedVec::new();
        seen.try_reserve_exact(atoms.len(), fuel)?;
        for _ in atoms {
            seen.push(false, fuel)?;
        }
        Ok(Self {
            atoms,
            decs,
            index,
            seen,
        })
    }
}
pub(super) struct LedgerScan<'a> {
    input: Side<'a>,
    reference: Side<'a>,
    ledger: BoundedVec<LedgerEntry>,
    same_n: u64,
    moved_n: u64,
    in_only_n: u64,
    ref_only_n: u64,
    page_max_shift: f64,
}
impl LedgerScan<'_> {
    pub(super) fn pair(
        &mut self,
        entry_node: JsonRef<'_>,
        atom_kind: AtomKind,
        lp: &str,
        is_same: bool,
        ctx: &PageParseContext<'_>,
        fuel: &mut Fuel,
    ) -> Result<()> {
        let tolerance_pt = ctx.tolerance_pt;
        let tol_dec = ctx.tol_dec;
        if is_same {
            check_object_keys(
                entry_node,
                lp,
                &[
                    "kind",
                    "atom_kind",
                    "input_atom_id",
                    "reference_atom_id",
                    "shift_pt",
                    "shift_norm_pt",
                ],
                fuel,
            )?;
        } else {
            check_object_keys(
                entry_node,
                lp,
                &[
                    "kind",
                    "atom_kind",
                    "input_atom_id",
                    "reference_atom_id",
                    "shift_pt",
                    "shift_norm_pt",
                    "rule",
                ],
                fuel,
            )?;
        }
        let in_id = AtomId::parse(require_str(
            entry_node,
            "input_atom_id",
            &format!("{lp}.input_atom_id"),
        )?)?;
        let ref_id = AtomId::parse(require_str(
            entry_node,
            "reference_atom_id",
            &format!("{lp}.reference_atom_id"),
        )?)?;
        let (shift_pt, shift_dec) = parse_point2d_dec(
            require_field(entry_node, "shift_pt", &format!("{lp}.shift_pt"))?,
            &format!("{lp}.shift_pt"),
        )?;
        let (norm, norm_dec) = parse_nonnegative(
            require_field(entry_node, "shift_norm_pt", &format!("{lp}.shift_norm_pt"))?,
            &format!("{lp}.shift_norm_pt"),
        )?;
        if !is_same && norm <= 0.0 {
            return Err(Error::InvalidNumber {
                path: format!("{lp}.shift_norm_pt"),
                detail: "moved entry requires shift_norm_pt > 0.0".to_string(),
            });
        }

        let rule = if !is_same {
            match entry_node.get("rule") {
                Some(n) => {
                    let JsonKind::String(s) = n.kind() else {
                        return Err(Error::SchemaViolation {
                            path: format!("{lp}.rule"),
                            detail: "expected string".to_string(),
                        });
                    };
                    Some(RuleId::parse(s)?)
                }
                None => None,
            }
        } else {
            None
        };

        let in_pos = lookup_atom(&self.input.index, in_id.as_str()).ok_or_else(|| {
            Error::SemanticViolation {
                path: format!("{lp}.input_atom_id"),
                detail: format!("unknown input atom '{}'", in_id.as_str()),
            }
        })?;
        if self.input.seen[in_pos] {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.input_atom_id"),
                detail: format!("duplicate ledger assignment for '{}'", in_id.as_str()),
            });
        }
        self.input.seen[in_pos] = true;

        let ref_pos = lookup_atom(&self.reference.index, ref_id.as_str()).ok_or_else(|| {
            Error::SemanticViolation {
                path: format!("{lp}.reference_atom_id"),
                detail: format!("unknown reference atom '{}'", ref_id.as_str()),
            }
        })?;
        if self.reference.seen[ref_pos] {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.reference_atom_id"),
                detail: format!("duplicate ledger assignment for '{}'", ref_id.as_str()),
            });
        }
        self.reference.seen[ref_pos] = true;

        if self.input.atoms[in_pos].kind() != atom_kind {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.atom_kind"),
                detail: format!(
                    "mismatch with input atom '{}' kind '{}'",
                    in_id.as_str(),
                    self.input.atoms[in_pos].kind().as_str()
                ),
            });
        }
        if self.reference.atoms[ref_pos].kind() != atom_kind {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.atom_kind"),
                detail: format!(
                    "mismatch with reference atom '{}' kind '{}'",
                    ref_id.as_str(),
                    self.reference.atoms[ref_pos].kind().as_str()
                ),
            });
        }

        self.same_n += u64::from(is_same);
        self.moved_n += u64::from(!is_same);
        verify_paired_atom_exact(
            &PairedAtomCheck {
                in_atom: &self.input.atoms[in_pos],
                in_dec: &self.input.decs[in_pos],
                ref_atom: &self.reference.atoms[ref_pos],
                ref_dec: &self.reference.decs[ref_pos],
                is_same,
                tolerance_pt,
                tol_dec,
                shift_pt,
                norm,
                norm_dec: &norm_dec,
                rep_shift: &shift_dec,
                lp,
            },
            fuel,
        )?;

        if norm > self.page_max_shift {
            self.page_max_shift = norm;
        }

        if is_same {
            self.ledger.push(
                LedgerEntry::Same {
                    atom_kind,
                    input_atom_id: in_id,
                    reference_atom_id: ref_id,
                    shift_pt,
                    shift_norm_pt: norm,
                },
                fuel,
            )?;
        } else {
            self.ledger.push(
                LedgerEntry::Moved {
                    atom_kind,
                    input_atom_id: in_id,
                    reference_atom_id: ref_id,
                    shift_pt,
                    shift_norm_pt: norm,
                    rule,
                },
                fuel,
            )?;
        }
        Ok(())
    }
    pub(super) fn input_only(
        &mut self,
        entry_node: JsonRef<'_>,
        atom_kind: AtomKind,
        lp: &str,
        fuel: &mut Fuel,
    ) -> Result<()> {
        self.in_only_n += 1;
        check_object_keys(
            entry_node,
            lp,
            &["kind", "atom_kind", "input_atom_id", "bbox_pt", "rule"],
            fuel,
        )?;
        let in_id = AtomId::parse(require_str(
            entry_node,
            "input_atom_id",
            &format!("{lp}.input_atom_id"),
        )?)?;
        let (bbox_pt, bbox_dec) = parse_bbox_dec(
            require_field(entry_node, "bbox_pt", &format!("{lp}.bbox_pt"))?,
            &format!("{lp}.bbox_pt"),
        )?;
        let rule = parse_optional_rule(entry_node, lp)?;
        let in_pos = lookup_atom(&self.input.index, in_id.as_str()).ok_or_else(|| {
            Error::SemanticViolation {
                path: format!("{lp}.input_atom_id"),
                detail: format!("unknown input atom '{}'", in_id.as_str()),
            }
        })?;
        if self.input.seen[in_pos] {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.input_atom_id"),
                detail: format!("duplicate ledger assignment for '{}'", in_id.as_str()),
            });
        }
        self.input.seen[in_pos] = true;
        if self.input.atoms[in_pos].kind() != atom_kind {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.atom_kind"),
                detail: format!(
                    "mismatch with input atom '{}' kind '{}'",
                    in_id.as_str(),
                    self.input.atoms[in_pos].kind().as_str()
                ),
            });
        }
        if bbox_dec != self.input.decs[in_pos].bbox {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.bbox_pt"),
                detail: format!("disagrees with input atom '{}' bbox_pt", in_id.as_str()),
            });
        }
        self.ledger.push(
            LedgerEntry::InputOnly {
                atom_kind,
                input_atom_id: in_id,
                bbox_pt,
                rule,
            },
            fuel,
        )?;
        Ok(())
    }
    pub(super) fn reference_only(
        &mut self,
        entry_node: JsonRef<'_>,
        atom_kind: AtomKind,
        lp: &str,
        fuel: &mut Fuel,
    ) -> Result<()> {
        self.ref_only_n += 1;
        check_object_keys(
            entry_node,
            lp,
            &["kind", "atom_kind", "reference_atom_id", "bbox_pt", "rule"],
            fuel,
        )?;
        let ref_id = AtomId::parse(require_str(
            entry_node,
            "reference_atom_id",
            &format!("{lp}.reference_atom_id"),
        )?)?;
        let (bbox_pt, bbox_dec) = parse_bbox_dec(
            require_field(entry_node, "bbox_pt", &format!("{lp}.bbox_pt"))?,
            &format!("{lp}.bbox_pt"),
        )?;
        let rule = parse_optional_rule(entry_node, lp)?;
        let ref_pos = lookup_atom(&self.reference.index, ref_id.as_str()).ok_or_else(|| {
            Error::SemanticViolation {
                path: format!("{lp}.reference_atom_id"),
                detail: format!("unknown reference atom '{}'", ref_id.as_str()),
            }
        })?;
        if self.reference.seen[ref_pos] {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.reference_atom_id"),
                detail: format!("duplicate ledger assignment for '{}'", ref_id.as_str()),
            });
        }
        self.reference.seen[ref_pos] = true;
        if self.reference.atoms[ref_pos].kind() != atom_kind {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.atom_kind"),
                detail: format!(
                    "mismatch with reference atom '{}' kind '{}'",
                    ref_id.as_str(),
                    self.reference.atoms[ref_pos].kind().as_str()
                ),
            });
        }
        if bbox_dec != self.reference.decs[ref_pos].bbox {
            return Err(Error::SemanticViolation {
                path: format!("{lp}.bbox_pt"),
                detail: format!(
                    "disagrees with reference atom '{}' bbox_pt",
                    ref_id.as_str()
                ),
            });
        }
        self.ledger.push(
            LedgerEntry::ReferenceOnly {
                atom_kind,
                reference_atom_id: ref_id,
                bbox_pt,
                rule,
            },
            fuel,
        )?;
        Ok(())
    }
}

fn dimensions(
    page_node: JsonRef<'_>,
    pp: &str,
    ctx: &PageParseContext<'_>,
    fuel: &mut Fuel,
) -> Result<(u64, f64, f64)> {
    let max_pages = ctx.max_pages;
    let prev_page = ctx.prev_page;

    check_object_keys(
        page_node,
        pp,
        &[
            "page",
            "page_width_pt",
            "page_height_pt",
            "input_atoms",
            "reference_atoms",
            "ledger",
            "exact_cover",
            "summary",
            "raster",
        ],
        fuel,
    )?;

    let page_no = ctx.ordinals.parse(
        require_field(page_node, "page", &format!("{pp}.page"))?,
        &format!("{pp}.page"),
    )?;
    if page_no == 0 || page_no <= prev_page {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.page"),
            detail: format!(
                "page numbers must be strictly ascending, got {page_no} after {prev_page}"
            ),
        });
    }
    if page_no > max_pages {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.page"),
            detail: format!("page {page_no} exceeds max declared page_count {max_pages}"),
        });
    }

    let (page_width_pt, _) = parse_positive(
        require_field(page_node, "page_width_pt", &format!("{pp}.page_width_pt"))?,
        &format!("{pp}.page_width_pt"),
    )?;
    let (page_height_pt, _) = parse_positive(
        require_field(page_node, "page_height_pt", &format!("{pp}.page_height_pt"))?,
        &format!("{pp}.page_height_pt"),
    )?;

    Ok((page_no, page_width_pt, page_height_pt))
}
