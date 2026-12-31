use core::cmp::Ordering;
use core::fmt::Write as _;
use weavon_base::json::{JsonKind, JsonRef, JsonValue};
use weavon_base::{BoundedBuf, BoundedVec, Fuel};

use crate::cover::{
    AssignedOwnerRef, validate_document_invariants, validate_owner_inventory, validate_page_cover,
};
use crate::diff::{charge_sort_steps, checked_add_u64, validate_atom_stream};
use crate::error::{Error, Result, escape_control_chars};
use crate::exact_dec::{AtomExactDec, ExactDec, PairedAtomCheck, verify_paired_atom_exact};
use crate::ids::{
    AtomId, Bbox, Matrix2D, OwnerId, Point2D, RuleId, Sha256Hex, SingleLineIdentifier, TolerancePt,
    normalize_zero,
};

use crate::model::{
    AtomCoverAssignment, AtomKind, ClipRule, CoordOrigin, DataRoleCounts, DiffProfile, DocumentPin,
    ExactCoverPartition, LedgerEntry, OwnerInventory, OwnerInventoryEntry, PageAtom, PageDiff,
    PageDiffDocument, PageRasterMetrics, PageSummary, PathPaintOp, RasterColorSpace, RedrawMetrics,
    ResidualReason, SCHEMA_NAME, SCHEMA_VERSION, SemanticRole, SemanticScores, VectorColorSpace,
};

const FORBIDDEN_KEYS: &[&str] = &[
    "verdict",
    "passed",
    "valid",
    "status",
    "combined_score",
    "overall_score",
];

/// Serialize a [`PageDiffDocument`] to deterministic RFC 6 JSON under `Fuel`.
///
/// Checks the ledger, shifts, cover assignments, inventory and aggregate
/// metrics against the page atoms before writing.
pub fn to_json(doc: &PageDiffDocument, fuel: &mut Fuel) -> Result<String> {
    validate_document_invariants(doc, fuel)?;
    let mut out = BoundedBuf::new();
    write_document(doc, &mut out, fuel)?;
    String::from_utf8(out.into_vec()).map_err(|_| Error::SchemaViolation {
        path: "$".to_string(),
        detail: "serialized JSON contained invalid UTF-8".to_string(),
    })
}

/// Parse an RFC 6 document and verify its fields and semantic constraints under `Fuel`.
///
/// The schema accepts integer forms such as `1.0` and `1e2`. The Rust model
/// requires counts to fit `u64`. Use [validate_json] for wire-only validation.
/// Strictly positive dimensions below binary64 range use the least positive
/// subnormal after decimal validation.
pub fn from_json_verified(input: &[u8], fuel: &mut Fuel) -> Result<PageDiffDocument> {
    let parsed = JsonValue::parse_bytes(input, fuel)?;
    scan_forbidden_and_non_finite(parsed.root(), None, fuel)?;
    parse_verified(parsed.root(), &Ordinals::default(), fuel)
}

/// Validate RFC 6 wire bytes without returning a typed document.
/// Page numbers and atom metadata counts can exceed `u64` on the wire.
pub fn validate_json(input: &[u8], fuel: &mut Fuel) -> Result<()> {
    let parsed = JsonValue::parse_bytes(input, fuel)?;
    let mut ordinals = Ordinals::default();
    scan_forbidden_and_non_finite(parsed.root(), Some(&mut ordinals), fuel)?;
    charge_sort_steps(ordinals.0.len(), fuel)?;
    ordinals.0.sort_unstable_by(ExactDec::cmp_exact);
    parse_verified(parsed.root(), &ordinals, fuel).map(drop)
}

#[derive(Default)]
struct Ordinals(BoundedVec<ExactDec>);

impl Ordinals {
    const START: u64 = 1 << 63;

    fn parse(&self, node: JsonRef<'_>, path: &str) -> Result<u64> {
        if !self.0.is_empty()
            && let JsonKind::Number(raw) = node.kind()
        {
            let d = ExactDec::parse_json_token(raw, path)?;
            if let Ok(i) = self.0.binary_search_by(|v| v.cmp_exact(&d)) {
                return Ok(Self::START + i as u64);
            }
        }
        parse_u64(node, path)
    }
}

