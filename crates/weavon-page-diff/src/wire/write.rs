use super::*;
pub(super) fn write_document(
    doc: &PageDiffDocument,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_str("schema", SCHEMA_NAME, true, out, fuel)?;
    write_kv_str("schema_version", SCHEMA_VERSION, false, out, fuel)?;
    write_kv_str("profile", doc.profile.as_str(), false, out, fuel)?;

    write_key("input", false, out, fuel)?;
    write_document_pin(&doc.input, out, fuel)?;

    write_key("reference", false, out, fuel)?;
    write_document_pin(&doc.reference, out, fuel)?;

    write_kv_f64("tolerance_pt", doc.tolerance_pt.value(), false, out, fuel)?;
    write_kv_str("coord_origin", doc.coord_origin.as_str(), false, out, fuel)?;

    write_key("pages", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, page) in doc.pages.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_page(page, out, fuel)?;
    }
    out.push(b']', fuel)?;

    if let Some(subset) = &doc.page_subset {
        write_key("page_subset", false, out, fuel)?;
        out.push(b'[', fuel)?;
        for (idx, &p) in subset.iter().enumerate() {
            if idx > 0 {
                out.push(b',', fuel)?;
            }
            write_u64(p, out, fuel)?;
        }
        out.push(b']', fuel)?;
    }

    if let Some(inv) = &doc.owner_inventory {
        write_key("owner_inventory", false, out, fuel)?;
        write_owner_inventory(inv, out, fuel)?;
    }

    write_key("redraw_metrics", false, out, fuel)?;
    write_redraw_metrics(&doc.redraw_metrics, out, fuel)?;

    write_key("semantic_scores", false, out, fuel)?;
    write_semantic_scores(&doc.semantic_scores, out, fuel)?;

    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_document_pin(
    pin: &DocumentPin,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_str(
        "digest_sha256",
        &pin.digest_sha256.to_hex_string(),
        true,
        out,
        fuel,
    )?;
    write_kv_u64("page_count", pin.page_count, false, out, fuel)?;
    if let Some(src) = &pin.source_id {
        write_kv_str("source_id", src.as_str(), false, out, fuel)?;
    }
    if let Some(icc) = &pin.icc_profile_sha256 {
        write_kv_str("icc_profile_sha256", &icc.to_hex_string(), false, out, fuel)?;
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_owner_inventory(
    inv: &OwnerInventory,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_str(
        "inventory_digest_sha256",
        &inv.inventory_digest_sha256.to_hex_string(),
        true,
        out,
        fuel,
    )?;
    write_kv_str(
        "inventory_source",
        inv.inventory_source.as_str(),
        false,
        out,
        fuel,
    )?;
    write_key("owners", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, entry) in inv.owners.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        out.push(b'{', fuel)?;
        write_kv_str("owner_id", entry.owner_id.as_str(), true, out, fuel)?;
        write_kv_str("role", entry.role.as_str(), false, out, fuel)?;
        write_kv_u64("expected_atoms", entry.expected_atoms, false, out, fuel)?;
        out.push(b'}', fuel)?;
    }
    out.push(b']', fuel)?;
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_page(page: &PageDiff, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_u64("page", page.page, true, out, fuel)?;
    write_kv_f64("page_width_pt", page.page_width_pt, false, out, fuel)?;
    write_kv_f64("page_height_pt", page.page_height_pt, false, out, fuel)?;

    write_key("input_atoms", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, atom) in page.input_atoms.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_atom(atom, out, fuel)?;
    }
    out.push(b']', fuel)?;

    write_key("reference_atoms", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, atom) in page.reference_atoms.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_atom(atom, out, fuel)?;
    }
    out.push(b']', fuel)?;

    write_key("ledger", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, entry) in page.ledger.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_ledger_entry(entry, out, fuel)?;
    }
    out.push(b']', fuel)?;

    write_key("exact_cover", false, out, fuel)?;
    write_exact_cover(&page.exact_cover, out, fuel)?;

    write_key("summary", false, out, fuel)?;
    write_page_summary(&page.summary, out, fuel)?;

    if let Some(r) = &page.raster {
        write_key("raster", false, out, fuel)?;
        write_raster_metrics(r, out, fuel)?;
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_atom(atom: &PageAtom, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    fuel.step(1)?;
    out.push(b'{', fuel)?;
    write_kv_str("atom_id", atom.atom_id().as_str(), true, out, fuel)?;
    write_kv_str("kind", atom.kind().as_str(), false, out, fuel)?;
    write_kv_u64("paint_order", atom.paint_order(), false, out, fuel)?;
    write_key("bbox_pt", false, out, fuel)?;
    write_f64_array(&atom.bbox_pt().as_array(), out, fuel)?;
    if let Some(cid) = atom.clip_id() {
        write_kv_str("clip_id", cid.as_str(), false, out, fuel)?;
    }
    if let Some(tr) = atom.transform() {
        write_key("transform", false, out, fuel)?;
        write_f64_array(&tr.as_array(), out, fuel)?;
    }

    match atom {
        PageAtom::GlyphRun {
            text,
            font_id,
            font_size_pt,
            origin_pt,
            advance_pt,
            outline_digest_sha256,
            glyph_count,
            ..
        } => {
            write_kv_str("text", text, false, out, fuel)?;
            write_kv_str("font_id", font_id.as_str(), false, out, fuel)?;
            write_kv_f64("font_size_pt", *font_size_pt, false, out, fuel)?;
            write_key("origin_pt", false, out, fuel)?;
            write_f64_array(&origin_pt.as_array(), out, fuel)?;
            write_kv_f64("advance_pt", *advance_pt, false, out, fuel)?;
            write_kv_str(
                "outline_digest_sha256",
                &outline_digest_sha256.to_hex_string(),
                false,
                out,
                fuel,
            )?;
            write_kv_u64("glyph_count", *glyph_count, false, out, fuel)?;
        }
        PageAtom::VectorPath {
            paint_op,
            segment_count,
            path_digest_sha256,
            color_space,
            ..
        } => {
            write_kv_str("paint_op", paint_op.wire_name(), false, out, fuel)?;
            write_kv_u64("segment_count", *segment_count, false, out, fuel)?;
            if let Some(sw) = paint_op.stroke_width_pt() {
                write_kv_f64("stroke_width_pt", sw, false, out, fuel)?;
            }
            write_kv_str(
                "path_digest_sha256",
                &path_digest_sha256.to_hex_string(),
                false,
                out,
                fuel,
            )?;
            write_kv_str("color_space", color_space.as_str(), false, out, fuel)?;
        }
        PageAtom::RasterImage {
            pixel_width,
            pixel_height,
            pixel_digest_sha256,
            color_space,
            effective_dpi,
            ..
        } => {
            write_kv_u64("pixel_width", *pixel_width, false, out, fuel)?;
            write_kv_u64("pixel_height", *pixel_height, false, out, fuel)?;
            write_kv_str(
                "pixel_digest_sha256",
                &pixel_digest_sha256.to_hex_string(),
                false,
                out,
                fuel,
            )?;
            write_kv_str("color_space", color_space.as_str(), false, out, fuel)?;
            write_kv_f64("effective_dpi", *effective_dpi, false, out, fuel)?;
        }
        PageAtom::Clip {
            clip_rule,
            path_digest_sha256,
            ..
        } => {
            write_kv_str("clip_rule", clip_rule.as_str(), false, out, fuel)?;
            write_kv_str(
                "path_digest_sha256",
                &path_digest_sha256.to_hex_string(),
                false,
                out,
                fuel,
            )?;
        }
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_ledger_entry(
    entry: &LedgerEntry,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    out.push(b'{', fuel)?;
    match entry {
        LedgerEntry::Same {
            atom_kind,
            input_atom_id,
            reference_atom_id,
            shift_pt,
            shift_norm_pt,
        } => {
            write_kv_str("kind", "same", true, out, fuel)?;
            write_kv_str("atom_kind", atom_kind.as_str(), false, out, fuel)?;
            write_kv_str("input_atom_id", input_atom_id.as_str(), false, out, fuel)?;
            write_kv_str(
                "reference_atom_id",
                reference_atom_id.as_str(),
                false,
                out,
                fuel,
            )?;
            write_key("shift_pt", false, out, fuel)?;
            write_f64_array(&shift_pt.as_array(), out, fuel)?;
            write_kv_f64("shift_norm_pt", *shift_norm_pt, false, out, fuel)?;
        }
        LedgerEntry::Moved {
            atom_kind,
            input_atom_id,
            reference_atom_id,
            shift_pt,
            shift_norm_pt,
            rule,
        } => {
            write_kv_str("kind", "moved", true, out, fuel)?;
            write_kv_str("atom_kind", atom_kind.as_str(), false, out, fuel)?;
            write_kv_str("input_atom_id", input_atom_id.as_str(), false, out, fuel)?;
            write_kv_str(
                "reference_atom_id",
                reference_atom_id.as_str(),
                false,
                out,
                fuel,
            )?;
            write_key("shift_pt", false, out, fuel)?;
            write_f64_array(&shift_pt.as_array(), out, fuel)?;
            write_kv_f64("shift_norm_pt", *shift_norm_pt, false, out, fuel)?;
            if let Some(r) = rule {
                write_kv_str("rule", r.as_str(), false, out, fuel)?;
            }
        }
        LedgerEntry::InputOnly {
            atom_kind,
            input_atom_id,
            bbox_pt,
            rule,
        } => {
            write_kv_str("kind", "input_only", true, out, fuel)?;
            write_kv_str("atom_kind", atom_kind.as_str(), false, out, fuel)?;
            write_kv_str("input_atom_id", input_atom_id.as_str(), false, out, fuel)?;
            write_key("bbox_pt", false, out, fuel)?;
            write_f64_array(&bbox_pt.as_array(), out, fuel)?;
            if let Some(r) = rule {
                write_kv_str("rule", r.as_str(), false, out, fuel)?;
            }
        }
        LedgerEntry::ReferenceOnly {
            atom_kind,
            reference_atom_id,
            bbox_pt,
            rule,
        } => {
            write_kv_str("kind", "reference_only", true, out, fuel)?;
            write_kv_str("atom_kind", atom_kind.as_str(), false, out, fuel)?;
            write_kv_str(
                "reference_atom_id",
                reference_atom_id.as_str(),
                false,
                out,
                fuel,
            )?;
            write_key("bbox_pt", false, out, fuel)?;
            write_f64_array(&bbox_pt.as_array(), out, fuel)?;
            if let Some(r) = rule {
                write_kv_str("rule", r.as_str(), false, out, fuel)?;
            }
        }
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_exact_cover(
    cover: &ExactCoverPartition,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_key("input_assignments", true, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, a) in cover.input_assignments.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_cover_assignment(a, out, fuel)?;
    }
    out.push(b']', fuel)?;

    write_key("reference_assignments", false, out, fuel)?;
    out.push(b'[', fuel)?;
    for (idx, a) in cover.reference_assignments.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_cover_assignment(a, out, fuel)?;
    }
    out.push(b']', fuel)?;
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_cover_assignment(
    a: &AtomCoverAssignment,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    out.push(b'{', fuel)?;
    match a {
        AtomCoverAssignment::Explained {
            atom_id,
            role,
            owner_id,
        } => {
            write_kv_str("cover_kind", "explained", true, out, fuel)?;
            write_kv_str("atom_id", atom_id.as_str(), false, out, fuel)?;
            write_kv_str("role", role.as_str(), false, out, fuel)?;
            write_kv_str("owner_id", owner_id.as_str(), false, out, fuel)?;
        }
        AtomCoverAssignment::Residual {
            atom_id,
            residual_reason,
        } => {
            write_kv_str("cover_kind", "residual", true, out, fuel)?;
            write_kv_str("atom_id", atom_id.as_str(), false, out, fuel)?;
            write_kv_str(
                "residual_reason",
                residual_reason.as_str(),
                false,
                out,
                fuel,
            )?;
        }
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_page_summary(
    s: &PageSummary,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_u64("input_atom_count", s.input_atom_count, true, out, fuel)?;
    write_kv_u64(
        "reference_atom_count",
        s.reference_atom_count,
        false,
        out,
        fuel,
    )?;
    write_kv_u64("same_count", s.same_count, false, out, fuel)?;
    write_kv_u64("moved_count", s.moved_count, false, out, fuel)?;
    write_kv_u64("input_only_count", s.input_only_count, false, out, fuel)?;
    write_kv_u64(
        "reference_only_count",
        s.reference_only_count,
        false,
        out,
        fuel,
    )?;
    write_kv_f64("max_shift_pt", s.max_shift_pt, false, out, fuel)?;
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_raster_metrics(
    r: &PageRasterMetrics,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_u64("dpi", u64::from(r.dpi), true, out, fuel)?;
    write_kv_u64("total_pixels", r.total_pixels, false, out, fuel)?;
    write_kv_u64("different_pixels", r.different_pixels, false, out, fuel)?;
    write_kv_u64(
        "max_channel_delta",
        u64::from(r.max_channel_delta),
        false,
        out,
        fuel,
    )?;
    if let Some(de) = r.max_delta_e00 {
        write_kv_f64("max_delta_e00", de, false, out, fuel)?;
    }
    if let Some(pm) = r.plate_mismatches {
        write_kv_u64("plate_mismatches", pm, false, out, fuel)?;
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_redraw_metrics(
    m: &RedrawMetrics,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_u64("total_input_atoms", m.total_input_atoms, true, out, fuel)?;
    write_kv_u64(
        "total_reference_atoms",
        m.total_reference_atoms,
        false,
        out,
        fuel,
    )?;
    write_kv_u64("same_atoms", m.same_atoms, false, out, fuel)?;
    write_kv_u64("moved_atoms", m.moved_atoms, false, out, fuel)?;
    write_kv_u64("input_only_atoms", m.input_only_atoms, false, out, fuel)?;
    write_kv_u64(
        "reference_only_atoms",
        m.reference_only_atoms,
        false,
        out,
        fuel,
    )?;
    write_kv_f64("max_shift_pt", m.max_shift_pt, false, out, fuel)?;
    write_kv_f64("matched_atom_share", m.matched_atom_share, false, out, fuel)?;
    if let Some(rs) = &m.raster_summary {
        write_key("raster_summary", false, out, fuel)?;
        write_raster_metrics(rs, out, fuel)?;
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_semantic_scores(
    s: &SemanticScores,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    out.push(b'{', fuel)?;
    write_kv_u64(
        "explained_input_atoms",
        s.explained_input_atoms,
        true,
        out,
        fuel,
    )?;
    write_kv_u64(
        "residual_input_atoms",
        s.residual_input_atoms,
        false,
        out,
        fuel,
    )?;
    write_kv_u64(
        "explained_reference_atoms",
        s.explained_reference_atoms,
        false,
        out,
        fuel,
    )?;
    write_kv_u64(
        "residual_reference_atoms",
        s.residual_reference_atoms,
        false,
        out,
        fuel,
    )?;
    write_kv_f64(
        "explained_share_input",
        s.explained_share_input,
        false,
        out,
        fuel,
    )?;
    write_kv_f64(
        "explained_share_reference",
        s.explained_share_reference,
        false,
        out,
        fuel,
    )?;
    if let Some(dr) = &s.data_role {
        write_kv_u64(
            "data_role_explained_atoms",
            dr.explained_atoms,
            false,
            out,
            fuel,
        )?;
        write_kv_u64("data_role_total_atoms", dr.total_atoms, false, out, fuel)?;
    }
    out.push(b'}', fuel)?;
    Ok(())
}

pub(super) fn write_key(
    key: &str,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    if !first {
        out.push(b',', fuel)?;
    }
    write_json_str(key, out, fuel)?;
    out.push(b':', fuel)?;
    Ok(())
}

pub(super) fn write_kv_str(
    key: &str,
    val: &str,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_json_str(val, out, fuel)
}

pub(super) fn write_kv_u64(
    key: &str,
    val: u64,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_u64(val, out, fuel)
}

pub(super) fn write_kv_f64(
    key: &str,
    val: f64,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_f64(val, key, out, fuel)
}

pub(super) fn write_u64(val: u64, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    let s = val.to_string();
    out.extend_from_slice(s.as_bytes(), fuel)?;
    Ok(())
}

pub(super) fn write_f64(val: f64, path: &str, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    if !val.is_finite() {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "cannot serialize non-finite float".to_string(),
        });
    }
    crate::exact_dec::with_wire_f64(val, |s| out.extend_from_slice(s.as_bytes(), fuel))?;
    Ok(())
}

pub(super) fn write_f64_array(vals: &[f64], out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    out.push(b'[', fuel)?;
    for (idx, &v) in vals.iter().enumerate() {
        if idx > 0 {
            out.push(b',', fuel)?;
        }
        write_f64(v, "array", out, fuel)?;
    }
    out.push(b']', fuel)?;
    Ok(())
}

pub(super) fn write_json_str(s: &str, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    fuel.step(s.len().max(1))?;
    out.push(b'"', fuel)?;
    for b in s.bytes() {
        let esc: &[u8] = match b {
            b'"' => br#"\""#,
            b'\\' => br"\\",
            8 => br"\b",
            12 => br"\f",
            10 => br"\n",
            13 => br"\r",
            9 => br"\t",
            0..=31 => &[
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[(b >> 4) as usize],
                HEX[(b & 15) as usize],
            ],
            _ => &[b],
        };
        out.extend_from_slice(esc, fuel)?;
    }
    out.push(b'"', fuel)?;
    Ok(())
}
