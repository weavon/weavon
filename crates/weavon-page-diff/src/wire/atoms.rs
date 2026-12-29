use super::*;
pub(super) fn parse_atom_list(
    ordinals: &Ordinals,
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<(Vec<PageAtom>, Vec<AtomExactDec>)> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected array of atoms".to_string(),
        });
    };
    let mut atoms: BoundedVec<PageAtom> = BoundedVec::new();
    atoms.try_reserve_exact(len, fuel)?;
    let mut raw_decs: BoundedVec<AtomExactDec> = BoundedVec::new();
    raw_decs.try_reserve_exact(len, fuel)?;

    for i in 0..len {
        fuel.step(1)?;
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: format!("{path}[{i}]"),
            detail: "missing atom element".to_string(),
        })?;
        let ap = format!("{path}[{i}]");
        let kind_str = require_str(el, "kind", &format!("{ap}.kind"))?;
        let (atom, raw_dec) = match kind_str {
            "glyph_run" => parse_glyph(ordinals, el, &ap, fuel)?,

            "vector_path" => parse_path(ordinals, el, &ap, fuel)?,

            "raster_image" => parse_image(ordinals, el, &ap, fuel)?,

            "clip" => {
                check_object_keys(
                    el,
                    &ap,
                    &[
                        "atom_id",
                        "kind",
                        "paint_order",
                        "bbox_pt",
                        "clip_id",
                        "transform",
                        "clip_rule",
                        "path_digest_sha256",
                    ],
                    fuel,
                )?;
                let c = parse_atom_common(el, &ap)?;
                let rule_str = require_str(el, "clip_rule", &format!("{ap}.clip_rule"))?;
                let clip_rule =
                    ClipRule::from_wire(rule_str).ok_or_else(|| Error::SchemaViolation {
                        path: format!("{ap}.clip_rule"),
                        detail: format!("unknown clip_rule '{}'", escape_control_chars(rule_str)),
                    })?;
                let path_digest_sha256 = Sha256Hex::parse(require_str(
                    el,
                    "path_digest_sha256",
                    &format!("{ap}.path_digest_sha256"),
                )?)?;
                (
                    PageAtom::Clip {
                        atom_id: c.atom_id,
                        paint_order: c.paint_order,
                        bbox_pt: c.bbox_pt,
                        clip_id: c.clip_id,
                        transform: c.transform,
                        clip_rule,
                        path_digest_sha256,
                    },
                    AtomExactDec {
                        bbox: c.bbox_dec,
                        linear: c.linear_dec,
                        origin: None,
                        font_size: None,
                        advance: None,
                        stroke_width: None,
                        effective_dpi: None,
                    },
                )
            }
            other => {
                return Err(Error::SchemaViolation {
                    path: format!("{ap}.kind"),
                    detail: format!("unknown atom kind '{}'", escape_control_chars(other)),
                });
            }
        };
        atoms.push(atom, fuel)?;
        raw_decs.push(raw_dec, fuel)?;
    }
    Ok((atoms.into_vec(), raw_decs.into_vec()))
}
pub(super) fn parse_glyph(
    ordinals: &Ordinals,
    el: JsonRef<'_>,
    ap: &str,
    fuel: &mut Fuel,
) -> Result<(PageAtom, AtomExactDec)> {
    check_object_keys(
        el,
        ap,
        &[
            "atom_id",
            "kind",
            "paint_order",
            "bbox_pt",
            "clip_id",
            "transform",
            "text",
            "font_id",
            "font_size_pt",
            "origin_pt",
            "advance_pt",
            "outline_digest_sha256",
            "glyph_count",
        ],
        fuel,
    )?;
    let c = parse_atom_common(el, ap)?;
    let text = require_str(el, "text", &format!("{ap}.text"))?;
    if text.is_empty() {
        return Err(Error::SchemaViolation {
            path: format!("{ap}.text"),
            detail: "text must be non-empty".to_string(),
        });
    }
    let font_id =
        SingleLineIdentifier::parse(require_str(el, "font_id", &format!("{ap}.font_id"))?)?;
    let (font_size_pt, fs_dec) = parse_positive(
        require_field(el, "font_size_pt", &format!("{ap}.font_size_pt"))?,
        &format!("{ap}.font_size_pt"),
    )?;
    let (origin_pt, origin_dec) = parse_point2d_dec(
        require_field(el, "origin_pt", &format!("{ap}.origin_pt"))?,
        &format!("{ap}.origin_pt"),
    )?;
    let (advance_pt, adv_dec) = parse_nonnegative(
        require_field(el, "advance_pt", &format!("{ap}.advance_pt"))?,
        &format!("{ap}.advance_pt"),
    )?;
    let outline_digest_sha256 = Sha256Hex::parse(require_str(
        el,
        "outline_digest_sha256",
        &format!("{ap}.outline_digest_sha256"),
    )?)?;
    let glyph_count = ordinals.parse(
        require_field(el, "glyph_count", &format!("{ap}.glyph_count"))?,
        &format!("{ap}.glyph_count"),
    )?;
    if glyph_count == 0 {
        return Err(Error::InvalidNumber {
            path: format!("{ap}.glyph_count"),
            detail: "glyph_count must be >= 1".to_string(),
        });
    }
    Ok((
        PageAtom::GlyphRun {
            atom_id: c.atom_id,
            paint_order: c.paint_order,
            bbox_pt: c.bbox_pt,
            clip_id: c.clip_id,
            transform: c.transform,
            text: text.to_string(),
            font_id,
            font_size_pt,
            origin_pt,
            advance_pt,
            outline_digest_sha256,
            glyph_count,
        },
        AtomExactDec {
            bbox: c.bbox_dec,
            linear: c.linear_dec,
            origin: Some(origin_dec),
            font_size: Some(fs_dec),
            advance: Some(adv_dec),
            stroke_width: None,
            effective_dpi: None,
        },
    ))
}
pub(super) fn parse_path(
    ordinals: &Ordinals,
    el: JsonRef<'_>,
    ap: &str,
    fuel: &mut Fuel,
) -> Result<(PageAtom, AtomExactDec)> {
    check_object_keys(
        el,
        ap,
        &[
            "atom_id",
            "kind",
            "paint_order",
            "bbox_pt",
            "clip_id",
            "transform",
            "paint_op",
            "segment_count",
            "stroke_width_pt",
            "path_digest_sha256",
            "color_space",
        ],
        fuel,
    )?;
    let c = parse_atom_common(el, ap)?;
    let op_str = require_str(el, "paint_op", &format!("{ap}.paint_op"))?;
    let (sw_val, sw_dec) = match el.get("stroke_width_pt") {
        Some(n) => {
            let (v, d) = parse_nonnegative(n, &format!("{ap}.stroke_width_pt"))?;
            (Some(v), Some(d))
        }
        None => (None, None),
    };
    let paint_op = PathPaintOp::from_wire(op_str, sw_val, ap)?;
    let segment_count = ordinals.parse(
        require_field(el, "segment_count", &format!("{ap}.segment_count"))?,
        &format!("{ap}.segment_count"),
    )?;
    if segment_count == 0 {
        return Err(Error::InvalidNumber {
            path: format!("{ap}.segment_count"),
            detail: "segment_count must be >= 1".to_string(),
        });
    }
    let path_digest_sha256 = Sha256Hex::parse(require_str(
        el,
        "path_digest_sha256",
        &format!("{ap}.path_digest_sha256"),
    )?)?;
    let cs_str = require_str(el, "color_space", &format!("{ap}.color_space"))?;
    let color_space =
        VectorColorSpace::from_wire(cs_str).ok_or_else(|| Error::SchemaViolation {
            path: format!("{ap}.color_space"),
            detail: format!(
                "unknown vector color_space '{}'",
                escape_control_chars(cs_str)
            ),
        })?;
    Ok((
        PageAtom::VectorPath {
            atom_id: c.atom_id,
            paint_order: c.paint_order,
            bbox_pt: c.bbox_pt,
            clip_id: c.clip_id,
            transform: c.transform,
            paint_op,
            segment_count,
            path_digest_sha256,
            color_space,
        },
        AtomExactDec {
            bbox: c.bbox_dec,
            linear: c.linear_dec,
            origin: None,
            font_size: None,
            advance: None,
            stroke_width: sw_dec,
            effective_dpi: None,
        },
    ))
}
pub(super) fn parse_image(
    ordinals: &Ordinals,
    el: JsonRef<'_>,
    ap: &str,
    fuel: &mut Fuel,
) -> Result<(PageAtom, AtomExactDec)> {
    check_object_keys(
        el,
        ap,
        &[
            "atom_id",
            "kind",
            "paint_order",
            "bbox_pt",
            "clip_id",
            "transform",
            "pixel_width",
            "pixel_height",
            "pixel_digest_sha256",
            "color_space",
            "effective_dpi",
        ],
        fuel,
    )?;
    let c = parse_atom_common(el, ap)?;
    let pixel_width = ordinals.parse(
        require_field(el, "pixel_width", &format!("{ap}.pixel_width"))?,
        &format!("{ap}.pixel_width"),
    )?;
    if pixel_width == 0 {
        return Err(Error::InvalidNumber {
            path: format!("{ap}.pixel_width"),
            detail: "pixel_width must be >= 1".to_string(),
        });
    }
    let pixel_height = ordinals.parse(
        require_field(el, "pixel_height", &format!("{ap}.pixel_height"))?,
        &format!("{ap}.pixel_height"),
    )?;
    if pixel_height == 0 {
        return Err(Error::InvalidNumber {
            path: format!("{ap}.pixel_height"),
            detail: "pixel_height must be >= 1".to_string(),
        });
    }
    let pixel_digest_sha256 = Sha256Hex::parse(require_str(
        el,
        "pixel_digest_sha256",
        &format!("{ap}.pixel_digest_sha256"),
    )?)?;
    let cs_str = require_str(el, "color_space", &format!("{ap}.color_space"))?;
    let color_space =
        RasterColorSpace::from_wire(cs_str).ok_or_else(|| Error::SchemaViolation {
            path: format!("{ap}.color_space"),
            detail: format!(
                "unknown raster color_space '{}'",
                escape_control_chars(cs_str)
            ),
        })?;
    let (effective_dpi, dpi_dec) = parse_positive(
        require_field(el, "effective_dpi", &format!("{ap}.effective_dpi"))?,
        &format!("{ap}.effective_dpi"),
    )?;
    Ok((
        PageAtom::RasterImage {
            atom_id: c.atom_id,
            paint_order: c.paint_order,
            bbox_pt: c.bbox_pt,
            clip_id: c.clip_id,
            transform: c.transform,
            pixel_width,
            pixel_height,
            pixel_digest_sha256,
            color_space,
            effective_dpi,
        },
        AtomExactDec {
            bbox: c.bbox_dec,
            linear: c.linear_dec,
            origin: None,
            font_size: None,
            advance: None,
            stroke_width: None,
            effective_dpi: Some(dpi_dec),
        },
    ))
}