fn parse_verified(
    root: JsonRef<'_>,
    ordinals: &Ordinals,
    fuel: &mut Fuel,
) -> Result<PageDiffDocument> {
    check_object_keys(
        root,
        "$",
        &[
            "schema",
            "schema_version",
            "profile",
            "input",
            "reference",
            "tolerance_pt",
            "coord_origin",
            "pages",
            "page_subset",
            "owner_inventory",
            "redraw_metrics",
            "semantic_scores",
        ],
        fuel,
    )?;

    let schema = require_str(root, "schema", "$.schema")?;
    if schema != SCHEMA_NAME {
        return Err(Error::SchemaViolation {
            path: "$.schema".to_string(),
            detail: format!(
                "expected '{SCHEMA_NAME}', got '{}'",
                escape_control_chars(schema)
            ),
        });
    }
    let schema_version = require_str(root, "schema_version", "$.schema_version")?;
    if schema_version != SCHEMA_VERSION {
        return Err(Error::SchemaViolation {
            path: "$.schema_version".to_string(),
            detail: format!(
                "expected '{SCHEMA_VERSION}', got '{}'",
                escape_control_chars(schema_version)
            ),
        });
    }

    let profile_str = require_str(root, "profile", "$.profile")?;
    let profile = DiffProfile::from_wire(profile_str).ok_or_else(|| Error::SchemaViolation {
        path: "$.profile".to_string(),
        detail: format!("unknown profile '{}'", escape_control_chars(profile_str)),
    })?;

    let input_pin = parse_document_pin(
        ordinals,
        require_field(root, "input", "$.input")?,
        "$.input",
        fuel,
    )?;
    let reference_pin = parse_document_pin(
        ordinals,
        require_field(root, "reference", "$.reference")?,
        "$.reference",
        fuel,
    )?;

    let (tol_f64, tol_dec) = parse_nonnegative(
        require_field(root, "tolerance_pt", "$.tolerance_pt")?,
        "$.tolerance_pt",
    )?;
    if tol_dec.cmp_exact(&ExactDec::from_wire_f64(TolerancePt::MAX_PT)) == Ordering::Greater {
        return Err(Error::InvalidNumber {
            path: "$.tolerance_pt".into(),
            detail: "tolerance exceeds 72 pt".into(),
        });
    }
    let tolerance_pt = TolerancePt::new(tol_f64)?;

    let coord_str = require_str(root, "coord_origin", "$.coord_origin")?;
    let coord_origin = CoordOrigin::from_wire(coord_str).ok_or_else(|| Error::SchemaViolation {
        path: "$.coord_origin".to_string(),
        detail: format!("unknown coord_origin '{}'", escape_control_chars(coord_str)),
    })?;

    let page_subset = match root.get("page_subset") {
        Some(node) => Some(parse_page_subset(ordinals, node, "$.page_subset", fuel)?),
        None => None,
    };

    let owner_inventory = match root.get("owner_inventory") {
        Some(node) => Some(parse_owner_inventory(node, "$.owner_inventory", fuel)?),
        None => None,
    };

    let pages_node = require_field(root, "pages", "$.pages")?;
    let JsonKind::Array(page_count_len) = pages_node.kind() else {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "expected array".to_string(),
        });
    };
    if page_count_len == 0 {
        return Err(Error::SchemaViolation {
            path: "$.pages".to_string(),
            detail: "pages must contain at least 1 item".to_string(),
        });
    }

    let max_pages = input_pin.page_count.max(reference_pin.page_count);
    let mut prev_page = 0u64;
    let mut page_numbers: BoundedVec<u64> = BoundedVec::new();
    page_numbers.try_reserve_exact(page_count_len, fuel)?;
    let mut pages: BoundedVec<PageDiff> = BoundedVec::new();
    pages.try_reserve_exact(page_count_len, fuel)?;

    let mut tot_in = 0u64;
    let mut tot_ref = 0u64;
    let mut tot_same = 0u64;
    let mut tot_moved = 0u64;
    let mut tot_in_only = 0u64;
    let mut tot_ref_only = 0u64;
    let mut global_max_shift = 0.0f64;

    let mut tot_exp_in = 0u64;
    let mut tot_res_in = 0u64;
    let mut tot_exp_ref = 0u64;
    let mut tot_res_ref = 0u64;
    let mut actual_data_explained = 0u64;
    let mut all_assigned_owners: BoundedVec<AssignedOwnerRef> = BoundedVec::new();
    let mut page_rasters: BoundedVec<PageRasterMetrics> = BoundedVec::new();

    for p_idx in 0..page_count_len {
        let Some(page_node) = pages_node.element(p_idx) else {
            return Err(Error::SchemaViolation {
                path: format!("$.pages[{p_idx}]"),
                detail: "missing page element".to_string(),
            });
        };
        let pp = format!("$.pages[{p_idx}]");
        let page_ctx = PageParseContext {
            ordinals,
            input_pin: &input_pin,
            reference_pin: &reference_pin,
            max_pages,
            prev_page,
            tolerance_pt,
            tol_dec: &tol_dec,
        };
        let parsed_page = parse_and_verify_page(page_node, &pp, &page_ctx, fuel)?;
        prev_page = parsed_page.page.page;
        page_numbers.push(parsed_page.page.page, fuel)?;

        tot_in = checked_add_u64(tot_in, parsed_page.page.summary.input_atom_count)?;
        tot_ref = checked_add_u64(tot_ref, parsed_page.page.summary.reference_atom_count)?;
        tot_same = checked_add_u64(tot_same, parsed_page.page.summary.same_count)?;
        tot_moved = checked_add_u64(tot_moved, parsed_page.page.summary.moved_count)?;
        tot_in_only = checked_add_u64(tot_in_only, parsed_page.page.summary.input_only_count)?;
        tot_ref_only =
            checked_add_u64(tot_ref_only, parsed_page.page.summary.reference_only_count)?;
        if parsed_page.page_max_shift > global_max_shift {
            global_max_shift = parsed_page.page_max_shift;
        }

        tot_exp_in = checked_add_u64(tot_exp_in, parsed_page.exp_in)?;
        tot_res_in = checked_add_u64(tot_res_in, parsed_page.res_in)?;
        tot_exp_ref = checked_add_u64(tot_exp_ref, parsed_page.exp_ref)?;
        tot_res_ref = checked_add_u64(tot_res_ref, parsed_page.res_ref)?;
        actual_data_explained = checked_add_u64(actual_data_explained, parsed_page.data_explained)?;
        for o in parsed_page.assigned_owners {
            all_assigned_owners.push(o, fuel)?;
        }
        if let Some(r) = parsed_page.page.raster {
            page_rasters.push(r, fuel)?;
        }
        pages.push(parsed_page.page, fuel)?;
    }

    if let Some(subset) = &page_subset {
        for (idx, &pno) in subset.iter().enumerate() {
            if pno > max_pages {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: format!("page {pno} exceeds max declared page_count {max_pages}"),
                });
            }
            if idx > 0 && pno <= subset[idx - 1] {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: "page_subset must be strictly ascending".to_string(),
                });
            }
        }
        if page_numbers.as_ref() != subset.as_slice() {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "page_subset requires pages {subset:?}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    } else {
        let complete = page_numbers.len() as u64 == max_pages
            && page_numbers
                .iter()
                .enumerate()
                .all(|(i, &p)| p == i as u64 + 1);
        if !complete {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "whole-document comparison requires complete pages 1..={max_pages}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    }

    let total_atoms = checked_add_u64(tot_in, tot_ref)?;
    let inventory_data_total = validate_owner_inventory(
        profile,
        total_atoms,
        &all_assigned_owners,
        owner_inventory.as_ref(),
        fuel,
    )?;

    let redraw_tally = DocRedrawTally {
        tot_in,
        tot_ref,
        tot_same,
        tot_moved,
        tot_in_only,
        tot_ref_only,
        global_max_shift,
        total_pages: pages.len(),
    };
    let redraw_metrics = parse_and_verify_redraw_metrics(
        require_field(root, "redraw_metrics", "$.redraw_metrics")?,
        &redraw_tally,
        &page_rasters,
        fuel,
    )?;

    let semantic_tally = DocSemanticTally {
        profile,
        tot_in,
        tot_ref,
        tot_exp_in,
        tot_res_in,
        tot_exp_ref,
        tot_res_ref,
        actual_data_explained,
        inventory_data_total,
    };
    let semantic_scores = parse_and_verify_semantic_scores(
        require_field(root, "semantic_scores", "$.semantic_scores")?,
        &semantic_tally,
        fuel,
    )?;

    Ok(PageDiffDocument {
        profile,
        input: input_pin,
        reference: reference_pin,
        tolerance_pt,
        coord_origin,
        pages: pages.into_vec(),
        page_subset,
        owner_inventory,
        redraw_metrics,
        semantic_scores,
    })
}

enum PathSeg<'a> {
    Root,
    Key(&'a str),
    Index(usize),
}

struct ScanFrame<'a> {
    node: JsonRef<'a>,
    next_child: usize,
    seg: PathSeg<'a>,
}

