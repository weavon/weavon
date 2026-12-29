use super::*;
pub(super) enum PathSeg<'a> {
    Root,
    Key(&'a str),
    Index(usize),
}

pub(super) struct ScanFrame<'a> {
    pub(super) node: JsonRef<'a>,
    pub(super) next_child: usize,
    pub(super) seg: PathSeg<'a>,
}

pub(super) fn format_scan_path(stack: &[ScanFrame<'_>], leaf: Option<PathSeg<'_>>) -> String {
    let mut path = String::new();
    for frame in stack {
        append_path_seg(&mut path, &frame.seg);
    }
    if let Some(seg) = leaf {
        append_path_seg(&mut path, &seg);
    }
    path
}

pub(super) fn append_path_seg(out: &mut String, seg: &PathSeg<'_>) {
    match seg {
        PathSeg::Root => out.push('$'),
        PathSeg::Key(k) => {
            out.push('.');
            out.push_str(&escape_control_chars(k));
        }
        PathSeg::Index(i) => {
            let _ = write!(out, "[{i}]");
        }
    }
}

pub(super) fn scan_forbidden_and_non_finite(
    root: JsonRef<'_>,
    mut ordinals: Option<&mut Ordinals>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut stack: BoundedVec<ScanFrame<'_>> = BoundedVec::new();
    stack.push(
        ScanFrame {
            node: root,
            next_child: 0,
            seg: PathSeg::Root,
        },
        fuel,
    )?;
    while let Some(top) = stack.last_mut() {
        let node = top.node;
        let child_idx = top.next_child;
        match node.kind() {
            JsonKind::Object(len) => {
                if child_idx >= len {
                    stack.pop();
                    continue;
                }
                top.next_child = child_idx + 1;
                fuel.step(1)?;
                if let Some((key, val)) = node.field(child_idx) {
                    if FORBIDDEN_KEYS.contains(&key) {
                        return Err(Error::ForbiddenKey {
                            path: format_scan_path(&stack, Some(PathSeg::Key(key))),
                            key: escape_control_chars(key),
                        });
                    }
                    match val.kind() {
                        JsonKind::Object(_) | JsonKind::Array(_) => {
                            stack.push(
                                ScanFrame {
                                    node: val,
                                    next_child: 0,
                                    seg: PathSeg::Key(key),
                                },
                                fuel,
                            )?;
                        }
                        JsonKind::Number(raw) => {
                            validate_json_number_finite(
                                ordinals.as_deref_mut(),
                                fuel,
                                raw,
                                &stack,
                                Some(PathSeg::Key(key)),
                            )?;
                        }
                        JsonKind::Null | JsonKind::Bool(_) | JsonKind::String(_) => {}
                    }
                }
            }
            JsonKind::Array(len) => {
                if child_idx >= len {
                    stack.pop();
                    continue;
                }
                top.next_child = child_idx + 1;
                fuel.step(1)?;
                if let Some(el) = node.element(child_idx) {
                    match el.kind() {
                        JsonKind::Object(_) | JsonKind::Array(_) => {
                            stack.push(
                                ScanFrame {
                                    node: el,
                                    next_child: 0,
                                    seg: PathSeg::Index(child_idx),
                                },
                                fuel,
                            )?;
                        }
                        JsonKind::Number(raw) => {
                            validate_json_number_finite(
                                ordinals.as_deref_mut(),
                                fuel,
                                raw,
                                &stack,
                                Some(PathSeg::Index(child_idx)),
                            )?;
                        }
                        JsonKind::Null | JsonKind::Bool(_) | JsonKind::String(_) => {}
                    }
                }
            }
            JsonKind::Number(raw) => {
                fuel.step(1)?;
                validate_json_number_finite(ordinals.as_deref_mut(), fuel, raw, &stack, None)?;
                stack.pop();
            }
            JsonKind::Null | JsonKind::Bool(_) | JsonKind::String(_) => {
                fuel.step(1)?;
                stack.pop();
            }
        }
    }
    Ok(())
}

pub(super) fn validate_json_number_finite(
    ordinals: Option<&mut Ordinals>,
    fuel: &mut Fuel,
    raw: &str,
    stack: &[ScanFrame<'_>],
    leaf: Option<PathSeg<'_>>,
) -> Result<()> {
    if raw.len() > crate::exact_dec::MAX_NUMBER_CHARS {
        return Err(Error::InvalidNumber {
            path: format_scan_path(stack, leaf),
            detail: "number exceeds 4300 characters".into(),
        });
    }
    fuel.step(raw.len())?;
    let parsed = raw.parse::<f64>().map_err(|_| Error::InvalidNumber {
        path: format_scan_path(stack, leaf.as_ref().map(clone_seg)),
        detail: format!("unparseable number '{}'", escape_control_chars(raw)),
    })?;
    if !parsed.is_finite()
        || (parsed.abs() == f64::MAX
            && ExactDec::parse_json_token(raw, "number")?
                .abs()
                .cmp_exact(&ExactDec::from_wire_f64(f64::MAX))
                == Ordering::Greater)
    {
        return Err(Error::InvalidNumber {
            path: format_scan_path(stack, leaf),
            detail: format!(
                "non-finite float '{}' is forbidden",
                escape_control_chars(raw)
            ),
        });
    }
    if let Some(ordinals) = ordinals
        && parsed >= Ordinals::START as f64
    {
        let dec = ExactDec::parse_json_token(raw, "number")?;
        if dec.is_integer() && dec.cmp_exact(&ExactDec::from_u64(Ordinals::START)) != Ordering::Less
        {
            fuel.reserve(raw.len())?;
            ordinals.0.push(dec, fuel)?;
        }
    }
    Ok(())
}

pub(super) fn clone_seg<'a>(seg: &PathSeg<'a>) -> PathSeg<'a> {
    match seg {
        PathSeg::Root => PathSeg::Root,
        PathSeg::Key(k) => PathSeg::Key(k),
        PathSeg::Index(i) => PathSeg::Index(*i),
    }
}

