use super::*;

fn scan_fast_tbl_pr(
    scan: FastScan<'_>,
    mut p: usize,
    budget: &mut FastBudget,
) -> Result<Option<(bool, usize)>, XmlError> {
    let bytes = scan.bytes();
    let source = scan.source;
    let len = bytes.len();
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 5); // `<w:tblPr>`
    budget.check()?;
    let mut tbl_look_first_row = false;
    let mut seen_tbl_look = false;
    let mut attr_names: [(usize, usize); 12] = [(0, 0); 12];

    while p < len {
        if eq8(bytes, p, b"</w:tblP") && bytes.get(p + 8..p + 10) == Some(b"r>") {
            return Ok(Some((tbl_look_first_row, p + 10)));
        }
        if bytes.get(p..p + 3) != Some(b"<w:") {
            return Ok(None);
        }
        let ns = p + 3;
        let mut np = ns;
        while np < len && bytes[np].is_ascii_alphanumeric() {
            np += 1;
        }
        let tag_local = &bytes[ns..np];
        if tag_local.is_empty() {
            return Ok(None);
        }
        let is_tbl_look = tag_local == b"tblLook";
        if !is_tbl_look
            && !matches!(
                tag_local,
                b"tblStyle" | b"tblW" | b"tblInd" | b"tblLayout" | b"jc"
            )
        {
            return Ok(None);
        }
        budget.add(1, ELEMENT_OVERHEAD_BYTES + tag_local.len());
        p = np;

        let mut attr_count = 0usize;
        let mut first_row_attr: Option<&str> = None;
        let mut val_attr: Option<&str> = None;
        loop {
            if bytes.get(p..p + 2) == Some(b"/>") {
                p += 2;
                break;
            }
            if bytes.get(p..p + 3) == Some(b" />") {
                p += 3;
                break;
            }
            if bytes.get(p) != Some(&b' ') {
                return Ok(None);
            }
            p += 1;
            if bytes.get(p..p + 2) != Some(b"w:") {
                return Ok(None);
            }
            let as_ = p + 2;
            let mut ap = as_;
            while ap < len && bytes[ap].is_ascii_alphanumeric() {
                ap += 1;
            }
            if ap == as_ || bytes.get(ap..ap + 2) != Some(b"=\"") {
                return Ok(None);
            }
            let a_local = &bytes[as_..ap];
            // Reject duplicate attributes on the same element.
            if attr_count >= attr_names.len() {
                return Ok(None);
            }
            for &(prev_s, prev_e) in &attr_names[..attr_count] {
                if &bytes[prev_s..prev_e] == a_local {
                    return Ok(None);
                }
            }
            attr_names[attr_count] = (as_, ap);
            attr_count += 1;
            let vs = ap + 2;
            let Some((vl, next)) = scan_quoted_plain(bytes, vs, scan.max_attr_bytes) else {
                return Ok(None);
            };
            budget.add(1, (ap - as_ + 2) + vl);
            if is_tbl_look && !seen_tbl_look {
                if a_local == b"firstRow" {
                    first_row_attr = Some(&source[vs..vs + vl]);
                } else if a_local == b"val" {
                    val_attr = Some(&source[vs..vs + vl]);
                }
            }
            p = next;
        }
        budget.check()?;
        if is_tbl_look && !seen_tbl_look {
            seen_tbl_look = true;
            // Only the general path knows the mode, which decides the other
            // on values.
            if first_row_attr.is_some_and(|value| value != "1" && value != "0") {
                return Ok(None);
            }
            tbl_look_first_row = look_first_row(first_row_attr, val_attr, false);
        }
    }
    Ok(None)
}

/// Whether a `w:tblLook` with these `w:firstRow` and `w:val` attributes makes
/// the first row a header row. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> takes only `1` as on; native mode
/// also takes the other on values of the OOXML schema.
pub(crate) fn look_first_row(first_row: Option<&str>, val: Option<&str>, native: bool) -> bool {
    if let Some(value) = first_row {
        value == "1" || (native && (value == "true" || value == "on"))
    } else if let Some(hex) = val {
        u32::from_str_radix(hex, 16).is_ok_and(|bits| bits & 0x0020 != 0)
    } else {
        false
    }
}