fn format_scan_path(stack: &[ScanFrame<'_>], leaf: Option<PathSeg<'_>>) -> String {
    let mut path = String::new();
    for frame in stack {
        append_path_seg(&mut path, &frame.seg);
    }
    if let Some(seg) = leaf {
        append_path_seg(&mut path, &seg);
    }
    path
}

fn append_path_seg(out: &mut String, seg: &PathSeg<'_>) {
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

fn scan_forbidden_and_non_finite(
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

fn validate_json_number_finite(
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

fn clone_seg<'a>(seg: &PathSeg<'a>) -> PathSeg<'a> {
    match seg {
        PathSeg::Root => PathSeg::Root,
        PathSeg::Key(k) => PathSeg::Key(k),
        PathSeg::Index(i) => PathSeg::Index(*i),
    }
}

fn check_object_keys(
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

fn require_field<'a>(obj: JsonRef<'a>, key: &str, path: &str) -> Result<JsonRef<'a>> {
    obj.get(key).ok_or_else(|| Error::SchemaViolation {
        path: path.to_string(),
        detail: format!("missing required property '{key}'"),
    })
}

fn require_str<'a>(obj: JsonRef<'a>, key: &str, path: &str) -> Result<&'a str> {
    let node = require_field(obj, key, path)?;
    match node.kind() {
        JsonKind::String(s) => Ok(s),
        _ => Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected string".to_string(),
        }),
    }
}