pub(super) fn check_object_keys(
    node: JsonRef<'_>,
    path: &str,
    allowed: &[&str],
    fuel: &mut Fuel,
) -> Result<()> {
    let JsonKind::Object(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected JSON object".to_string(),
        });
    };
    fuel.step(len.max(1))?;
    for i in 0..len {
        if let Some((key, _)) = node.field(i)
            && !allowed.contains(&key)
        {
            let clean_key = escape_control_chars(key);
            return Err(Error::SchemaViolation {
                path: format!("{path}.{clean_key}"),
                detail: format!("additional property '{clean_key}' is not allowed"),
            });
        }
    }
    Ok(())
}

pub(super) fn require_field<'a>(obj: JsonRef<'a>, key: &str, path: &str) -> Result<JsonRef<'a>> {
    obj.get(key).ok_or_else(|| Error::SchemaViolation {
        path: path.to_string(),
        detail: format!("missing required property '{key}'"),
    })
}

pub(super) fn require_str<'a>(obj: JsonRef<'a>, key: &str, path: &str) -> Result<&'a str> {
    let node = require_field(obj, key, path)?;
    match node.kind() {
        JsonKind::String(s) => Ok(s),
        _ => Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected string".to_string(),
        }),
    }
}

pub(super) fn parse_number_dec(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
    let JsonKind::Number(raw) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected number".to_string(),
        });
    };
    let val = raw.parse::<f64>().map_err(|_| Error::InvalidNumber {
        path: path.to_string(),
        detail: format!("invalid number '{}'", escape_control_chars(raw)),
    })?;
    if !val.is_finite() {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: format!(
                "non-finite float '{}' is forbidden",
                escape_control_chars(raw)
            ),
        });
    }
    let dec = ExactDec::parse_json_token(raw, path)?;
    Ok((normalize_zero(val), dec))
}

pub(super) fn parse_nonnegative(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
    let (v, d) = parse_number_dec(node, path)?;
    if d.cmp_exact(&ExactDec::zero()) == Ordering::Less {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "expected a non-negative number".into(),
        });
    }
    Ok((v, d))
}

pub(super) fn parse_positive(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
    let (v, d) = parse_nonnegative(node, path)?;
    if d.is_zero() {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "expected a positive number".into(),
        });
    }
    Ok((v.max(f64::from_bits(1)), d))
}

pub(super) fn parse_u64(node: JsonRef<'_>, path: &str) -> Result<u64> {
    let JsonKind::Number(raw) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected integer".to_string(),
        });
    };
    ExactDec::parse_exact_nonneg_u64(raw, path)
}

pub(super) fn parse_point2d_dec(node: JsonRef<'_>, path: &str) -> Result<(Point2D, [ExactDec; 2])> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected 2-element number array".to_string(),
        });
    };
    if len != 2 {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: format!("expected exactly 2 coordinates, got {len}"),
        });
    }
    let e0 = node.element(0).ok_or_else(|| Error::SchemaViolation {
        path: path.to_string(),
        detail: "missing element 0".to_string(),
    })?;
    let e1 = node.element(1).ok_or_else(|| Error::SchemaViolation {
        path: path.to_string(),
        detail: "missing element 1".to_string(),
    })?;
    let (x, xd) = parse_number_dec(e0, &format!("{path}[0]"))?;
    let (y, yd) = parse_number_dec(e1, &format!("{path}[1]"))?;
    Ok((Point2D::new(x, y)?, [xd, yd]))
}

pub(super) fn parse_bbox_dec(node: JsonRef<'_>, path: &str) -> Result<(Bbox, [ExactDec; 4])> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected 4-element bbox array".to_string(),
        });
    };
    if len != 4 {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: format!("bbox requires exactly 4 numbers, got {len}"),
        });
    }
    let mut vals = [0.0f64; 4];
    let mut decs = [
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
    ];
    for i in 0..4 {
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: path.to_string(),
            detail: format!("missing bbox element {i}"),
        })?;
        let (v, d) = parse_number_dec(el, &format!("{path}[{i}]"))?;
        vals[i] = v;
        decs[i] = d;
    }
    if decs[0].cmp_exact(&decs[2]) == Ordering::Greater
        || decs[1].cmp_exact(&decs[3]) == Ordering::Greater
    {
        return Err(Error::InvalidGeometry {
            path: path.to_string(),
            detail: format!(
                "requires x0 <= x1 and y0 <= y1, got [{}, {}, {}, {}]",
                vals[0], vals[1], vals[2], vals[3]
            ),
        });
    }
    Ok((Bbox::from_array(vals)?, decs))
}

pub(super) fn parse_matrix2d_dec(
    node: JsonRef<'_>,
    path: &str,
) -> Result<(Matrix2D, [ExactDec; 6])> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected 6-element transform array".to_string(),
        });
    };
    if len != 6 {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: format!("transform requires exactly 6 numbers, got {len}"),
        });
    }
    let mut vals = [0.0f64; 6];
    let mut decs = [
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
        ExactDec::zero(),
    ];
    for i in 0..6 {
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: path.to_string(),
            detail: format!("missing transform element {i}"),
        })?;
        let (v, d) = parse_number_dec(el, &format!("{path}[{i}]"))?;
        vals[i] = v;
        decs[i] = d;
    }
    Ok((Matrix2D::new(vals)?, decs))
}