/// Scans a simple direct `<w:tbl>...</w:tbl>` into reusable scratch slices without
/// materializing Arena nodes. Returns `Ok(None)` on any uncommon construct so the caller
/// falls back cleanly to the general DOM path, or `Err(XmlError::DomBudget)` immediately
/// as soon as incremental XML node or byte limits are exceeded.
pub(super) fn scan_fast_table(
    scan: FastScan<'_>,
    tag_start: usize,
    mut budget: FastBudget,
    out: &mut FastBuffers,
) -> Result<Option<FastTable>, XmlError> {
    out.clear();
    let bytes = scan.bytes();
    let len = bytes.len();
    let mut p = tag_start + 7; // after `<w:tbl>`
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 3); // `<w:tbl>`
    budget.check()?;
    let mut tbl_look_first_row = false;
    let mut grid_widths_valid = true;

    // Optional `<w:tblPr>...</w:tblPr>`
    if eq8(bytes, p, b"<w:tblPr") && bytes.get(p + 8) == Some(&b'>') {
        let Some((first_row, next)) = scan_fast_tbl_pr(scan, p + 9, &mut budget)? else {
            return Ok(None);
        };
        tbl_look_first_row = first_row;
        p = next;
    }

    // Optional `<w:tblGrid>...</w:tblGrid>`
    if eq8(bytes, p, b"<w:tblGr") && bytes.get(p + 8..p + 11) == Some(b"id>") {
        let Some((valid, next)) = scan_fast_grid(scan, p + 11, &mut budget, &mut out.grid_widths)?
        else {
            return Ok(None);
        };
        grid_widths_valid = valid;
        p = next;
    }

    // Scan `<w:tr>...</w:tr>` rows up to `</w:tbl>`
    while p < len {
        if eq8(bytes, p, b"</w:tbl>") {
            return Ok(Some(FastTable {
                raw_end: p + 8,
                tbl_look_first_row,
                grid_widths_valid,
                add_nodes: budget.nodes,
                add_bytes: budget.bytes,
            }));
        }
        if !eq6(bytes, p, b"<w:tr>") {
            return Ok(None);
        }
        p += 6;
        budget.add(1, ELEMENT_OVERHEAD_BYTES + 2);
        budget.check()?;

        let mut is_header = false;
        if eq8(bytes, p, b"<w:trPr>") {
            let Some((header, next)) = scan_fast_row_props(scan, p + 8, &mut budget) else {
                return Ok(None);
            };
            is_header = header;
            p = next;
            budget.check()?;
        }

        let cell_start = out.cells.len() as u32;
        while p < len {
            if eq7(bytes, p, b"</w:tr>") {
                p += 7;
                break;
            }
            if !eq6(bytes, p, b"<w:tc>") {
                return Ok(None);
            }
            let Some(next) = scan_fast_cell(scan, p + 6, &mut budget, out)? else {
                return Ok(None);
            };
            p = next;
        }
        let cell_end = out.cells.len() as u32;
        out.rows.push(FastTableRow {
            is_header,
            cell_start,
            cell_end,
        });
    }
    Ok(None)
}

fn scan_fast_grid(
    scan: FastScan<'_>,
    mut p: usize,
    budget: &mut FastBudget,
    grid_widths: &mut Vec<f64>,
) -> Result<Option<(bool, usize)>, XmlError> {
    let bytes = scan.bytes();
    let len = bytes.len();
    let mut grid_widths_valid = true;
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 7);
    budget.check()?;
    while p < len {
        if eq12(bytes, p, b"</w:tblGrid>") {
            p += 12;
            break;
        }
        let Some((vs, vl, next)) =
            scan_w_val_tag(bytes, p, b"<w:gridCol w:w=\"", scan.max_attr_bytes)
        else {
            return Ok(None);
        };
        budget.add(2, ELEMENT_OVERHEAD_BYTES + 7 + 3 + vl);
        budget.check()?;
        let raw = scan.source[vs..vs + vl].trim();
        let digits = raw.strip_prefix('-').unwrap_or(raw);
        let parsed = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            raw.parse::<f64>().ok()
        } else {
            None
        };
        grid_widths_valid &= parsed.is_some();
        grid_widths.push(parsed.unwrap_or(0.0));
        p = next;
    }
    Ok(Some((grid_widths_valid, p)))
}