fn parse_number_dec(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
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

fn parse_nonnegative(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
    let (v, d) = parse_number_dec(node, path)?;
    if d.cmp_exact(&ExactDec::zero()) == Ordering::Less {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "expected a non-negative number".into(),
        });
    }
    Ok((v, d))
}

fn parse_positive(node: JsonRef<'_>, path: &str) -> Result<(f64, ExactDec)> {
    let (v, d) = parse_nonnegative(node, path)?;
    if d.is_zero() {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "expected a positive number".into(),
        });
    }
    Ok((v.max(f64::from_bits(1)), d))
}

fn parse_u64(node: JsonRef<'_>, path: &str) -> Result<u64> {
    let JsonKind::Number(raw) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected integer".to_string(),
        });
    };
    ExactDec::parse_exact_nonneg_u64(raw, path)
}

fn parse_point2d_dec(node: JsonRef<'_>, path: &str) -> Result<(Point2D, [ExactDec; 2])> {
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

fn parse_bbox_dec(node: JsonRef<'_>, path: &str) -> Result<(Bbox, [ExactDec; 4])> {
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

fn parse_matrix2d_dec(node: JsonRef<'_>, path: &str) -> Result<(Matrix2D, [ExactDec; 6])> {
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

fn parse_document_pin(
    ordinals: &Ordinals,
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<DocumentPin> {
    check_object_keys(
        node,
        path,
        &[
            "digest_sha256",
            "page_count",
            "source_id",
            "icc_profile_sha256",
        ],
        fuel,
    )?;
    let digest = Sha256Hex::parse(require_str(
        node,
        "digest_sha256",
        &format!("{path}.digest_sha256"),
    )?)?;
    let page_count = ordinals.parse(
        require_field(node, "page_count", &format!("{path}.page_count"))?,
        &format!("{path}.page_count"),
    )?;
    let source_id = match node.get("source_id") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{path}.source_id"),
                    detail: "expected string".to_string(),
                });
            };
            Some(SingleLineIdentifier::parse(s)?)
        }
        None => None,
    };
    let icc_profile_sha256 = match node.get("icc_profile_sha256") {
        Some(n) => {
            let JsonKind::String(s) = n.kind() else {
                return Err(Error::SchemaViolation {
                    path: format!("{path}.icc_profile_sha256"),
                    detail: "expected string".to_string(),
                });
            };
            Some(Sha256Hex::parse(s)?)
        }
        None => None,
    };
    DocumentPin::new(digest, page_count, source_id, icc_profile_sha256)
}