pub(super) struct ParsedAtomCommon {
    pub(super) atom_id: AtomId,
    pub(super) paint_order: u64,
    pub(super) bbox_pt: Bbox,
    pub(super) bbox_dec: [ExactDec; 4],
    pub(super) clip_id: Option<AtomId>,
    pub(super) transform: Option<Matrix2D>,
    pub(super) linear_dec: [ExactDec; 4],
}

pub(super) fn parse_atom_common(el: JsonRef<'_>, ap: &str) -> Result<ParsedAtomCommon> {
    let atom_id = AtomId::parse(require_str(el, "atom_id", &format!("{ap}.atom_id"))?)?;
    let paint_order = parse_u64(
        require_field(el, "paint_order", &format!("{ap}.paint_order"))?,
        &format!("{ap}.paint_order"),
    )?;
    let (bbox_pt, bbox_dec) = parse_bbox_dec(
        require_field(el, "bbox_pt", &format!("{ap}.bbox_pt"))?,
        &format!("{ap}.bbox_pt"),
    )?;
    let clip_id = match el.get("clip_id") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{ap}.clip_id"),
                    detail: "expected string".to_string(),
                });
            };
            Some(AtomId::parse(s)?)
        }
        None => None,
    };
    let (transform, linear_dec) = match el.get("transform") {
        Some(n) => {
            let (m, d) = parse_matrix2d_dec(n, &format!("{ap}.transform"))?;
            let [a, b, c, dd, _, _] = d;
            (Some(m), [a, b, c, dd])
        }
        None => (
            None,
            [
                ExactDec::from_pow10(0),
                ExactDec::zero(),
                ExactDec::zero(),
                ExactDec::from_pow10(0),
            ],
        ),
    };
    Ok(ParsedAtomCommon {
        atom_id,
        paint_order,
        bbox_pt,
        bbox_dec,
        clip_id,
        transform,
        linear_dec,
    })
}