fn scan_fast_row_props(
    scan: FastScan<'_>,
    mut p: usize,
    budget: &mut FastBudget,
) -> Option<(bool, usize)> {
    let bytes = scan.bytes();
    let mut is_header = false;
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 4);
    if let Some(next) = scan_empty_tag(bytes, p, b"<w:tblHeader") {
        is_header = true;
        budget.add(1, ELEMENT_OVERHEAD_BYTES + 9);
        p = next;
    } else if let Some((vs, vl, next)) =
        scan_w_val_tag(bytes, p, b"<w:tblHeader w:val=\"", scan.max_attr_bytes)
    {
        let v = &scan.source[vs..vs + vl];
        is_header = !(v == "0"
            || v.eq_ignore_ascii_case("false")
            || v.eq_ignore_ascii_case("off")
            || v.eq_ignore_ascii_case("none"));
        budget.add(2, ELEMENT_OVERHEAD_BYTES + 9 + 5 + vl);
        p = next;
    }
    (eq8(bytes, p, b"</w:trPr") && bytes.get(p + 8) == Some(&b'>')).then_some((is_header, p + 9))
}

fn scan_fast_cell(
    scan: FastScan<'_>,
    mut p: usize,
    budget: &mut FastBudget,
    out: &mut FastBuffers,
) -> Result<Option<usize>, XmlError> {
    let bytes = scan.bytes();
    let max_attr_bytes = scan.max_attr_bytes;
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 2);

    // Optional empty `<w:tcPr />` or `<w:tcPr/>` or `<w:tcPr></w:tcPr>`
    if let Some(next) = scan_empty_tag(bytes, p, b"<w:tcPr") {
        budget.add(1, ELEMENT_OVERHEAD_BYTES + 4);
        p = next;
    } else if eq8(bytes, p, b"<w:tcPr>")
        && eq8(bytes, p + 8, b"</w:tcPr")
        && bytes.get(p + 16) == Some(&b'>')
    {
        budget.add(1, ELEMENT_OVERHEAD_BYTES + 4);
        p += 17;
    }

    // Single `<w:p>...</w:p>` inside `<w:tc>`
    if !eq5(bytes, p, b"<w:p>") {
        return Ok(None);
    }
    p += 5;
    budget.add(1, ELEMENT_OVERHEAD_BYTES + 1);

    let mut style_start = 0u32;
    let mut style_len = 0u32;
    let mut align = weavon_ast::Alignment::AlignDefault;

    if eq7(bytes, p, b"<w:pPr>") {
        p += 7;
        budget.add(1, ELEMENT_OVERHEAD_BYTES + 3);
        if let Some((vs, vl, next)) =
            scan_w_val_tag(bytes, p, b"<w:pStyle w:val=\"", max_attr_bytes)
        {
            style_start = vs as u32;
            style_len = vl as u32;
            budget.add(2, ELEMENT_OVERHEAD_BYTES + 6 + 5 + vl);
            p = next;
        }
        if let Some((vs, vl, next)) = scan_w_val_tag(bytes, p, b"<w:jc w:val=\"", max_attr_bytes) {
            align = match &bytes[vs..vs + vl] {
                b"left" | b"both" => weavon_ast::Alignment::AlignLeft,
                b"center" => weavon_ast::Alignment::AlignCenter,
                b"right" => weavon_ast::Alignment::AlignRight,
                _ => weavon_ast::Alignment::AlignDefault,
            };
            budget.add(2, ELEMENT_OVERHEAD_BYTES + 2 + 5 + vl);
            p = next;
        }
        if !eq8(bytes, p, b"</w:pPr>") {
            return Ok(None);
        }
        p += 8;
    }
    budget.check()?;

    let run_start = out.runs.len() as u32;
    let Some(after_p) = scan_fast_para_runs(scan, p, budget, out)? else {
        return Ok(None);
    };
    let run_end = out.runs.len() as u32;
    p = after_p;

    if !eq7(bytes, p, b"</w:tc>") {
        return Ok(None);
    }
    out.cells.push(FastTableCell {
        align,
        style_start,
        style_len,
        run_start,
        run_end,
    });
    Ok(Some(p + 7))
}