fn parse_page_subset(
    ordinals: &Ordinals,
    node: JsonRef<'_>,
    path: &str,
    fuel: &mut Fuel,
) -> Result<Vec<u64>> {
    let JsonKind::Array(len) = node.kind() else {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "expected array of positive integers".to_string(),
        });
    };
    if len == 0 {
        return Err(Error::SchemaViolation {
            path: path.to_string(),
            detail: "page_subset must have at least 1 item".to_string(),
        });
    }
    let mut out: BoundedVec<u64> = BoundedVec::new();
    out.try_reserve_exact(len, fuel)?;
    for i in 0..len {
        let el = node.element(i).ok_or_else(|| Error::SchemaViolation {
            path: format!("{path}[{i}]"),
            detail: "missing element".to_string(),
        })?;
        let p = ordinals.parse(el, &format!("{path}[{i}]"))?;
        if p == 0 {
            return Err(Error::InvalidNumber {
                path: format!("{path}[{i}]"),
                detail: "page number must be >= 1".to_string(),
            });
        }
        out.push(p, fuel)?;
    }
    Ok(out.into_vec())
}

fn parse_owner_inventory(node: JsonRef<'_>, path: &str, fuel: &mut Fuel) -> Result<OwnerInventory> {
    check_object_keys(
        node,
        path,
        &["inventory_digest_sha256", "inventory_source", "owners"],
        fuel,
    )?;
    let digest = Sha256Hex::parse(require_str(
        node,
        "inventory_digest_sha256",
        &format!("{path}.inventory_digest_sha256"),
    )?)?;
    let source = SingleLineIdentifier::parse(require_str(
        node,
        "inventory_source",
        &format!("{path}.inventory_source"),
    )?)?;
    let owners_node = require_field(node, "owners", &format!("{path}.owners"))?;
    let JsonKind::Array(len) = owners_node.kind() else {
        return Err(Error::SchemaViolation {
            path: format!("{path}.owners"),
            detail: "expected array".to_string(),
        });
    };
    let mut owners: BoundedVec<OwnerInventoryEntry> = BoundedVec::new();
    owners.try_reserve_exact(len, fuel)?;
    for i in 0..len {
        let el = owners_node
            .element(i)
            .ok_or_else(|| Error::SchemaViolation {
                path: format!("{path}.owners[{i}]"),
                detail: "missing element".to_string(),
            })?;
        let ep = format!("{path}.owners[{i}]");
        check_object_keys(el, &ep, &["owner_id", "role", "expected_atoms"], fuel)?;
        let owner_id = OwnerId::parse(require_str(el, "owner_id", &format!("{ep}.owner_id"))?)?;
        let role_str = require_str(el, "role", &format!("{ep}.role"))?;
        let role = SemanticRole::from_wire(role_str).ok_or_else(|| Error::SchemaViolation {
            path: format!("{ep}.role"),
            detail: format!("unknown semantic role '{}'", escape_control_chars(role_str)),
        })?;
        let expected_atoms = parse_u64(
            require_field(el, "expected_atoms", &format!("{ep}.expected_atoms"))?,
            &format!("{ep}.expected_atoms"),
        )?;
        owners.push(
            OwnerInventoryEntry::new(owner_id, role, expected_atoms)?,
            fuel,
        )?;
    }
    Ok(OwnerInventory {
        inventory_digest_sha256: digest,
        inventory_source: source,
        owners: owners.into_vec(),
    })
}

fn parse_atom_list(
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
            "glyph_run" => {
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
                let c = parse_atom_common(el, &ap)?;
                let text = require_str(el, "text", &format!("{ap}.text"))?;
                if text.is_empty() {
                    return Err(Error::SchemaViolation {
                        path: format!("{ap}.text"),
                        detail: "text must be non-empty".to_string(),
                    });
                }
                let font_id = SingleLineIdentifier::parse(require_str(
                    el,
                    "font_id",
                    &format!("{ap}.font_id"),
                )?)?;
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
                (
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
                )
            }
            "vector_path" => {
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
                        "paint_op",
                        "segment_count",
                        "stroke_width_pt",
                        "path_digest_sha256",
                        "color_space",
                    ],
                    fuel,
                )?;
                let c = parse_atom_common(el, &ap)?;
                let op_str = require_str(el, "paint_op", &format!("{ap}.paint_op"))?;
                let (sw_val, sw_dec) = match el.get("stroke_width_pt") {
                    Some(n) => {
                        let (v, d) = parse_nonnegative(n, &format!("{ap}.stroke_width_pt"))?;
                        (Some(v), Some(d))
                    }
                    None => (None, None),
                };
                let paint_op = PathPaintOp::from_wire(op_str, sw_val, &ap)?;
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
                (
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
                )
            }
            "raster_image" => {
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
                        "pixel_width",
                        "pixel_height",
                        "pixel_digest_sha256",
                        "color_space",
                        "effective_dpi",
                    ],
                    fuel,
                )?;
                let c = parse_atom_common(el, &ap)?;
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
                (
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
                )
            }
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

struct ParsedAtomCommon {
    atom_id: AtomId,
    paint_order: u64,
    bbox_pt: Bbox,
    bbox_dec: [ExactDec; 4],
    clip_id: Option<AtomId>,
    transform: Option<Matrix2D>,
    linear_dec: [ExactDec; 4],
}

fn parse_atom_common(el: JsonRef<'_>, ap: &str) -> Result<ParsedAtomCommon> {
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

struct PageParseContext<'a> {
    ordinals: &'a Ordinals,
    input_pin: &'a DocumentPin,
    reference_pin: &'a DocumentPin,
    max_pages: u64,
    prev_page: u64,
    tolerance_pt: TolerancePt,
    tol_dec: &'a ExactDec,
}

struct ParsedPageBundle {
    page: PageDiff,
    page_max_shift: f64,
    exp_in: u64,
    res_in: u64,
    exp_ref: u64,
    res_ref: u64,
    data_explained: u64,
    assigned_owners: Vec<AssignedOwnerRef>,
}

fn parse_and_verify_page(
    page_node: JsonRef<'_>,
    pp: &str,
    ctx: &PageParseContext<'_>,
    fuel: &mut Fuel,
) -> Result<ParsedPageBundle> {
    let input_pin = ctx.input_pin;
    let reference_pin = ctx.reference_pin;
    let max_pages = ctx.max_pages;
    let prev_page = ctx.prev_page;
    let tolerance_pt = ctx.tolerance_pt;
    let tol_dec = ctx.tol_dec;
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

    let in_index = build_atom_index(&input_atoms, fuel)?;
    let ref_index = build_atom_index(&reference_atoms, fuel)?;

    let ledger_node = require_field(page_node, "ledger", &format!("{pp}.ledger"))?;
    let JsonKind::Array(ledger_len) = ledger_node.kind() else {
        return Err(Error::SchemaViolation {
            path: format!("{pp}.ledger"),
            detail: "expected array".to_string(),
        });
    };

    let mut seen_in: BoundedVec<bool> = BoundedVec::new();
    seen_in.try_reserve_exact(input_atoms.len(), fuel)?;
    for _ in 0..input_atoms.len() {
        seen_in.push(false, fuel)?;
    }
    let mut seen_ref: BoundedVec<bool> = BoundedVec::new();
    seen_ref.try_reserve_exact(reference_atoms.len(), fuel)?;
    for _ in 0..reference_atoms.len() {
        seen_ref.push(false, fuel)?;
    }

    let mut ledger: BoundedVec<LedgerEntry> = BoundedVec::new();
    ledger.try_reserve_exact(ledger_len, fuel)?;
    let mut same_n = 0u64;
    let mut moved_n = 0u64;
    let mut in_only_n = 0u64;
    let mut ref_only_n = 0u64;
    let mut page_max_shift = 0.0f64;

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
                let is_same = kind_str == "same";
                if is_same {
                    check_object_keys(
                        entry_node,
                        &lp,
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
                        &lp,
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

                let in_pos = lookup_atom(&in_index, in_id.as_str()).ok_or_else(|| {
                    Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("unknown input atom '{}'", in_id.as_str()),
                    }
                })?;
                if seen_in[in_pos] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("duplicate ledger assignment for '{}'", in_id.as_str()),
                    });
                }
                seen_in[in_pos] = true;

                let ref_pos = lookup_atom(&ref_index, ref_id.as_str()).ok_or_else(|| {
                    Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("unknown reference atom '{}'", ref_id.as_str()),
                    }
                })?;
                if seen_ref[ref_pos] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("duplicate ledger assignment for '{}'", ref_id.as_str()),
                    });
                }
                seen_ref[ref_pos] = true;

                if input_atoms[in_pos].kind() != atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: format!(
                            "mismatch with input atom '{}' kind '{}'",
                            in_id.as_str(),
                            input_atoms[in_pos].kind().as_str()
                        ),
                    });
                }
                if reference_atoms[ref_pos].kind() != atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: format!(
                            "mismatch with reference atom '{}' kind '{}'",
                            ref_id.as_str(),
                            reference_atoms[ref_pos].kind().as_str()
                        ),
                    });
                }

                same_n += u64::from(is_same);
                moved_n += u64::from(!is_same);
                verify_paired_atom_exact(
                    &PairedAtomCheck {
                        in_atom: &input_atoms[in_pos],
                        in_dec: &in_decs[in_pos],
                        ref_atom: &reference_atoms[ref_pos],
                        ref_dec: &ref_decs[ref_pos],
                        is_same,
                        tolerance_pt,
                        tol_dec,
                        shift_pt,
                        norm,
                        norm_dec: &norm_dec,
                        rep_shift: &shift_dec,
                        lp: &lp,
                    },
                    fuel,
                )?;

                if norm > page_max_shift {
                    page_max_shift = norm;
                }

                if is_same {
                    ledger.push(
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
                    ledger.push(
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
            }
            "input_only" => {
                in_only_n += 1;
                check_object_keys(
                    entry_node,
                    &lp,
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
                let rule = parse_optional_rule(entry_node, &lp)?;
                let in_pos = lookup_atom(&in_index, in_id.as_str()).ok_or_else(|| {
                    Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("unknown input atom '{}'", in_id.as_str()),
                    }
                })?;
                if seen_in[in_pos] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.input_atom_id"),
                        detail: format!("duplicate ledger assignment for '{}'", in_id.as_str()),
                    });
                }
                seen_in[in_pos] = true;
                if input_atoms[in_pos].kind() != atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: format!(
                            "mismatch with input atom '{}' kind '{}'",
                            in_id.as_str(),
                            input_atoms[in_pos].kind().as_str()
                        ),
                    });
                }
                if bbox_dec != in_decs[in_pos].bbox {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.bbox_pt"),
                        detail: format!("disagrees with input atom '{}' bbox_pt", in_id.as_str()),
                    });
                }
                ledger.push(
                    LedgerEntry::InputOnly {
                        atom_kind,
                        input_atom_id: in_id,
                        bbox_pt,
                        rule,
                    },
                    fuel,
                )?;
            }
            "reference_only" => {
                ref_only_n += 1;
                check_object_keys(
                    entry_node,
                    &lp,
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
                let rule = parse_optional_rule(entry_node, &lp)?;
                let ref_pos = lookup_atom(&ref_index, ref_id.as_str()).ok_or_else(|| {
                    Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("unknown reference atom '{}'", ref_id.as_str()),
                    }
                })?;
                if seen_ref[ref_pos] {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.reference_atom_id"),
                        detail: format!("duplicate ledger assignment for '{}'", ref_id.as_str()),
                    });
                }
                seen_ref[ref_pos] = true;
                if reference_atoms[ref_pos].kind() != atom_kind {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.atom_kind"),
                        detail: format!(
                            "mismatch with reference atom '{}' kind '{}'",
                            ref_id.as_str(),
                            reference_atoms[ref_pos].kind().as_str()
                        ),
                    });
                }
                if bbox_dec != ref_decs[ref_pos].bbox {
                    return Err(Error::SemanticViolation {
                        path: format!("{lp}.bbox_pt"),
                        detail: format!(
                            "disagrees with reference atom '{}' bbox_pt",
                            ref_id.as_str()
                        ),
                    });
                }
                ledger.push(
                    LedgerEntry::ReferenceOnly {
                        atom_kind,
                        reference_atom_id: ref_id,
                        bbox_pt,
                        rule,
                    },
                    fuel,
                )?;
            }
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

fn parse_optional_rule(entry_node: JsonRef<'_>, lp: &str) -> Result<Option<RuleId>> {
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

fn parse_exact_cover(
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

fn parse_cover_list(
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

struct ExpectedPageSummary {
    in_count: u64,
    ref_count: u64,
    same_n: u64,
    moved_n: u64,
    in_only_n: u64,
    ref_only_n: u64,
    max_shift: f64,
}

fn parse_and_verify_page_summary(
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

fn parse_raster_metrics(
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

struct DocRedrawTally {
    tot_in: u64,
    tot_ref: u64,
    tot_same: u64,
    tot_moved: u64,
    tot_in_only: u64,
    tot_ref_only: u64,
    global_max_shift: f64,
    total_pages: usize,
}

fn parse_and_verify_redraw_metrics(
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

struct DocSemanticTally {
    profile: DiffProfile,
    tot_in: u64,
    tot_ref: u64,
    tot_exp_in: u64,
    tot_res_in: u64,
    tot_exp_ref: u64,
    tot_res_ref: u64,
    actual_data_explained: u64,
    inventory_data_total: u64,
}

fn parse_and_verify_semantic_scores(
    node: JsonRef<'_>,
    tally: &DocSemanticTally,
    fuel: &mut Fuel,
) -> Result<SemanticScores> {
    let profile = tally.profile;
    let tot_in = tally.tot_in;
    let tot_ref = tally.tot_ref;
    let tot_exp_in = tally.tot_exp_in;
    let tot_res_in = tally.tot_res_in;
    let tot_exp_ref = tally.tot_exp_ref;
    let tot_res_ref = tally.tot_res_ref;
    let actual_data_explained = tally.actual_data_explained;
    let inventory_data_total = tally.inventory_data_total;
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

fn check_count(actual: u64, expected: u64, path: &str) -> Result<()> {
    if actual != expected {
        return Err(Error::SemanticViolation {
            path: path.to_string(),
            detail: format!("expected {expected}, got {actual}"),
        });
    }
    Ok(())
}

fn build_atom_index<'a>(
    atoms: &'a [PageAtom],
    fuel: &mut Fuel,
) -> Result<BoundedVec<(&'a str, usize)>> {
    let mut index: BoundedVec<(&'a str, usize)> = BoundedVec::new();
    index.try_reserve_exact(atoms.len(), fuel)?;
    for (i, a) in atoms.iter().enumerate() {
        index.push((a.atom_id().as_str(), i), fuel)?;
    }
    charge_sort_steps(index.len(), fuel)?;
    index.sort_unstable_by(|a, b| a.0.cmp(b.0));
    Ok(index)
}

fn lookup_atom(index: &[(&str, usize)], id: &str) -> Option<usize> {
    index
        .binary_search_by(|entry| entry.0.cmp(id))
        .ok()
        .map(|pos| index[pos].1)
}

fn write_document(doc: &PageDiffDocument, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_document_pin(pin: &DocumentPin, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_owner_inventory(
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

fn write_page(page: &PageDiff, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_atom(atom: &PageAtom, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_ledger_entry(entry: &LedgerEntry, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_exact_cover(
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

fn write_cover_assignment(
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

fn write_page_summary(s: &PageSummary, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_raster_metrics(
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

fn write_redraw_metrics(m: &RedrawMetrics, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_semantic_scores(s: &SemanticScores, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_key(key: &str, first: bool, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    if !first {
        out.push(b',', fuel)?;
    }
    write_json_str(key, out, fuel)?;
    out.push(b':', fuel)?;
    Ok(())
}

fn write_kv_str(
    key: &str,
    val: &str,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_json_str(val, out, fuel)
}

fn write_kv_u64(
    key: &str,
    val: u64,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_u64(val, out, fuel)
}

fn write_kv_f64(
    key: &str,
    val: f64,
    first: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    write_key(key, first, out, fuel)?;
    write_f64(val, key, out, fuel)
}

fn write_u64(val: u64, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    let s = val.to_string();
    out.extend_from_slice(s.as_bytes(), fuel)?;
    Ok(())
}

fn write_f64(val: f64, path: &str, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
    if !val.is_finite() {
        return Err(Error::InvalidNumber {
            path: path.to_string(),
            detail: "cannot serialize non-finite float".to_string(),
        });
    }
    crate::exact_dec::with_wire_f64(val, |s| out.extend_from_slice(s.as_bytes(), fuel))?;
    Ok(())
}

fn write_f64_array(vals: &[f64], out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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

fn write_json_str(s: &str, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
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
